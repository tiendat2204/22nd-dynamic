//! Windows Focus sessions (`Windows.UI.Shell.FocusSessionManager`): whether Focus is
//! on, and its change event. Reading is not a Limited Access Feature (starting or
//! ending a session is, and this never does either).
//!
//! Event-driven: one `IsFocusActiveChanged` subscription, nothing polled. The handler
//! runs on a thread-pool thread: hop to the UI thread before touching the island.

use windows::Foundation::TypedEventHandler;
use windows::UI::Shell::FocusSessionManager;

/// The Focus subscription; dropping it unsubscribes.
pub struct FocusWatch {
    manager: FocusSessionManager,
    token: i64,
}

impl FocusWatch {
    /// Subscribe: `on_change(active)` on every change (any thread). Returns the watch and
    /// whether Focus is on now, or `None` where Windows has no Focus sessions
    /// (before Windows 11, or the API refuses).
    pub fn start(on_change: impl Fn(bool) + Send + Sync + 'static) -> Option<(FocusWatch, bool)> {
        if !FocusSessionManager::IsSupported().unwrap_or(false) {
            return None;
        }
        let manager = FocusSessionManager::GetDefault().ok()?;
        let handler = TypedEventHandler::<FocusSessionManager, windows_core::IInspectable>::new(move |sender, _| {
            if let Some(m) = sender.as_ref() {
                if let Ok(on) = m.IsFocusActive() {
                    on_change(on);
                }
            }
            Ok(())
        });
        let token = manager.IsFocusActiveChanged(&handler).ok()?;
        let on = manager.IsFocusActive().unwrap_or(false);
        Some((FocusWatch { manager, token }, on))
    }

    /// Focus is on now (read on demand; `false` when the call fails).
    pub fn is_active(&self) -> bool {
        self.manager.IsFocusActive().unwrap_or(false)
    }
}

impl Drop for FocusWatch {
    fn drop(&mut self) {
        let _ = self.manager.RemoveIsFocusActiveChanged(self.token);
    }
}

/// Focus is on now, without subscribing (`None`: no Focus sessions here).
pub fn focus_active() -> Option<bool> {
    if !FocusSessionManager::IsSupported().unwrap_or(false) {
        return None;
    }
    FocusSessionManager::GetDefault().ok()?.IsFocusActive().ok()
}
