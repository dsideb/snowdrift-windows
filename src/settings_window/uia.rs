//! What Narrator (UI Automation) says for the sliders, tabs, switches and
//! drop-down lists.
//!
//! The standard controls' own UI Automation support says the wrong thing
//! here: a trackbar reads its raw position as a percentage, tabs (radio
//! buttons) read as "radio button, not selected", switches as check boxes,
//! and a drop-down reads as collapsed while our own list (dropdown.rs) is
//! open. Dynamic annotation (IAccPropServices) cannot fix that, as UI
//! Automation ignores annotated values and patterns. So each of these
//! answers WM_GETOBJECT with a provider of its own.
//!
//! Such a provider replaces the standard control's support: only the
//! window's own (name from its text or annotation, focus, position on
//! screen) is still added. So each provider gives its control type, value
//! or state, and raises the change events the control used to raise.
//! Drop-downs also give their name (their text is their value).
//!
//! Our open list is not a real list, so the item moved to in it is
//! announced with UI Automation notifications.

use std::cell::RefCell;
use std::collections::HashMap;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Accessibility::{
    ExpandCollapseState, ExpandCollapseState_Collapsed, ExpandCollapseState_Expanded,
    IExpandCollapseProvider, IExpandCollapseProvider_Impl,
    UIA_ExpandCollapseExpandCollapseStatePropertyId, UIA_ExpandCollapsePatternId,
};
use windows::Win32::UI::Accessibility::{
    IRangeValueProvider, IRangeValueProvider_Impl, IRawElementProviderSimple,
    IRawElementProviderSimple_Impl, ISelectionItemProvider, ISelectionItemProvider_Impl,
    IValueProvider, IValueProvider_Impl, NotificationKind_ActionCompleted,
    NotificationProcessing_MostRecent, ProviderOptions, ProviderOptions_ServerSideProvider,
    ProviderOptions_UseComThreading, UIA_ControlTypePropertyId, UIA_PATTERN_ID, UIA_PROPERTY_ID,
    UIA_PositionInSetPropertyId, UIA_RangeValuePatternId, UIA_RangeValueValuePropertyId,
    UIA_SelectionItem_ElementSelectedEventId, UIA_SelectionItemIsSelectedPropertyId,
    UIA_SelectionItemPatternId, UIA_SizeOfSetPropertyId, UIA_SliderControlTypeId,
    UIA_TabItemControlTypeId, UIA_ValuePatternId, UIA_ValueValuePropertyId, UiaClientsAreListening,
    UiaDisconnectProvider, UiaHostProviderFromHwnd, UiaRaiseAutomationEvent,
    UiaRaiseAutomationPropertyChangedEvent, UiaRaiseNotificationEvent, UiaReturnRawElementProvider,
    UiaRootObjectId,
};
use windows::Win32::UI::Accessibility::{
    IToggleProvider, IToggleProvider_Impl, ToggleState, ToggleState_Off, ToggleState_On,
    UIA_ButtonControlTypeId, UIA_LocalizedControlTypePropertyId, UIA_TogglePatternId,
    UIA_ToggleToggleStatePropertyId,
};
use windows::Win32::UI::Accessibility::{UIA_ComboBoxControlTypeId, UIA_NamePropertyId};
use windows::Win32::UI::Controls::{TBM_GETPAGESIZE, TBM_SETPOS};
use windows::Win32::UI::Input::KeyboardAndMouse::{VK_ESCAPE, VK_F4};
use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::{
    BM_CLICK, BM_GETCHECK, GetDlgCtrlID, GetParent, PostMessageW, SendMessageW, WM_GETOBJECT,
    WM_HSCROLL, WM_NCDESTROY,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CB_GETCOUNT, CB_GETCURSEL, CB_SETCURSEL, CBN_SELCHANGE, WM_COMMAND, WM_KEYDOWN,
};
use windows::core::{
    BOOL, BSTR, Error, IUnknown, IUnknownImpl, Interface, PCWSTR, Result, implement,
};

use super::{ID_TAB0, Slider, TAB, TABS, TBM_GETPOS, slider};

/// The subclass id of `proc_` (the combo boxes use 1).
const SUBCLASS: usize = 0x5541;

