//! A minimal UI Automation provider, so Narrator (and other screen readers)
//! can find the island and hear what it shows.
//!
//! The island has no keyboard focus and never activates, so it is one
//! element: the hit window (the island's rect, the window Narrator's touch /
//! mouse reading lands on) answers `WM_GETOBJECT` for `UiaRootObjectId` with
//! an `IRawElementProviderSimple` ([`Provider`]) that adds to the window's
//! own (host) provider:
//!
//! - **Name**: what the island shows (`dyn_style::speech::island_name`: the
//!   activity — "Volume 62%" — or "title, artist", the timer, the clock);
//! - **ControlType** Group, **LiveSetting** Polite, not keyboard focusable.
//!
//! Activities (HUD changes, charging, headphones) are announced without
//! moving focus: [`announce`] raises a UIA notification event with
//! `NotificationProcessing_MostRecent` (rapid volume steps collapse to the
//! latest value instead of queueing), falling back to `LiveRegionChanged`
//! on the element. Nothing is created or raised while no UIA client is
//! listening; the element is created on the first `WM_GETOBJECT` or the
//! first announcement (the hit window is registered with [`init`]).
//!
//! COM: the provider is `ProviderOptions_UseComThreading` on the UI thread's
//! STA, so UIA calls it there; its name sits behind a mutex anyway.

use std::cell::{Cell, RefCell};
use std::sync::{Arc, Mutex};

