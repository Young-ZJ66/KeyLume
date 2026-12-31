//! UI Automation provider for the self-drawn settings window.
//!
//! The window paints every control itself, so nothing would be visible to
//! screen readers without an explicit provider. `SettingsState::paint` writes
//! an immutable snapshot of the visible controls into [`UiaShared`]; COM calls
//! arriving on UIA's threads only read that snapshot and post [`UiaCommand`]s
//! back to the UI thread through `WM_APP_UIA`.
#![allow(non_upper_case_globals)]

use std::collections::VecDeque;
use std::ffi::c_void;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::Arc;

use parking_lot::{Mutex, RwLock};
use windows::core::{implement, IUnknown, IUnknownImpl, Interface, BOOL, BSTR, HRESULT, PCWSTR};
use windows::Win32::Foundation::{E_INVALIDARG, E_OUTOFMEMORY, HWND, LPARAM, WPARAM};
use windows::Win32::System::Com::SAFEARRAY;
use windows::Win32::System::Ole::{SafeArrayCreateVector, SafeArrayDestroy, SafeArrayPutElement};
use windows::Win32::System::Variant::{VARIANT, VT_I4};
use windows::Win32::UI::Accessibility::{
    ExpandCollapseState, IExpandCollapseProvider, IExpandCollapseProvider_Impl, IInvokeProvider,
    IInvokeProvider_Impl, IRangeValueProvider, IRangeValueProvider_Impl,
    IRawElementProviderFragment, IRawElementProviderFragmentRoot,
    IRawElementProviderFragmentRoot_Impl, IRawElementProviderFragment_Impl,
    IRawElementProviderSimple, IRawElementProviderSimple_Impl, ISelectionItemProvider,
    ISelectionItemProvider_Impl, IToggleProvider, IToggleProvider_Impl, IValueProvider,
    IValueProvider_Impl, NavigateDirection, NavigateDirection_FirstChild,
    NavigateDirection_LastChild, NavigateDirection_NextSibling, NavigateDirection_Parent,
    NavigateDirection_PreviousSibling, ProviderOptions, ProviderOptions_ServerSideProvider,
    StructureChangeType_ChildrenInvalidated, ToggleState, UIA_AutomationFocusChangedEventId,
    UIA_AutomationIdPropertyId, UIA_ButtonControlTypeId, UIA_CheckBoxControlTypeId,
    UIA_ClassNamePropertyId, UIA_ComboBoxControlTypeId, UIA_ControlTypePropertyId,
    UIA_EditControlTypeId, UIA_ExpandCollapseExpandCollapseStatePropertyId,
    UIA_ExpandCollapsePatternId, UIA_FrameworkIdPropertyId, UIA_HasKeyboardFocusPropertyId,
    UIA_HelpTextPropertyId, UIA_HyperlinkControlTypeId, UIA_InvokePatternId,
    UIA_IsContentElementPropertyId, UIA_IsControlElementPropertyId, UIA_IsEnabledPropertyId,
    UIA_IsKeyboardFocusablePropertyId, UIA_IsOffscreenPropertyId, UIA_ListItemControlTypeId,
    UIA_NamePropertyId, UIA_RadioButtonControlTypeId, UIA_RangeValueIsReadOnlyPropertyId,
    UIA_RangeValueLargeChangePropertyId, UIA_RangeValueMaximumPropertyId,
    UIA_RangeValueMinimumPropertyId, UIA_RangeValuePatternId, UIA_RangeValueSmallChangePropertyId,
    UIA_RangeValueValuePropertyId, UIA_SelectionItemIsSelectedPropertyId,
    UIA_SelectionItemPatternId, UIA_SliderControlTypeId, UIA_TabItemControlTypeId,
    UIA_TogglePatternId, UIA_ToggleToggleStatePropertyId, UIA_ValueIsReadOnlyPropertyId,
    UIA_ValuePatternId, UIA_ValueValuePropertyId, UIA_WindowControlTypeId, UiaHostProviderFromHwnd,
    UiaRaiseAutomationEvent, UiaRaiseStructureChangedEvent, UiaRect, UIA_E_ELEMENTNOTAVAILABLE,
    UIA_E_NOTSUPPORTED,
};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

use super::view::{A11yNode, A11yRange, A11yRole, Action, SliderKind};
use crate::config::{FONT_SIZE_MAX, FONT_SIZE_MIN};

/// Private window message posted by provider threads to ask the UI thread to
/// drain queued [`UiaCommand`]s.
pub const UIA_WAKE_MESSAGE: u32 = 0x8000 + 0x51;

/// Work requested by a UIA client that must run on the window's UI thread.
#[derive(Clone, Copy, Debug)]
pub enum UiaCommand {
    Action(Action),
    SetSlider(SliderKind, f64),
    SetFontSize(f64),
    Focus(Action),
}