#[derive(Clone, Copy)]
enum Kind {
    /// A slider, by its id (the trackbar's control id).
    Slider(i32),
    /// A tab, by its index.
    Tab(usize),
    /// An on/off switch (a check box underneath).
    Switch,
    /// A drop-down list (a combo box underneath, with our own open list).
    Combo,
}

thread_local! {
    /// The providers handed out, by window: kept to raise events on, and to
    /// disconnect when the window goes.
    static PROVIDERS: RefCell<HashMap<isize, IRawElementProviderSimple>> =
        RefCell::new(HashMap::new());
}

/// Gives a slider (trackbar) its own provider.
pub(super) fn attach_slider(tb: HWND) {
    attach(tb);
}

/// Gives an on/off switch (check box) its own provider: it reads as
/// Windows 10's "toggle switch, on/off", not "check box, checked".
pub(super) fn attach_switch(button: HWND) {
    attach(button);
}

/// Gives a drop-down (combo box) its own provider: it reads as expanded
/// while our own list (dropdown.rs) is open, which the combo box can't know.
/// A provider of our own replaces the standard combo box's whole UI
/// Automation support (not just the parts we override, as it does for the
/// other controls), so this one gives the name, value and type too.
pub(super) fn attach_combo(combo: HWND) {
    attach(combo);
}

/// Gives a tab (radio button) its own provider.
pub(super) fn attach_tab(button: HWND) {
    attach(button);
}

fn attach(hwnd: HWND) {
    unsafe {
        let _ = SetWindowSubclass(hwnd, Some(proc_), SUBCLASS, 0);
    }
}

fn kind_of(hwnd: HWND) -> Option<Kind> {
    let id = unsafe { GetDlgCtrlID(hwnd) };
    if slider(id).is_some() {
        Some(Kind::Slider(id))
    } else if (ID_TAB0..ID_TAB0 + TABS.len() as i32).contains(&id) {
        Some(Kind::Tab((id - ID_TAB0) as usize))
    } else if (200..300).contains(&id) {
        Some(Kind::Switch)
    } else if (300..400).contains(&id) {
        Some(Kind::Combo)
    } else {
        None
    }
}

fn provider(hwnd: HWND) -> Option<IRawElementProviderSimple> {
    PROVIDERS.with(|p| p.borrow().get(&(hwnd.0 as isize)).cloned())
}

unsafe extern "system" fn proc_(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    _data: usize,
) -> LRESULT {
    unsafe {
        match msg {
            WM_GETOBJECT if lparam.0 as i32 == UiaRootObjectId => {
                let p = provider(hwnd).or_else(|| {
                    let kind = kind_of(hwnd)?;
                    let p: IRawElementProviderSimple = Element {
                        window: hwnd.0 as isize,
                        kind,
                    }
                    .into();
                    PROVIDERS.with(|m| m.borrow_mut().insert(hwnd.0 as isize, p.clone()));
                    Some(p)
                });
                match p {
                    Some(p) => UiaReturnRawElementProvider(hwnd, wparam, lparam, &p),
                    None => DefSubclassProc(hwnd, msg, wparam, lparam),
                }
            }
            WM_NCDESTROY => {
                if let Some(p) = PROVIDERS.with(|m| m.borrow_mut().remove(&(hwnd.0 as isize))) {
                    // Tells UI Automation the window's provider is gone.
                    UiaReturnRawElementProvider(hwnd, WPARAM(0), LPARAM(0), None);
                    let _ = UiaDisconnectProvider(&p);
                }
                let _ = RemoveWindowSubclass(hwnd, Some(proc_), SUBCLASS);
                DefSubclassProc(hwnd, msg, wparam, lparam)
            }
            _ => DefSubclassProc(hwnd, msg, wparam, lparam),
        }
    }
}

/// How Narrator says a unit; `one`: after the number 1.
fn spoken_unit(unit: &str, one: bool) -> &str {
    match (unit, one) {
        ("%", _) => "percent",
        ("×", _) => "times",
        ("px", false) => "pixels",
        ("px", true) => "pixel",
        ("px/s", false) => "pixels per second",
        ("px/s", true) => "pixel per second",
        ("px/min", false) => "pixels per minute",
        ("px/min", true) => "pixel per minute",
        ("s", false) => "seconds",
        ("s", true) => "second",
        ("min", false) => "minutes",
        ("min", true) => "minute",
        (u, _) => u,
    }
}