use windows::core::{implement, Error, IUnknown, Result, BSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Accessibility::{
    IRawElementProviderSimple, IRawElementProviderSimple_Impl, NotificationKind_Other,
    NotificationProcessing_MostRecent, Polite, ProviderOptions, ProviderOptions_ServerSideProvider,
    ProviderOptions_UseComThreading, UiaClientsAreListening, UiaDisconnectProvider, UiaHostProviderFromHwnd,
    UiaRaiseAutomationEvent, UiaRaiseAutomationPropertyChangedEvent, UiaRaiseNotificationEvent, UiaReturnRawElementProvider, UiaRootObjectId,
    UIA_AutomationIdPropertyId, UIA_ControlTypePropertyId, UIA_GroupControlTypeId, UIA_IsContentElementPropertyId,
    UIA_IsControlElementPropertyId, UIA_IsKeyboardFocusablePropertyId, UIA_LiveRegionChangedEventId,
    UIA_LiveSettingPropertyId, UIA_NamePropertyId, UIA_PATTERN_ID, UIA_PROPERTY_ID,
};
use windows::Win32::UI::WindowsAndMessaging::{WM_DESTROY, WM_GETOBJECT};

/// Groups the activity announcements, so a newer one replaces a pending one.
const ACTIVITY_ID: &str = "22ndDynamic.Activity";

/// The island's element: the hit window's host provider plus a name.
#[implement(IRawElementProviderSimple)]
struct Provider {
    /// The hit window (as an integer: the provider must not hold a raw HWND type).
    hwnd: isize,
    name: Arc<Mutex<String>>,
}

impl IRawElementProviderSimple_Impl for Provider_Impl {
    fn ProviderOptions(&self) -> Result<ProviderOptions> {
        Ok(ProviderOptions_ServerSideProvider | ProviderOptions_UseComThreading)
    }

    /// No control patterns: S_OK with no provider (`Error::empty` is S_OK).
    fn GetPatternProvider(&self, _pattern: UIA_PATTERN_ID) -> Result<IUnknown> {
        Err(Error::empty())
    }

    fn GetPropertyValue(&self, property: UIA_PROPERTY_ID) -> Result<VARIANT> {
        let p = property;
        Ok(if p == UIA_NamePropertyId {
            let name = self.name.lock().unwrap_or_else(|e| e.into_inner()).clone();
            VARIANT::from(BSTR::from(name))
        } else if p == UIA_ControlTypePropertyId {
            VARIANT::from(UIA_GroupControlTypeId.0)
        } else if p == UIA_LiveSettingPropertyId {
            VARIANT::from(Polite.0)
        } else if p == UIA_AutomationIdPropertyId {
            VARIANT::from("DynamicIsland")
        } else if p == UIA_IsControlElementPropertyId || p == UIA_IsContentElementPropertyId {
            VARIANT::from(true)
        } else if p == UIA_IsKeyboardFocusablePropertyId {
            VARIANT::from(false)
        } else {
            // Empty: the host provider (or UIA's default) answers.
            VARIANT::default()
        })
    }

    fn HostRawElementProvider(&self) -> Result<IRawElementProviderSimple> {
        // SAFETY: the hit window outlives the provider's use by UIA (it is
        // released in `WM_DESTROY`, see `message`).
        unsafe { UiaHostProviderFromHwnd(HWND(self.hwnd as *mut _)) }
    }
}

/// The provider handed out, and the name it reports.
struct Element {
    provider: IRawElementProviderSimple,
    name: Arc<Mutex<String>>,
}

thread_local! {
    /// Created on the first `WM_GETOBJECT`, or on the first announcement
    /// while a UIA client listens (no UIA work before either).
    static ELEMENT: RefCell<Option<Element>> = const { RefCell::new(None) };
    /// The name, also before the element exists.
    static NAME: RefCell<String> = const { RefCell::new(String::new()) };
    /// The hit window the element belongs to ([`init`]); 0 = none yet.
    static HIT: Cell<isize> = const { Cell::new(0) };
}

/// Remember the hit window (the island's element), so activities can be
/// announced before any client has asked the window for its provider (the
/// never-focused island is rarely queried). Call once it exists.
pub fn init(hit: HWND) {
    HIT.with(|h| h.set(hit.0 as isize));
}

/// The island's provider for `hwnd`, created on first use.
fn element(hwnd: isize) -> IRawElementProviderSimple {
    ELEMENT.with(|e| {
        let mut e = e.borrow_mut();
        let el = e.get_or_insert_with(|| {
            let name = Arc::new(Mutex::new(NAME.with(|n| n.borrow().clone())));
            let provider: IRawElementProviderSimple = Provider { hwnd, name: name.clone() }.into();
            Element { provider, name }
        });
        el.provider.clone()
    })
}

/// The hit window's UIA messages: `WM_GETOBJECT` for the root object gets
/// the island's provider; `WM_DESTROY` releases it. `None` for anything else.
pub fn message(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> Option<LRESULT> {
    match msg {
        // The object id is a 32-bit signed value in the low half of lParam.
        WM_GETOBJECT if lparam.0 as i32 == UiaRootObjectId => {
            HIT.with(|h| h.set(hwnd.0 as isize));
            let provider = element(hwnd.0 as isize);
            // SAFETY: answering this window's own WM_GETOBJECT with its parameters.
            Some(unsafe { UiaReturnRawElementProvider(hwnd, wparam, lparam, &provider) })
        }
        WM_DESTROY => {
            HIT.with(|h| h.set(0));
            // Tell UIA the window's provider is gone, then let clients drop it.
            // SAFETY: the documented release call for a window being destroyed.
            unsafe {
                let _ = UiaReturnRawElementProvider(hwnd, WPARAM(0), LPARAM(0), None::<&IRawElementProviderSimple>);
            }
            if let Some(el) = ELEMENT.with(|e| e.borrow_mut().take()) {
                // SAFETY: disconnecting our own provider.
                unsafe {
                    let _ = UiaDisconnectProvider(&el.provider);
                }
            }
            None
        }
        _ => None,
    }
}

/// What the island shows, as its accessible name; listening clients get a
/// Name property-changed event.
pub fn set_name(name: &str) {
    let old = NAME.with(|n| {
        let mut n = n.borrow_mut();
        (*n != name).then(|| std::mem::replace(&mut *n, name.to_string()))
    });
    let Some(old) = old else { return };
    let provider = ELEMENT.with(|e| {
        e.borrow().as_ref().map(|el| {
            *el.name.lock().unwrap_or_else(|p| p.into_inner()) = name.to_string();
            el.provider.clone()
        })
    });
    let Some(provider) = provider else { return };
    // SAFETY: plain UIA calls with our own provider.
    unsafe {
        if UiaClientsAreListening().as_bool() {
            let (old, new) = (VARIANT::from(BSTR::from(old)), VARIANT::from(BSTR::from(name)));
            let _ = UiaRaiseAutomationPropertyChangedEvent(&provider, UIA_NamePropertyId, &old, &new);
        }
    }
}

/// Speak `text` (an activity) without moving focus: a notification that
/// replaces any pending one of ours, or a live-region change on the island
/// if notifications are unavailable. Only while a UIA client listens; the
/// element is created here if no client has asked for it yet.
pub fn announce(text: &str) {
    if text.is_empty() {
        return;
    }
    // SAFETY: plain UIA calls with our own provider.
    unsafe {
        if !UiaClientsAreListening().as_bool() {
            return;
        }
        let hit = HIT.with(|h| h.get());
        if hit == 0 {
            return;
        }
        let provider = element(hit);
        let shown = UiaRaiseNotificationEvent(
            &provider,
            NotificationKind_Other,
            NotificationProcessing_MostRecent,
            &BSTR::from(text),
            &BSTR::from(ACTIVITY_ID),
        );
        if shown.is_err() {
            let _ = UiaRaiseAutomationEvent(&provider, UIA_LiveRegionChangedEventId);
        }
    }
}