/// Immutable per-element data read by COM provider methods.
#[derive(Clone)]
pub struct ElementData {
    pub id: i32,
    pub action: Action,
    pub role: A11yRole,
    pub name: String,
    pub help: String,
    /// Screen rectangle `(left, top, width, height)` in physical pixels.
    pub rect: (f64, f64, f64, f64),
    pub toggle: Option<bool>,
    pub range: Option<A11yRange>,
    pub expanded: Option<bool>,
    pub selected: Option<bool>,
    pub value: Option<String>,
}

#[derive(Clone, Default)]
pub struct Snapshot {
    pub window_rect: (f64, f64, f64, f64),
    pub nodes: Vec<ElementData>,
    pub focused: Option<i32>,
}

/// State shared between the UI thread and UIA COM providers.
pub struct UiaShared {
    pub snapshot: RwLock<Snapshot>,
    commands: Mutex<VecDeque<UiaCommand>>,
    hwnd: AtomicIsize,
}

impl UiaShared {
    pub fn new(hwnd: HWND) -> Arc<Self> {
        Arc::new(Self {
            snapshot: RwLock::new(Snapshot::default()),
            commands: Mutex::new(VecDeque::new()),
            hwnd: AtomicIsize::new(hwnd.0 as isize),
        })
    }

    fn hwnd(&self) -> HWND {
        HWND(self.hwnd.load(Ordering::Relaxed) as *mut c_void)
    }

    pub fn push_command(&self, command: UiaCommand) {
        self.commands.lock().push_back(command);
        let hwnd = self.hwnd.load(Ordering::Relaxed);
        if hwnd != 0 {
            unsafe {
                let _ = PostMessageW(
                    Some(HWND(hwnd as *mut c_void)),
                    UIA_WAKE_MESSAGE,
                    WPARAM(0),
                    LPARAM(0),
                );
            }
        }
    }

    pub fn take_command(&self) -> Option<UiaCommand> {
        self.commands.lock().pop_front()
    }
}

/// Builds the provider snapshot from the controls painted this frame. Screen
/// readers see the page controls first and the caption buttons last.
pub fn build_snapshot(
    nodes: &[A11yNode],
    origin_x: f64,
    origin_y: f64,
    scale: f64,
    window_w: f64,
    window_h: f64,
    focused_action: Option<Action>,
) -> Snapshot {
    let is_caption =
        |action: Action| matches!(action, Action::Minimize | Action::Maximize | Action::Close);
    let mut ordered: Vec<&A11yNode> = nodes.iter().filter(|n| !is_caption(n.action)).collect();
    ordered.extend(nodes.iter().filter(|n| is_caption(n.action)));

    let mut elements = Vec::with_capacity(ordered.len());
    for (idx, n) in ordered.iter().enumerate() {
        elements.push(ElementData {
            id: idx as i32 + 1,
            action: n.action,
            role: n.role,
            name: n.name.clone(),
            help: n.help.clone(),
            rect: (
                origin_x + n.x as f64 * scale,
                origin_y + n.y as f64 * scale,
                n.w as f64 * scale,
                n.h as f64 * scale,
            ),
            toggle: n.toggle_on,
            range: n.range,
            expanded: n.expanded,
            selected: n.selected,
            value: n.value.clone(),
        });
    }
    let focused = focused_action
        .and_then(|action| elements.iter().find(|e| e.action == action).map(|e| e.id));
    Snapshot {
        window_rect: (origin_x, origin_y, window_w, window_h),
        nodes: elements,
        focused,
    }
}

fn hresult_error(code: u32) -> windows::core::Error {
    windows::core::Error::from_hresult(HRESULT(code as i32))
}

/// A successful COM result carrying a null out-interface pointer. UIA's
/// navigation contract represents fragment boundaries and "no focus" as
/// `S_OK` with a null interface. The generated shim writes null and returns
/// `Error::empty().into()`, which converts to `HRESULT(0)` — the same pattern
/// used by production windows-rs providers for optional out-interfaces.
fn null_result<T>() -> windows::core::Result<T> {
    Err(windows::core::Error::empty())
}

fn node(shared: &Arc<UiaShared>, id: i32) -> Option<ElementData> {
    shared
        .snapshot
        .read()
        .nodes
        .iter()
        .find(|n| n.id == id)
        .cloned()
}

fn supports_invoke(role: A11yRole) -> bool {
    matches!(
        role,
        A11yRole::Button | A11yRole::Hyperlink | A11yRole::ComboBox
    )
}

fn supports_selection(role: A11yRole) -> bool {
    matches!(
        role,
        A11yRole::ListItem | A11yRole::RadioButton | A11yRole::TabItem
    )
}

fn control_type(role: A11yRole) -> i32 {
    match role {
        A11yRole::Button => UIA_ButtonControlTypeId.0,
        A11yRole::CheckBox => UIA_CheckBoxControlTypeId.0,
        A11yRole::ComboBox => UIA_ComboBoxControlTypeId.0,
        A11yRole::Edit => UIA_EditControlTypeId.0,
        A11yRole::Hyperlink => UIA_HyperlinkControlTypeId.0,
        A11yRole::ListItem => UIA_ListItemControlTypeId.0,
        A11yRole::RadioButton => UIA_RadioButtonControlTypeId.0,
        A11yRole::Slider => UIA_SliderControlTypeId.0,
        A11yRole::TabItem => UIA_TabItemControlTypeId.0,
    }
}