/// A slider's value as its number box shows it, with its unit in words:
/// "80 percent", "2.5 seconds".
pub(super) fn spoken_value(sl: &Slider, pos: i32) -> String {
    let n = sl.show(pos);
    if sl.unit.is_empty() {
        n
    } else {
        let unit = spoken_unit(sl.unit, n == "1");
        format!("{n} {unit}")
    }
}

/// The unit in words, for the number box's name: "Wind strength in percent".
pub(super) fn unit_words(unit: &str) -> &str {
    spoken_unit(unit, false)
}

/// The slider moved (by any means): Narrator reads its new value.
pub(super) fn slider_changed(tb: HWND, old: i32, new: i32) {
    let Some(p) = provider(tb) else { return };
    let Some(sl) = slider(unsafe { GetDlgCtrlID(tb) }) else {
        return;
    };
    if old == new || !listening() {
        return;
    }
    unsafe {
        let _ = UiaRaiseAutomationPropertyChangedEvent(
            &p,
            UIA_ValueValuePropertyId,
            &VARIANT::from(BSTR::from(spoken_value(sl, old))),
            &VARIANT::from(BSTR::from(spoken_value(sl, new))),
        );
        let _ = UiaRaiseAutomationPropertyChangedEvent(
            &p,
            UIA_RangeValueValuePropertyId,
            &VARIANT::from(f64::from(old) * sl.step),
            &VARIANT::from(f64::from(new) * sl.step),
        );
    }
}

/// A switch was flipped (clicked, Space, or Toggle from UI Automation): its
/// own provider replaces the check box's, so the check box's state events
/// no longer reach Narrator, and the change is raised here.
pub(super) fn switch_changed(button: HWND, on: bool) {
    let Some(p) = provider(button) else { return };
    if !listening() {
        return;
    }
    let state = |on: bool| {
        VARIANT::from(if on {
            ToggleState_On.0
        } else {
            ToggleState_Off.0
        })
    };
    unsafe {
        let _ = UiaRaiseAutomationPropertyChangedEvent(
            &p,
            UIA_ToggleToggleStatePropertyId,
            &state(!on),
            &state(on),
        );
    }
}

/// Our list of `combo` opened or closed.
pub(crate) fn combo_expanded(combo: HWND, open: bool) {
    let Some(p) = provider(combo) else { return };
    if !listening() {
        return;
    }
    let state = |open: bool| {
        VARIANT::from(if open {
            ExpandCollapseState_Expanded.0
        } else {
            ExpandCollapseState_Collapsed.0
        })
    };
    unsafe {
        let _ = UiaRaiseAutomationPropertyChangedEvent(
            &p,
            UIA_ExpandCollapseExpandCollapseStatePropertyId,
            &state(!open),
            &state(open),
        );
    }
}

/// The tab shown changed from `old` to `new`.
pub(super) fn tab_changed(parent: HWND, old: usize, new: usize) {
    if old == new || !listening() {
        return;
    }
    let button = |i: usize| super::item(parent, ID_TAB0 + i as i32);
    unsafe {
        if let Some(p) = provider(button(old)) {
            let _ = UiaRaiseAutomationPropertyChangedEvent(
                &p,
                UIA_SelectionItemIsSelectedPropertyId,
                &VARIANT::from(true),
                &VARIANT::from(false),
            );
        }
        // A tab chosen with the mouse or arrows has the focus and already
        // reads as selected (see IsSelected): saying it again is noise.
        let focused = windows::Win32::UI::Input::KeyboardAndMouse::GetFocus() == button(new);
        if !focused && let Some(p) = provider(button(new)) {
            let _ = UiaRaiseAutomationPropertyChangedEvent(
                &p,
                UIA_SelectionItemIsSelectedPropertyId,
                &VARIANT::from(false),
                &VARIANT::from(true),
            );
            let _ = UiaRaiseAutomationEvent(&p, UIA_SelectionItem_ElementSelectedEventId);
        }
    }
}

fn combo_value(combo: HWND) -> String {
    let sel = unsafe { SendMessageW(combo, CB_GETCURSEL, None, None).0 };
    super::combo_text(combo, sel)
}

