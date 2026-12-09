//! Online / offline from the network connectivity hint (`NotifyNetworkConnectivityHintChange`,
//! Windows 10 2004+). The callback runs on a system thread and only posts to the worker.

use crate::worker::{Msg, Waker};
use std::ffi::c_void;
use std::sync::Arc;
use windows::Win32::Foundation::{HANDLE, NO_ERROR};
use windows::Win32::NetworkManagement::IpHelper::{CancelMibChangeNotify2, NotifyNetworkConnectivityHintChange};
use windows::Win32::Networking::WinSock::{
    NetworkConnectivityLevelHintConstrainedInternetAccess, NetworkConnectivityLevelHintInternetAccess,
    NL_NETWORK_CONNECTIVITY_HINT, NL_NETWORK_CONNECTIVITY_LEVEL_HINT,
};

/// Internet (also behind a captive portal or a metered limit) counts as online; local-only
/// or none as offline.
pub(crate) fn is_online(level: NL_NETWORK_CONNECTIVITY_LEVEL_HINT) -> bool {
    level == NetworkConnectivityLevelHintInternetAccess || level == NetworkConnectivityLevelHintConstrainedInternetAccess
}

unsafe extern "system" fn hint_changed(ctx: *const c_void, hint: NL_NETWORK_CONNECTIVITY_HINT) {
    // SAFETY: ctx is the `Arc<Waker>` leaked in `NetworkWatch::new`, alive until the
    // registration is cancelled.
    let waker = unsafe { &*(ctx as *const Waker) };
    waker.send(Msg::Network(is_online(hint.ConnectivityLevel)));
}

/// The registration; dropping it cancels the notification (waiting for a running callback).
pub(crate) struct NetworkWatch {
    handle: HANDLE,
    ctx: *const Waker,
}

impl NetworkWatch {
    /// Registers; the current state arrives right away as the first `Msg::Network` (the
    /// worker takes it as the baseline).
    pub fn new(waker: &Arc<Waker>) -> Option<NetworkWatch> {
        let ctx = Arc::into_raw(waker.clone());
        let mut handle = HANDLE::default();
        // SAFETY: `ctx` stays valid until `Drop` (after the cancel).
        let r = unsafe { NotifyNetworkConnectivityHintChange(Some(hint_changed), Some(ctx.cast()), true, &mut handle) };
        if r != NO_ERROR {
            // SAFETY: not registered: take the reference back.
            drop(unsafe { Arc::from_raw(ctx) });
            return None;
        }
        Some(NetworkWatch { handle, ctx })
    }
}

impl Drop for NetworkWatch {
    fn drop(&mut self) {
        // SAFETY: cancels our own registration; no callback runs after it returns.
        unsafe {
            let _ = CancelMibChangeNotify2(self.handle);
            drop(Arc::from_raw(self.ctx));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Networking::WinSock::{NetworkConnectivityLevelHintLocalAccess, NetworkConnectivityLevelHintNone};

    #[test]
    fn internet_levels_are_online() {
        assert!(is_online(NetworkConnectivityLevelHintInternetAccess));
        assert!(is_online(NetworkConnectivityLevelHintConstrainedInternetAccess));
        assert!(!is_online(NetworkConnectivityLevelHintLocalAccess));
        assert!(!is_online(NetworkConnectivityLevelHintNone));
    }
}