/// Forces UIA to initialize on the window's thread before the first
/// `WM_GETOBJECT` arrives (the same warm-up AccessKit performs).
pub fn init_uia() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| unsafe {
        let _ = windows::Win32::UI::Accessibility::UiaLookupId(
            windows::Win32::UI::Accessibility::AutomationIdentifierType_Property,
            &windows::Win32::UI::Accessibility::ControlType_Property_GUID,
        );
    });
}

/// Returns the root provider handed to `UiaReturnRawElementProvider`.
pub fn root_provider(shared: &Arc<UiaShared>) -> IRawElementProviderSimple {
    RootProvider {
        shared: shared.clone(),
    }
    .into()
}

fn element_fragment(shared: &Arc<UiaShared>, id: i32) -> IRawElementProviderFragment {
    ElementProvider {
        shared: shared.clone(),
        id,
    }
    .into()
}

/// Raises `UIA_AutomationFocusChangedEventId` for one element.
pub fn notify_focus(shared: &Arc<UiaShared>, id: i32) {
    if !unsafe { windows::Win32::UI::Accessibility::UiaClientsAreListening() }.as_bool() {
        return;
    }
    let provider: IRawElementProviderSimple = ElementProvider {
        shared: shared.clone(),
        id,
    }
    .into();
    unsafe {
        let _ = UiaRaiseAutomationEvent(&provider, UIA_AutomationFocusChangedEventId);
    }
}

/// Tells listening clients that the visible control tree was rebuilt.
pub fn notify_structure_changed(shared: &Arc<UiaShared>) {
    if !unsafe { windows::Win32::UI::Accessibility::UiaClientsAreListening() }.as_bool() {
        return;
    }
    let root = root_provider(shared);
    unsafe {
        let _ = UiaRaiseStructureChangedEvent(
            &root,
            StructureChangeType_ChildrenInvalidated,
            std::ptr::null_mut(),
            0,
        );
    }
}

#[implement(
    IRawElementProviderSimple,
    IRawElementProviderFragment,
    IRawElementProviderFragmentRoot
)]
struct RootProvider {
    shared: Arc<UiaShared>,
}

impl RootProvider {
    fn first_last(&self, last: bool) -> windows::core::Result<IRawElementProviderFragment> {
        let snapshot = self.shared.snapshot.read();
        let id = if last {
            snapshot.nodes.last().map(|n| n.id)
        } else {
            snapshot.nodes.first().map(|n| n.id)
        };
        drop(snapshot);
        match id {
            Some(id) => Ok(element_fragment(&self.shared, id)),
            // A fragment boundary is S_OK with a null interface pointer, not a
            // failing HRESULT; UIA treats an error as a broken provider tree.
            None => null_result(),
        }
    }
}

impl IRawElementProviderSimple_Impl for RootProvider_Impl {
    fn ProviderOptions(&self) -> windows::core::Result<ProviderOptions> {
        Ok(ProviderOptions_ServerSideProvider)
    }

    fn GetPatternProvider(
        &self,
        _patternid: windows::Win32::UI::Accessibility::UIA_PATTERN_ID,
    ) -> windows::core::Result<IUnknown> {
        Err(windows::core::Error::empty())
    }

    fn GetPropertyValue(
        &self,
        propertyid: windows::Win32::UI::Accessibility::UIA_PROPERTY_ID,
    ) -> windows::core::Result<VARIANT> {
        Ok(match propertyid {
            UIA_NamePropertyId => VARIANT::from("KeyLume"),
            UIA_ControlTypePropertyId => VARIANT::from(UIA_WindowControlTypeId.0),
            UIA_IsControlElementPropertyId | UIA_IsContentElementPropertyId => VARIANT::from(true),
            UIA_IsEnabledPropertyId => VARIANT::from(true),
            UIA_IsKeyboardFocusablePropertyId | UIA_HasKeyboardFocusPropertyId => {
                VARIANT::from(false)
            }
            UIA_FrameworkIdPropertyId => VARIANT::from("Win32"),
            UIA_ClassNamePropertyId => VARIANT::from("KeyLume.Settings"),
            _ => VARIANT::default(),
        })
    }

    fn HostRawElementProvider(&self) -> windows::core::Result<IRawElementProviderSimple> {
        // The native window provider still supplies non-client pieces such as
        // the caption buttons; our fragment contributes the client-area tree.
        unsafe { UiaHostProviderFromHwnd(self.shared.hwnd()) }
    }
}

impl IRawElementProviderFragment_Impl for RootProvider_Impl {
    fn Navigate(
        &self,
        direction: NavigateDirection,
    ) -> windows::core::Result<IRawElementProviderFragment> {
        match direction {
            NavigateDirection_FirstChild => self.first_last(false),
            NavigateDirection_LastChild => self.first_last(true),
            // Parent (the window is the root), siblings and unknown
            // directions are fragment boundaries: S_OK with a null interface.
            _ => null_result(),
        }
    }