/// A drop-down's value changed (from its list, or Up/Down on the field).
pub(super) fn combo_value_changed(combo: HWND) {
    let Some(p) = provider(combo) else { return };
    if !listening() {
        return;
    }
    unsafe {
        let _ = UiaRaiseAutomationPropertyChangedEvent(
            &p,
            UIA_ValueValuePropertyId,
            &VARIANT::default(),
            &VARIANT::from(BSTR::from(combo_value(combo))),
        );
    }
}

/// Says `text` for `combo` (an item moved to in its open list), replacing
/// anything still being said about the list.
pub(crate) fn announce(combo: HWND, text: &str) {
    if !listening() {
        return;
    }
    unsafe {
        if let Some(p) = provider(combo).or_else(|| UiaHostProviderFromHwnd(combo).ok()) {
            let _ = UiaRaiseNotificationEvent(
                &p,
                NotificationKind_ActionCompleted,
                NotificationProcessing_MostRecent,
                &BSTR::from(text),
                &BSTR::from("SnowdriftDropDownItem"),
            );
        }
    }
}

/// Says `text` (a preset loaded, saved or deleted) from `hwnd`.
pub(crate) fn notify(hwnd: HWND, text: &str) {
    if !listening() {
        return;
    }
    unsafe {
        if let Ok(p) = UiaHostProviderFromHwnd(hwnd) {
            let _ = UiaRaiseNotificationEvent(
                &p,
                NotificationKind_ActionCompleted,
                NotificationProcessing_MostRecent,
                &BSTR::from(text),
                &BSTR::from("SnowdriftPresetStatus"),
            );
        }
    }
}

fn listening() -> bool {
    unsafe { UiaClientsAreListening().as_bool() }
}

#[implement(
    IRawElementProviderSimple,
    IValueProvider,
    IRangeValueProvider,
    ISelectionItemProvider,
    IToggleProvider,
    IExpandCollapseProvider
)]
struct Element {
    /// The window, as a number (COM objects must be Send and Sync).
    window: isize,
    kind: Kind,
}

impl Element {
    fn hwnd(&self) -> HWND {
        HWND(self.window as *mut _)
    }

    fn slider(&self) -> Result<(&'static Slider, i32)> {
        match self.kind {
            Kind::Slider(id) => {
                let sl = slider(id).ok_or_else(Error::empty)?;
                let pos = unsafe { SendMessageW(self.hwnd(), TBM_GETPOS, None, None).0 as i32 };
                Ok((sl, pos))
            }
            _ => Err(Error::empty()),
        }
    }

    /// Chooses the drop-down's item `text` as the user would.
    fn choose(&self, text: &str) -> Result<()> {
        let combo = self.hwnd();
        let n = unsafe { SendMessageW(combo, CB_GETCOUNT, None, None).0 };
        let i = (0..n)
            .find(|&i| super::combo_text(combo, i).eq_ignore_ascii_case(text.trim()))
            .ok_or_else(|| Error::from(windows::Win32::Foundation::E_INVALIDARG))?;
        unsafe {
            if SendMessageW(combo, CB_GETCURSEL, None, None).0 != i {
                SendMessageW(combo, CB_SETCURSEL, Some(WPARAM(i as usize)), None);
                let id = GetDlgCtrlID(combo) as usize & 0xffff;
                if let Ok(parent) = GetParent(combo) {
                    let _ = PostMessageW(
                        Some(parent),
                        WM_COMMAND,
                        WPARAM(id | ((CBN_SELCHANGE as usize) << 16)),
                        LPARAM(combo.0 as isize),
                    );
                }
            }
        }
        Ok(())
    }

    /// Moves the slider to `pos` as the user would: the window applies it.
    fn move_to(&self, sl: &Slider, pos: i32) {
        let pos = pos.clamp(sl.min, sl.max);
        unsafe {
            SendMessageW(
                self.hwnd(),
                TBM_SETPOS,
                Some(WPARAM(1)),
                Some(LPARAM(pos as isize)),
            );
            if let Ok(parent) = GetParent(self.hwnd()) {
                // TB_THUMBPOSITION (4) | position.
                SendMessageW(
                    parent,
                    WM_HSCROLL,
                    Some(WPARAM(4 | ((pos as u16 as usize) << 16))),
                    Some(LPARAM(self.hwnd().0 as isize)),
                );
            }
        }
    }
}

