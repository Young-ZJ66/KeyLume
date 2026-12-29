//! Optional Win2D-backed composition effect chain on top of HostBackdropBrush.
//!
//! Win2D's custom pixel shader / displacement map effects are marked
//! `[NoComposition]` and cannot be used with Windows.UI.Composition, so the
//! Win2D path applies the composition-supported GaussianBlur + Saturation
//! effects (variable extra blur and saturation boost) to the live backdrop.

use std::ffi::c_void;
use std::sync::OnceLock;

use windows::core::{s, Interface, HSTRING, PCWSTR};
use windows::Graphics::Effects::{IGraphicsEffect, IGraphicsEffectSource};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows::UI::Composition::{
    CompositionBackdropBrush, CompositionEffectBrush, CompositionEffectSourceParameter, Compositor,
};

const WIN2D_DLL: &str = "Microsoft.Graphics.Canvas.dll";
const BLUR_CLASS: &str = "Microsoft.Graphics.Canvas.Effects.GaussianBlurEffect";
const SATURATION_CLASS: &str = "Microsoft.Graphics.Canvas.Effects.SaturationEffect";

static WIN2D_MODULE: OnceLock<Result<usize, String>> = OnceLock::new();

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

fn module() -> Result<usize, String> {
    WIN2D_MODULE
        .get_or_init(|| {
            let exe = std::env::current_exe().map_err(|e| format!("读取 exe 路径失败: {e}"))?;
            let dir = exe
                .parent()
                .ok_or_else(|| "读取 exe 目录失败".to_string())?;
            let path = dir.join(WIN2D_DLL);
            let path_w = wide(&path.to_string_lossy());
            unsafe {
                let handle = LoadLibraryW(PCWSTR(path_w.as_ptr()))
                    .map_err(|e| format!("加载 Win2D DLL 失败 ({}): {e}", path.display()))?;
                Ok(handle.0 as usize)
            }
        })
        .clone()
}

unsafe fn activate(class: &str) -> Result<windows::core::IUnknown, String> {
    let module = module()?;
    let handle = windows::Win32::Foundation::HMODULE(module as *mut c_void);
    let proc = GetProcAddress(handle, s!("DllGetActivationFactory"))
        .ok_or_else(|| "Win2D DLL 缺少 DllGetActivationFactory".to_string())?;
    let f: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> windows::core::HRESULT =
        std::mem::transmute(proc);
    let name = HSTRING::from(class);
    let mut factory: *mut c_void = std::ptr::null_mut();
    let h_ptr: *mut c_void = std::mem::transmute_copy(&name);
    f(h_ptr, &mut factory)
        .ok()
        .map_err(|e| format!("激活 Win2D 类 {class} 失败: {e}"))?;
    if factory.is_null() {
        return Err(format!("激活 Win2D 类 {class} 失败: 空工厂"));
    }
    let factory_owned = windows::core::IUnknown::from_raw(factory);
    let vtbl_ptr = *(factory as *const *const c_void);
    let activate_ptr = *(vtbl_ptr as *const *const c_void).add(6);
    let activate_fn: unsafe extern "system" fn(
        *mut c_void,
        *mut *mut c_void,
    ) -> windows::core::HRESULT = std::mem::transmute(activate_ptr);
    let mut obj: *mut c_void = std::ptr::null_mut();
    let hr = activate_fn(factory, &mut obj);
    drop(factory_owned);
    hr.ok()
        .map_err(|e| format!("创建 Win2D 类 {class} 实例失败: {e}"))?;
    if obj.is_null() {
        return Err(format!("创建 Win2D 类 {class} 实例失败: 空对象"));
    }
    Ok(windows::core::IUnknown::from_raw(obj))
}

unsafe fn put_f32(obj: &windows::core::IUnknown, slot: usize, value: f32) -> Result<(), String> {
    let obj_ptr = Interface::as_raw(obj);
    let vtbl_ptr = *(obj_ptr as *const *const c_void);
    let fn_ptr = *(vtbl_ptr as *const *const c_void).add(slot);
    let f: unsafe extern "system" fn(*mut c_void, f32) -> windows::core::HRESULT =
        std::mem::transmute(fn_ptr);
    f(obj_ptr, value)
        .ok()
        .map_err(|e| format!("设置 Win2D 浮点属性失败: {e}"))
}

unsafe fn put_source(
    obj: &windows::core::IUnknown,
    slot: usize,
    source: &IGraphicsEffectSource,
) -> Result<(), String> {
    let obj_ptr = Interface::as_raw(obj);
    let vtbl_ptr = *(obj_ptr as *const *const c_void);
    let fn_ptr = *(vtbl_ptr as *const *const c_void).add(slot);
    let f: unsafe extern "system" fn(*mut c_void, *mut c_void) -> windows::core::HRESULT =
        std::mem::transmute(fn_ptr);
    f(obj_ptr, Interface::as_raw(source))
        .ok()
        .map_err(|e| format!("设置 Win2D 输入源失败: {e}"))
}

/// Builds a Win2D effect brush: HostBackdrop -> GaussianBlur -> Saturation.
pub fn build_brush(
    compositor: &Compositor,
    base: &CompositionBackdropBrush,
    blur_percent: u32,
    saturation: f32,
) -> Result<CompositionEffectBrush, String> {
    unsafe {
        let source_param = CompositionEffectSourceParameter::Create(&HSTRING::from("source"))
            .map_err(|e| format!("创建效果源参数失败: {e}"))?;
        let source: IGraphicsEffectSource = source_param
            .cast()
            .map_err(|e| format!("转换效果源参数失败: {e}"))?;

        let blur = activate(BLUR_CLASS)?;
        // Keep the extra Win2D blur gentle so the layer stays transparent at
        // low blur settings: 0..100% -> 0.3..8px additional Gaussian blur.
        let amount = 0.3 + (blur_percent.min(100) as f32 / 100.0) * 7.7;
        put_f32(&blur, 7, amount)?; // IGaussianBlurEffect::put_BlurAmount
        put_source(&blur, 13, &source)?; // IGaussianBlurEffect::put_Source
        let blur_source: IGraphicsEffectSource = blur
            .cast()
            .map_err(|e| format!("转换模糊效果源失败: {e}"))?;

        let sat = activate(SATURATION_CLASS)?;
        put_f32(&sat, 7, saturation)?; // ISaturationEffect::put_Saturation
        put_source(&sat, 9, &blur_source)?; // ISaturationEffect::put_Source

        let effect: IGraphicsEffect = sat
            .cast()
            .map_err(|e| format!("转换 Win2D 效果图失败: {e}"))?;
        let factory = compositor
            .CreateEffectFactory(&effect)
            .map_err(|e| format!("创建 Win2D 合成效果工厂失败: {e}"))?;
        let brush = factory
            .CreateBrush()
            .map_err(|e| format!("创建 Win2D 效果画刷失败: {e}"))?;
        brush
            .SetSourceParameter(&HSTRING::from("source"), base)
            .map_err(|e| format!("绑定 HostBackdropBrush 失败: {e}"))?;
        Ok(brush)
    }
}