    fn GetRuntimeId(&self) -> windows::core::Result<*mut SAFEARRAY> {
        Ok(std::ptr::null_mut())
    }

    fn BoundingRectangle(&self) -> windows::core::Result<UiaRect> {
        let (left, top, width, height) = self.shared.snapshot.read().window_rect;
        Ok(UiaRect {
            left,
            top,
            width,
            height,
        })
    }

    fn GetEmbeddedFragmentRoots(&self) -> windows::core::Result<*mut SAFEARRAY> {
        Ok(std::ptr::null_mut())
    }

    fn SetFocus(&self) -> windows::core::Result<()> {
        Ok(())
    }

    fn FragmentRoot(&self) -> windows::core::Result<IRawElementProviderFragmentRoot> {
        // Return the same COM identity that was handed to UIA; a freshly built
        // wrapper would look like an unrelated fragment root to the client.
        self.to_object().cast::<IRawElementProviderFragmentRoot>()
    }
}

impl IRawElementProviderFragmentRoot_Impl for RootProvider_Impl {
    fn ElementProviderFromPoint(
        &self,
        x: f64,
        y: f64,
    ) -> windows::core::Result<IRawElementProviderFragment> {
        let snapshot = self.shared.snapshot.read();
        let id = snapshot.nodes.iter().find_map(|n| {
            let (left, top, width, height) = n.rect;
            (x >= left && x <= left + width && y >= top && y <= top + height).then_some(n.id)
        });
        drop(snapshot);
        match id {
            Some(id) => Ok(element_fragment(&self.shared, id)),
            None => null_result(),
        }
    }

    fn GetFocus(&self) -> windows::core::Result<IRawElementProviderFragment> {
        let focused = self.shared.snapshot.read().focused;
        match focused {
            Some(id) => Ok(element_fragment(&self.shared, id)),
            None => null_result(),
        }
    }
}

#[implement(
    IRawElementProviderSimple,
    IRawElementProviderFragment,
    IInvokeProvider,
    IToggleProvider,
    IRangeValueProvider,
    ISelectionItemProvider,
    IExpandCollapseProvider,
    IValueProvider
)]
struct ElementProvider {
    shared: Arc<UiaShared>,
    id: i32,
}

impl ElementProvider {
    fn data(&self) -> windows::core::Result<ElementData> {
        node(&self.shared, self.id).ok_or_else(|| hresult_error(UIA_E_ELEMENTNOTAVAILABLE))
    }

    fn root(&self) -> RootProvider {
        RootProvider {
            shared: self.shared.clone(),
        }
    }
}

impl IRawElementProviderSimple_Impl for ElementProvider_Impl {
    fn ProviderOptions(&self) -> windows::core::Result<ProviderOptions> {
        Ok(ProviderOptions_ServerSideProvider)
    }

    fn GetPatternProvider(
        &self,
        patternid: windows::Win32::UI::Accessibility::UIA_PATTERN_ID,
    ) -> windows::core::Result<IUnknown> {
        let Some(d) = node(&self.shared, self.id) else {
            return Err(hresult_error(UIA_E_ELEMENTNOTAVAILABLE));
        };
        let supported = match patternid {
            UIA_InvokePatternId => supports_invoke(d.role),
            UIA_TogglePatternId => d.toggle.is_some(),
            UIA_RangeValuePatternId => d.range.is_some(),
            UIA_SelectionItemPatternId => supports_selection(d.role),
            UIA_ExpandCollapsePatternId => d.expanded.is_some(),
            UIA_ValuePatternId => d.role == A11yRole::Edit,
            _ => false,
        };
        if supported {
            self.to_object().cast::<IUnknown>()
        } else {
            null_result()
        }
    }