impl IRawElementProviderSimple_Impl for Element_Impl {
    fn ProviderOptions(&self) -> Result<ProviderOptions> {
        Ok(ProviderOptions(
            ProviderOptions_ServerSideProvider.0 | ProviderOptions_UseComThreading.0,
        ))
    }

    fn GetPatternProvider(&self, pattern: UIA_PATTERN_ID) -> Result<IUnknown> {
        let wanted = match self.kind {
            Kind::Combo if pattern == UIA_ValuePatternId => true,
            Kind::Slider(_) => pattern == UIA_ValuePatternId || pattern == UIA_RangeValuePatternId,
            Kind::Tab(_) => pattern == UIA_SelectionItemPatternId,
            Kind::Switch => pattern == UIA_TogglePatternId,
            Kind::Combo => pattern == UIA_ExpandCollapsePatternId,
        };
        if !wanted {
            // None: the standard control's own provider answers.
            return Err(Error::empty());
        }
        let me: IRawElementProviderSimple = self.to_interface();
        if pattern == UIA_ValuePatternId {
            me.cast::<IValueProvider>()?.cast()
        } else if pattern == UIA_RangeValuePatternId {
            me.cast::<IRangeValueProvider>()?.cast()
        } else if pattern == UIA_ExpandCollapsePatternId {
            me.cast::<IExpandCollapseProvider>()?.cast()
        } else if pattern == UIA_TogglePatternId {
            me.cast::<IToggleProvider>()?.cast()
        } else {
            me.cast::<ISelectionItemProvider>()?.cast()
        }
    }

    fn GetPropertyValue(&self, property: UIA_PROPERTY_ID) -> Result<VARIANT> {
        // An empty VARIANT: the standard control's own provider answers.
        let v = match self.kind {
            Kind::Slider(_) if property == UIA_ControlTypePropertyId => {
                VARIANT::from(UIA_SliderControlTypeId.0)
            }
            Kind::Tab(_) if property == UIA_ControlTypePropertyId => {
                VARIANT::from(UIA_TabItemControlTypeId.0)
            }
            Kind::Tab(i) if property == UIA_PositionInSetPropertyId => VARIANT::from(i as i32 + 1),
            Kind::Tab(_) if property == UIA_SizeOfSetPropertyId => VARIANT::from(TABS.len() as i32),
            // As Windows 10's own toggle switches (XAML ToggleSwitch) read.
            Kind::Switch if property == UIA_ControlTypePropertyId => {
                VARIANT::from(UIA_ButtonControlTypeId.0)
            }
            Kind::Switch if property == UIA_LocalizedControlTypePropertyId => {
                VARIANT::from(BSTR::from("toggle switch"))
            }
            Kind::Combo if property == UIA_ControlTypePropertyId => {
                VARIANT::from(UIA_ComboBoxControlTypeId.0)
            }
            Kind::Combo if property == UIA_NamePropertyId => {
                let id = unsafe { GetDlgCtrlID(self.hwnd()) };
                VARIANT::from(BSTR::from(super::combo_label(id)))
            }
            _ => VARIANT::default(),
        };
        Ok(v)
    }

    fn HostRawElementProvider(&self) -> Result<IRawElementProviderSimple> {
        unsafe { UiaHostProviderFromHwnd(self.hwnd()) }
    }
}

impl IValueProvider_Impl for Element_Impl {
    fn SetValue(&self, val: &PCWSTR) -> Result<()> {
        let text = unsafe { val.to_string() }.unwrap_or_default();
        if let Kind::Combo = self.kind {
            return self.choose(&text);
        }
        let (sl, _) = self.slider()?;
        let pos = sl
            .parse(&text)
            .ok_or_else(|| Error::from(windows::Win32::Foundation::E_INVALIDARG))?;
        self.move_to(sl, pos);
        Ok(())
    }

    fn Value(&self) -> Result<BSTR> {
        if let Kind::Combo = self.kind {
            return Ok(BSTR::from(combo_value(self.hwnd())));
        }
        let (sl, pos) = self.slider()?;
        Ok(BSTR::from(spoken_value(sl, pos)))
    }

