use std::ffi::c_void;
use std::mem::size_of;

use windows::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDC, ReleaseDC,
    SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, SRCCOPY,
};

/// Capture a screen rectangle and turn it into a blurred, rounded-corner
/// premultiplied BGRA backdrop.
pub fn render_backdrop(
    x: i32,
    y: i32,
    width: u32,
    height: u32,
    px_scale: f32,
    blur_percent: u32,
) -> Result<Vec<u8>, String> {
    let w = width as usize;
    let h = height as usize;
    let mut pixels = capture_screen(x, y, w, h)?;
    let radius = (48.0 * (blur_percent.min(100) as f32 / 100.0) * px_scale).round() as usize;
    if radius > 0 {
        blur_bgra(&mut pixels, w, h, radius);
    }
    apply_round_mask(&mut pixels, w, h, 24.0 * px_scale);
    Ok(pixels)
}

fn capture_screen(x: i32, y: i32, w: usize, h: usize) -> Result<Vec<u8>, String> {
    unsafe {
        let screen_dc = GetDC(None);
        if screen_dc.0.is_null() {
            return Err("GetDC 失败".to_string());
        }
        let mem_dc = CreateCompatibleDC(Some(screen_dc));
        if mem_dc.0.is_null() {
            let _ = ReleaseDC(None, screen_dc);
            return Err("CreateCompatibleDC 失败".to_string());
        }
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w as i32,
                biHeight: -(h as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits: *mut c_void = std::ptr::null_mut();
        let bitmap =
            match CreateDIBSection(Some(screen_dc), &info, DIB_RGB_COLORS, &mut bits, None, 0) {
                Ok(bitmap) if !bitmap.0.is_null() && !bits.is_null() => bitmap,
                _ => {
                    let _ = DeleteDC(mem_dc);
                    let _ = ReleaseDC(None, screen_dc);
                    return Err("CreateDIBSection 失败".to_string());
                }
            };
        let old = SelectObject(mem_dc, bitmap.into());
        let result = BitBlt(
            mem_dc,
            0,
            0,
            w as i32,
            h as i32,
            Some(screen_dc),
            x,
            y,
            SRCCOPY,
        );
        let _ = SelectObject(mem_dc, old);
        let _ = DeleteDC(mem_dc);
        let _ = ReleaseDC(None, screen_dc);
        if let Err(e) = result {
            let _ = DeleteObject(bitmap.into());
            return Err(format!("BitBlt 抓屏失败: {e}"));
        }

        // Copy while the DIB section is still alive; deleting the bitmap frees `bits`.
        let mut pixels = vec![0u8; w * h * 4];
        std::ptr::copy_nonoverlapping(bits as *const u8, pixels.as_mut_ptr(), pixels.len());
        let _ = DeleteObject(bitmap.into());
        // The desktop DIB alpha byte is unreliable; treat captured pixels as opaque.
        for pixel in pixels.as_chunks_mut::<4>().0 {
            pixel[3] = 255;
        }
        Ok(pixels)
    }
}

fn blur_bgra(pixels: &mut [u8], w: usize, h: usize, radius: usize) {
    let mut scratch = vec![0u8; pixels.len()];
    let mut tmp = vec![0u8; pixels.len()];
    for _ in 0..3 {
        box_blur_horizontal(pixels, &mut scratch, w, h, radius);
        box_blur_vertical(&scratch, &mut tmp, w, h, radius);
        pixels.copy_from_slice(&tmp);
    }
}

fn box_blur_horizontal(src: &[u8], dst: &mut [u8], w: usize, h: usize, r: usize) {
    let win = (2 * r + 1) as u32;
    for y in 0..h {
        let row = y * w * 4;
        for c in 0..3 {
            let at = |x: isize| -> u32 {
                let xi = x.clamp(0, w as isize - 1) as usize;
                src[row + xi * 4 + c] as u32
            };
            let mut sum: u32 = 0;
            for i in -(r as isize)..=(r as isize) {
                sum += at(i);
            }
            for x in 0..w {
                dst[row + x * 4 + c] = (sum / win) as u8;
                sum += at(x as isize + r as isize + 1);
                sum -= at(x as isize - r as isize);
            }
        }
        dst[row + 3] = 255;
    }
}

fn box_blur_vertical(src: &[u8], dst: &mut [u8], w: usize, h: usize, r: usize) {
    let win = (2 * r + 1) as u32;
    for x in 0..w {
        for c in 0..3 {
            let at = |y: isize| -> u32 {
                let yi = y.clamp(0, h as isize - 1) as usize;
                src[(yi * w + x) * 4 + c] as u32
            };
            let mut sum: u32 = 0;
            for i in -(r as isize)..=(r as isize) {
                sum += at(i);
            }
            for y in 0..h {
                dst[(y * w + x) * 4 + c] = (sum / win) as u8;
                sum += at(y as isize + r as isize + 1);
                sum -= at(y as isize - r as isize);
            }
        }
        for y in 0..h {
            dst[(y * w + x) * 4 + 3] = 255;
        }
    }
}

fn apply_round_mask(pixels: &mut [u8], w: usize, h: usize, radius: f32) {
    let half_w = w as f32 / 2.0;
    let half_h = h as f32 / 2.0;
    let r = radius.min(half_w).min(half_h).max(0.0);
    for y in 0..h {
        for x in 0..w {
            let px = x as f32 + 0.5 - half_w;
            let py = y as f32 + 0.5 - half_h;
            let qx = px.abs() - (half_w - r);
            let qy = py.abs() - (half_h - r);
            let outside = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt();
            let dist = outside + qx.max(qy).min(0.0) - r;
            let alpha = (0.5 - dist).clamp(0.0, 1.0);
            let idx = (y * w + x) * 4;
            if alpha <= 0.0 {
                pixels[idx..idx + 4].fill(0);
            } else if alpha < 1.0 {
                for c in 0..3 {
                    pixels[idx + c] = (pixels[idx + c] as f32 * alpha).round() as u8;
                }
                pixels[idx + 3] = (alpha * 255.0).round() as u8;
            }
        }
    }
}