    fn GetPropertyValue(
        &self,
        propertyid: windows::Win32::UI::Accessibility::UIA_PROPERTY_ID,
    ) -> windows::core::Result<VARIANT> {
        let Some(d) = node(&self.shared, self.id) else {
            return Ok(VARIANT::default());
        };
        let focused = self.shared.snapshot.read().focused == Some(self.id);
        let v = match propertyid {
            UIA_NamePropertyId => VARIANT::from(d.name.as_str()),
            UIA_HelpTextPropertyId => VARIANT::from(d.help.as_str()),
            UIA_AutomationIdPropertyId => {
                let id = format!("keylume.{:?}", d.action);
                VARIANT::from(id.as_str())
            }
            UIA_ControlTypePropertyId => VARIANT::from(control_type(d.role)),
            UIA_IsControlElementPropertyId | UIA_IsContentElementPropertyId => VARIANT::from(true),
            UIA_IsEnabledPropertyId => VARIANT::from(true),
            UIA_IsKeyboardFocusablePropertyId => VARIANT::from(true),
            UIA_HasKeyboardFocusPropertyId => VARIANT::from(focused),
            UIA_IsOffscreenPropertyId => VARIANT::from(false),
            UIA_ClassNamePropertyId => VARIANT::from("KeyLume"),
            UIA_FrameworkIdPropertyId => VARIANT::from("Win32"),
            UIA_ToggleToggleStatePropertyId => match d.toggle {
                Some(on) => VARIANT::from(if on { 1i32 } else { 0i32 }),
                None => VARIANT::default(),
            },
            UIA_RangeValueValuePropertyId => match d.range {
                Some(r) => VARIANT::from(r.value),
                None => VARIANT::default(),
            },
            UIA_RangeValueMinimumPropertyId => match d.range {
                Some(r) => VARIANT::from(r.min),
                None => VARIANT::default(),
            },
            UIA_RangeValueMaximumPropertyId => match d.range {
                Some(r) => VARIANT::from(r.max),
                None => VARIANT::default(),
            },
            UIA_RangeValueSmallChangePropertyId => match d.range {
                Some(r) => VARIANT::from(r.small_change),
                None => VARIANT::default(),
            },
            UIA_RangeValueLargeChangePropertyId => match d.range {
                Some(r) => VARIANT::from(r.large_change),
                None => VARIANT::default(),
            },
            UIA_RangeValueIsReadOnlyPropertyId => VARIANT::from(false),
            UIA_ExpandCollapseExpandCollapseStatePropertyId => match d.expanded {
                Some(on) => VARIANT::from(if on { 1i32 } else { 0i32 }),
                None => VARIANT::default(),
            },
            UIA_SelectionItemIsSelectedPropertyId => match d.selected {
                Some(on) => VARIANT::from(on),
                None => VARIANT::default(),
            },
            UIA_ValueValuePropertyId => match d.value {
                Some(ref value) => VARIANT::from(value.as_str()),
                None => VARIANT::default(),
            },
            UIA_ValueIsReadOnlyPropertyId => VARIANT::from(d.role != A11yRole::Edit),
            _ => VARIANT::default(),
        };
        Ok(v)
    }

    fn HostRawElementProvider(&self) -> windows::core::Result<IRawElementProviderSimple> {
        null_result()
    }
}

impl IRawElementProviderFragment_Impl for ElementProvider_Impl {
    fn Navigate(
        &self,
        direction: NavigateDirection,
    ) -> windows::core::Result<IRawElementProviderFragment> {
        match direction {
            NavigateDirection_Parent => Ok(self.root().into()),
            NavigateDirection_NextSibling | NavigateDirection_PreviousSibling => {
                let snapshot = self.shared.snapshot.read();
                let pos = snapshot
                    .nodes
                    .iter()
                    .position(|n| n.id == self.id)
                    .ok_or_else(|| hresult_error(UIA_E_ELEMENTNOTAVAILABLE))?;
                let next = if direction == NavigateDirection_NextSibling {
                    snapshot.nodes.get(pos + 1).map(|n| n.id)
                } else {
                    pos.checked_sub(1)
                        .and_then(|p| snapshot.nodes.get(p))
                        .map(|n| n.id)
                };
                drop(snapshot);
                match next {
                    Some(id) => Ok(element_fragment(&self.shared, id)),
                    None => null_result(),
                }
            }
            _ => null_result(),
        }
    }

    fn GetRuntimeId(&self) -> windows::core::Result<*mut SAFEARRAY> {
        let psa = unsafe { SafeArrayCreateVector(VT_I4, 0, 2) };
        if psa.is_null() {
            return Err(E_OUTOFMEMORY.into());
        }
        // First value must be UiaAppendRuntimeId (3) so the host provider can
        // prepend its own id; the second value is unique within this fragment.
        const UIA_APPEND_RUNTIME_ID: i32 = 3;
        for (i, value) in [UIA_APPEND_RUNTIME_ID, self.id].into_iter().enumerate() {
            let index = i as i32;
            if let Err(e) =
                unsafe { SafeArrayPutElement(psa, &index, &value as *const i32 as *const c_void) }
            {
                unsafe {
                    let _ = SafeArrayDestroy(psa);
                }
                return Err(e);
            }
        }
        Ok(psa)
    }

    fn BoundingRectangle(&self) -> windows::core::Result<UiaRect> {
        let d = self.data()?;
        let (left, top, width, height) = d.rect;
        Ok(UiaRect {
            left,
            top,
            width,
            height,
        })
    }

    fn GetEmbeddedFragmentRoots(&self) -> windows::core::Result<*mut SAFEARRAY> {
        Ok(std::ptr::null_mut())
    }

    fn SetFocus(&self) -> windows::core::Result<()> {
        let d = self.data()?;
        self.shared.push_command(UiaCommand::Focus(d.action));
        Ok(())
    }

    fn FragmentRoot(&self) -> windows::core::Result<IRawElementProviderFragmentRoot> {
        Ok(self.root().into())
    }
}

impl IInvokeProvider_Impl for ElementProvider_Impl {
    fn Invoke(&self) -> windows::core::Result<()> {
        let d = self.data()?;
        if !supports_invoke(d.role) {
            return Err(hresult_error(UIA_E_NOTSUPPORTED));
        }
        self.shared.push_command(UiaCommand::Action(d.action));
        Ok(())
    }
}