    fn IsReadOnly(&self) -> Result<BOOL> {
        // Not for a drop-down either: Narrator would say "read-only".
        Ok(false.into())
    }
}

impl IRangeValueProvider_Impl for Element_Impl {
    fn SetValue(&self, val: f64) -> Result<()> {
        let (sl, _) = self.slider()?;
        self.move_to(sl, (val / sl.step).round() as i32);
        Ok(())
    }

    fn Value(&self) -> Result<f64> {
        let (sl, pos) = self.slider()?;
        Ok(f64::from(pos) * sl.step)
    }

    fn IsReadOnly(&self) -> Result<BOOL> {
        Ok(false.into())
    }

    fn Maximum(&self) -> Result<f64> {
        let (sl, _) = self.slider()?;
        Ok(f64::from(sl.max) * sl.step)
    }

    fn Minimum(&self) -> Result<f64> {
        let (sl, _) = self.slider()?;
        Ok(f64::from(sl.min) * sl.step)
    }

    fn LargeChange(&self) -> Result<f64> {
        let (sl, _) = self.slider()?;
        let page = unsafe { SendMessageW(self.hwnd(), TBM_GETPAGESIZE, None, None).0 };
        Ok(page as f64 * sl.step)
    }

    fn SmallChange(&self) -> Result<f64> {
        let (sl, _) = self.slider()?;
        Ok(sl.step)
    }
}

impl ISelectionItemProvider_Impl for Element_Impl {
    fn Select(&self) -> Result<()> {
        unsafe {
            // Posted: not inside UI Automation's call.
            let _ = PostMessageW(Some(self.hwnd()), BM_CLICK, WPARAM(0), LPARAM(0));
        }
        Ok(())
    }

    fn AddToSelection(&self) -> Result<()> {
        self.Select()
    }

    fn RemoveFromSelection(&self) -> Result<()> {
        Err(Error::from(windows::Win32::Foundation::E_FAIL))
    }

    fn IsSelected(&self) -> Result<BOOL> {
        let Kind::Tab(i) = self.kind else {
            return Err(Error::empty());
        };
        // A tab takes the focus as it is pressed but is shown only when the
        // press ends: a focused tab is the one being chosen.
        let focused =
            unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetFocus() } == self.hwnd();
        Ok((TAB.get() == i || focused).into())
    }

    fn SelectionContainer(&self) -> Result<IRawElementProviderSimple> {
        Err(Error::empty())
    }
}

impl IToggleProvider_Impl for Element_Impl {
    fn Toggle(&self) -> Result<()> {
        unsafe {
            // Posted: not inside UI Automation's call.
            let _ = PostMessageW(Some(self.hwnd()), BM_CLICK, WPARAM(0), LPARAM(0));
        }
        Ok(())
    }

    fn ToggleState(&self) -> Result<ToggleState> {
        let on = unsafe { SendMessageW(self.hwnd(), BM_GETCHECK, None, None).0 } != 0;
        Ok(if on { ToggleState_On } else { ToggleState_Off })
    }
}

impl IExpandCollapseProvider_Impl for Element_Impl {
    // Posted as keys: the settings window's message loop opens and closes
    // our list on F4 and Esc (and not inside UI Automation's call).
    fn Expand(&self) -> Result<()> {
        if crate::dropdown::open_for() != Some(self.hwnd()) {
            unsafe {
                let _ = PostMessageW(
                    Some(self.hwnd()),
                    WM_KEYDOWN,
                    WPARAM(VK_F4.0.into()),
                    LPARAM(0),
                );
            }
        }
        Ok(())
    }

    fn Collapse(&self) -> Result<()> {
        if crate::dropdown::open_for() == Some(self.hwnd()) {
            unsafe {
                let _ = PostMessageW(
                    Some(self.hwnd()),
                    WM_KEYDOWN,
                    WPARAM(VK_ESCAPE.0.into()),
                    LPARAM(0),
                );
            }
        }
        Ok(())
    }

    fn ExpandCollapseState(&self) -> Result<ExpandCollapseState> {
        Ok(if crate::dropdown::open_for() == Some(self.hwnd()) {
            ExpandCollapseState_Expanded
        } else {
            ExpandCollapseState_Collapsed
        })
    }
}