impl IToggleProvider_Impl for ElementProvider_Impl {
    fn Toggle(&self) -> windows::core::Result<()> {
        let d = self.data()?;
        if d.role != A11yRole::CheckBox || d.toggle.is_none() {
            return Err(hresult_error(UIA_E_NOTSUPPORTED));
        }
        self.shared.push_command(UiaCommand::Action(d.action));
        Ok(())
    }

    fn ToggleState(&self) -> windows::core::Result<ToggleState> {
        let d = self.data()?;
        let on = d.toggle.ok_or_else(|| hresult_error(UIA_E_NOTSUPPORTED))?;
        Ok(ToggleState(if on { 1 } else { 0 }))
    }
}

impl IRangeValueProvider_Impl for ElementProvider_Impl {
    fn SetValue(&self, val: f64) -> windows::core::Result<()> {
        let d = self.data()?;
        let range = d.range.ok_or_else(|| hresult_error(UIA_E_NOTSUPPORTED))?;
        if !val.is_finite() || val < range.min || val > range.max {
            return Err(E_INVALIDARG.into());
        }
        let Action::Slider(kind) = d.action else {
            return Err(hresult_error(UIA_E_NOTSUPPORTED));
        };
        self.shared.push_command(UiaCommand::SetSlider(kind, val));
        Ok(())
    }

    fn Value(&self) -> windows::core::Result<f64> {
        let d = self.data()?;
        d.range
            .map(|r| r.value)
            .ok_or_else(|| hresult_error(UIA_E_NOTSUPPORTED))
    }

    fn IsReadOnly(&self) -> windows::core::Result<BOOL> {
        let d = self.data()?;
        if d.range.is_none() {
            return Err(hresult_error(UIA_E_NOTSUPPORTED));
        }
        Ok(BOOL::from(false))
    }

    fn Maximum(&self) -> windows::core::Result<f64> {
        let d = self.data()?;
        d.range
            .map(|r| r.max)
            .ok_or_else(|| hresult_error(UIA_E_NOTSUPPORTED))
    }

    fn Minimum(&self) -> windows::core::Result<f64> {
        let d = self.data()?;
        d.range
            .map(|r| r.min)
            .ok_or_else(|| hresult_error(UIA_E_NOTSUPPORTED))
    }

    fn LargeChange(&self) -> windows::core::Result<f64> {
        let d = self.data()?;
        d.range
            .map(|r| r.large_change)
            .ok_or_else(|| hresult_error(UIA_E_NOTSUPPORTED))
    }

    fn SmallChange(&self) -> windows::core::Result<f64> {
        let d = self.data()?;
        d.range
            .map(|r| r.small_change)
            .ok_or_else(|| hresult_error(UIA_E_NOTSUPPORTED))
    }
}

impl ISelectionItemProvider_Impl for ElementProvider_Impl {
    fn Select(&self) -> windows::core::Result<()> {
        let d = self.data()?;
        if !supports_selection(d.role) {
            return Err(hresult_error(UIA_E_NOTSUPPORTED));
        }
        self.shared.push_command(UiaCommand::Action(d.action));
        Ok(())
    }

    fn AddToSelection(&self) -> windows::core::Result<()> {
        self.Select()
    }

    fn RemoveFromSelection(&self) -> windows::core::Result<()> {
        let d = self.data()?;
        if !supports_selection(d.role) || d.selected == Some(true) {
            return Err(hresult_error(UIA_E_NOTSUPPORTED));
        }
        Ok(())
    }

    fn IsSelected(&self) -> windows::core::Result<BOOL> {
        let d = self.data()?;
        match d.selected {
            Some(selected) => Ok(BOOL::from(selected)),
            None => Err(hresult_error(UIA_E_NOTSUPPORTED)),
        }
    }

    fn SelectionContainer(&self) -> windows::core::Result<IRawElementProviderSimple> {
        let d = self.data()?;
        if !supports_selection(d.role) {
            return Err(hresult_error(UIA_E_NOTSUPPORTED));
        }
        Ok(root_provider(&self.shared))
    }
}

impl IExpandCollapseProvider_Impl for ElementProvider_Impl {
    fn Expand(&self) -> windows::core::Result<()> {
        let d = self.data()?;
        match d.expanded {
            Some(true) => Ok(()),
            Some(false) => {
                self.shared.push_command(UiaCommand::Action(d.action));
                Ok(())
            }
            None => Err(hresult_error(UIA_E_NOTSUPPORTED)),
        }
    }

    fn Collapse(&self) -> windows::core::Result<()> {
        let d = self.data()?;
        match d.expanded {
            Some(false) => Ok(()),
            Some(true) => {
                self.shared.push_command(UiaCommand::Action(d.action));
                Ok(())
            }
            None => Err(hresult_error(UIA_E_NOTSUPPORTED)),
        }
    }

    fn ExpandCollapseState(&self) -> windows::core::Result<ExpandCollapseState> {
        let d = self.data()?;
        let expanded = d
            .expanded
            .ok_or_else(|| hresult_error(UIA_E_NOTSUPPORTED))?;
        Ok(ExpandCollapseState(if expanded { 1 } else { 0 }))
    }
}

impl IValueProvider_Impl for ElementProvider_Impl {
    fn SetValue(&self, val: &PCWSTR) -> windows::core::Result<()> {
        let d = self.data()?;
        if d.role != A11yRole::Edit || d.action != Action::FocusFontSize {
            return Err(hresult_error(UIA_E_NOTSUPPORTED));
        }
        let Ok(text) = (unsafe { val.to_string() }) else {
            return Err(E_INVALIDARG.into());
        };
        let parsed: f64 = text
            .trim()
            .parse::<f64>()
            .map_err(|_| windows::core::Error::from(E_INVALIDARG))?;
        let rounded = parsed.round();
        if !rounded.is_finite() || rounded < FONT_SIZE_MIN as f64 || rounded > FONT_SIZE_MAX as f64
        {
            return Err(E_INVALIDARG.into());
        }
        self.shared.push_command(UiaCommand::SetFontSize(rounded));
        Ok(())
    }

    fn Value(&self) -> windows::core::Result<BSTR> {
        let d = self.data()?;
        if d.role != A11yRole::Edit {
            return Err(hresult_error(UIA_E_NOTSUPPORTED));
        }
        Ok(BSTR::from(d.value.unwrap_or_default()))
    }

    fn IsReadOnly(&self) -> windows::core::Result<BOOL> {
        let d = self.data()?;
        if d.role != A11yRole::Edit {
            return Err(hresult_error(UIA_E_NOTSUPPORTED));
        }
        Ok(BOOL::from(false))
    }
}

// Keep the `Interface` and `IUnknownImpl` imports used by the generated code in
// scope even when this module is compiled without optimisations.
#[allow(dead_code)]
fn _assert_interface_bounds(shared: &Arc<UiaShared>) {
    let _: IRawElementProviderSimple = RootProvider {
        shared: shared.clone(),
    }
    .into();
    let _: IUnknown = element_fragment(shared, 1).cast().unwrap();
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::UI::Accessibility::{
        IExpandCollapseProvider, IRangeValueProvider, ISelectionItemProvider, IToggleProvider,
        IValueProvider,
    };

    fn sample_shared() -> Arc<UiaShared> {
        let hwnd = HWND(std::ptr::null_mut());
        let nodes = vec![
            A11yNode {
                action: Action::Nav(super::super::view::Page::General),
                role: A11yRole::TabItem,
                name: "General".into(),
                help: String::new(),
                x: 10.0,
                y: 60.0,
                w: 80.0,
                h: 32.0,
                toggle_on: None,
                range: None,
                expanded: None,
                selected: Some(true),
                value: None,
            },
            A11yNode {
                action: Action::ToggleKey(crate::input::LockKey::Caps),
                role: A11yRole::CheckBox,
                name: "Caps Lock".into(),
                help: String::new(),
                x: 120.0,
                y: 80.0,
                w: 40.0,
                h: 22.0,
                toggle_on: Some(false),
                range: None,
                expanded: None,
                selected: None,
                value: None,
            },
            A11yNode {
                action: Action::Slider(SliderKind::Scale),
                role: A11yRole::Slider,
                name: "Scale".into(),
                help: String::new(),
                x: 120.0,
                y: 120.0,
                w: 200.0,
                h: 24.0,
                toggle_on: None,
                range: Some(A11yRange {
                    min: 80.0,
                    max: 150.0,
                    value: 100.0,
                    small_change: 5.0,
                    large_change: 10.0,
                }),
                expanded: None,
                selected: None,
                value: None,
            },
            A11yNode {
                action: Action::ToggleMonitorMenu,
                role: A11yRole::ComboBox,
                name: "Monitor".into(),
                help: "Primary".into(),
                x: 120.0,
                y: 160.0,
                w: 220.0,
                h: 32.0,
                toggle_on: None,
                range: None,
                expanded: Some(true),
                selected: None,
                value: None,
            },
            A11yNode {
                action: Action::FocusFontSize,
                role: A11yRole::Edit,
                name: "Font size".into(),
                help: String::new(),
                x: 120.0,
                y: 200.0,
                w: 80.0,
                h: 28.0,
                toggle_on: None,
                range: None,
                expanded: None,
                selected: None,
                value: Some("12".into()),
            },
        ];
        let shared = UiaShared::new(hwnd);
        *shared.snapshot.write() = build_snapshot(
            &nodes,
            100.0,
            200.0,
            1.5,
            760.0 * 1.5,
            600.0 * 1.5,
            Some(Action::Slider(SliderKind::Scale)),
        );
        shared
    }

    #[test]
    fn root_navigation_and_boundaries() {
        unsafe {
            let shared = sample_shared();
            let root: IRawElementProviderFragmentRoot = root_provider(&shared).cast().unwrap();
            let root_fragment: IRawElementProviderFragment = root.cast().unwrap();
            let first = root_fragment
                .Navigate(NavigateDirection_FirstChild)
                .unwrap();
            assert!(!first.as_raw().is_null());
            let rect = first.BoundingRectangle().unwrap();
            assert_eq!(rect.left, 115.0);
            assert_eq!(rect.top, 290.0);
            assert_eq!(rect.width, 120.0);

            let mut count = 1;
            let mut cur = first.clone();
            while let Ok(next) = cur.Navigate(NavigateDirection_NextSibling) {
                if next.as_raw().is_null() {
                    break;
                }
                count += 1;
                cur = next;
            }
            assert_eq!(count, 5, "all five controls are reachable as siblings");

            let last = root_fragment.Navigate(NavigateDirection_LastChild).unwrap();
            let last_edit: IValueProvider = last.cast().unwrap();
            assert_eq!(String::try_from(last_edit.Value().unwrap()).unwrap(), "12");

            let back = last.Navigate(NavigateDirection_PreviousSibling).unwrap();
            let back_combo: IExpandCollapseProvider = back.cast().unwrap();
            assert_eq!(back_combo.ExpandCollapseState().unwrap().0, 1);

            let parent = back.Navigate(NavigateDirection_Parent).unwrap();
            assert!(!parent.as_raw().is_null());

            let focus = root.GetFocus().unwrap();
            let focus_slider: IRangeValueProvider = focus.cast().unwrap();
            assert_eq!(focus_slider.Value().unwrap(), 100.0);

            let hit = root.ElementProviderFromPoint(300.0, 330.0).unwrap();
            let hit_toggle: IToggleProvider = hit.cast().unwrap();
            assert_eq!(hit_toggle.ToggleState().unwrap().0, 0);

            // Boundaries carry a null interface pointer with a success HRESULT.
            // The safe Rust wrapper maps a null out-pointer to Err(S_OK), so the
            // zero code here is the proof that COM saw S_OK + NULL.
            for result in [
                last.Navigate(NavigateDirection_NextSibling),
                first.Navigate(NavigateDirection_PreviousSibling),
                root_fragment.Navigate(NavigateDirection_Parent),
            ] {
                match result {
                    Err(e) => assert_eq!(e.code().0, 0),
                    Ok(p) => assert!(p.as_raw().is_null()),
                }
            }
        }
    }

    #[test]
    fn element_patterns_roundtrip() {
        unsafe {
            let shared = sample_shared();
            let root: IRawElementProviderFragmentRoot = root_provider(&shared).cast().unwrap();
            let root_fragment: IRawElementProviderFragment = root.cast().unwrap();
            let first = root_fragment
                .Navigate(NavigateDirection_FirstChild)
                .unwrap();

            let item: ISelectionItemProvider = first.cast().unwrap();
            assert!(item.IsSelected().unwrap().as_bool());
            item.Select().unwrap();
            assert!(matches!(
                shared.take_command(),
                Some(UiaCommand::Action(Action::Nav(_)))
            ));

            let second = first.Navigate(NavigateDirection_NextSibling).unwrap();
            let toggle: IToggleProvider = second.cast().unwrap();
            assert_eq!(toggle.ToggleState().unwrap().0, 0);
            toggle.Toggle().unwrap();
            assert!(matches!(
                shared.take_command(),
                Some(UiaCommand::Action(Action::ToggleKey(_)))
            ));

            let third = second.Navigate(NavigateDirection_NextSibling).unwrap();
            let range: IRangeValueProvider = third.cast().unwrap();
            assert_eq!(range.Value().unwrap(), 100.0);
            assert_eq!(range.Minimum().unwrap(), 80.0);
            assert_eq!(range.Maximum().unwrap(), 150.0);
            assert!(range.SetValue(100.0).is_ok());
            assert!(range.SetValue(10.0).is_err());
            assert!(matches!(
                shared.take_command(),
                Some(UiaCommand::SetSlider(SliderKind::Scale, _))
            ));

            let fourth = third.Navigate(NavigateDirection_NextSibling).unwrap();
            let combo: IExpandCollapseProvider = fourth.cast().unwrap();
            assert_eq!(combo.ExpandCollapseState().unwrap().0, 1);
            combo.Collapse().unwrap();
            assert!(matches!(
                shared.take_command(),
                Some(UiaCommand::Action(Action::ToggleMonitorMenu))
            ));

            let fifth = fourth.Navigate(NavigateDirection_NextSibling).unwrap();
            let edit: IValueProvider = fifth.cast().unwrap();
            assert_eq!(String::try_from(edit.Value().unwrap()).unwrap(), "12");
            assert!(!edit.IsReadOnly().unwrap().as_bool());
            edit.SetValue(windows::core::w!("14")).unwrap();
            assert!(matches!(
                shared.take_command(),
                Some(UiaCommand::SetFontSize(14.0))
            ));
            assert!(edit.SetValue(windows::core::w!("99")).is_err());
        }
    }
}
