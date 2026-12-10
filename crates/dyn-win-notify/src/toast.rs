//! Windows toast notifications through `UserNotificationListener` (needs the user's
//! "notification access" consent; denied / unspecified is reported, never retried with a
//! prompt, only re-checked quietly).
//!
//! Change detection is event-driven through `NotificationChanged` where Windows allows it.
//! Unpackaged desktop apps are usually refused that event, in which case the caller polls.

use crate::text::sanitize;
use crate::track::ToastTracker;
use crate::ToastAccess;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::Arc;
use std::time::Duration;
use windows::core::{RuntimeType, HSTRING};
use windows::ApplicationModel::AppInfo;
use windows::Foundation::{Size, TypedEventHandler};
use windows::Storage::Streams::DataReader;
use windows::UI::Notifications::Management::{UserNotificationListener, UserNotificationListenerAccessStatus};
use windows::UI::Notifications::{KnownNotificationBindings, NotificationKinds, UserNotification};
use windows_future::{AsyncOperationCompletedHandler, AsyncStatus, IAsyncOperation};

/// The consent request may show system UI; give the user time, then re-check quietly.
const ACCESS_TIMEOUT: Duration = Duration::from_secs(10);
const LIST_TIMEOUT: Duration = Duration::from_secs(2);
const ICON_TIMEOUT: Duration = Duration::from_millis(800);
const MAX_ICON_BYTES: u32 = 1_000_000;

/// A toast that is news.
pub(crate) struct FreshToast {
    /// The sender's AppUserModelID (empty when Windows gives none).
    pub aumid: String,
    pub app: String,
    pub title: String,
    pub body: String,
    pub icon: Option<Arc<Vec<u8>>>,
    /// Creation time, WinRT `DateTime` ticks (100 ns since 1601; 0 = unknown).
    pub created: i64,
}

pub(crate) struct Toasts {
    listener: UserNotificationListener,
    /// `NotificationChanged` registration; `None` = the caller has to poll.
    token: Option<i64>,
    allowed: bool,
    tracker: ToastTracker,
    binding: Option<HSTRING>,
    /// App logos by AppUserModelID (`None` = the app has none).
    icons: HashMap<String, Option<Arc<Vec<u8>>>>,
}

impl Toasts {
    /// Opens the listener, asks for access (publishing the result to `access`) and
    /// subscribes to changes, which send `wake()` messages through `wake`.
    pub fn open<M: Send + 'static>(wake: Sender<M>, msg: fn() -> M, access: &AtomicU8) -> Option<Self> {
        let Ok(listener) = UserNotificationListener::Current() else {
            access.store(ToastAccess::Unavailable as u8, Ordering::Relaxed);
            return None;
        };
        let status = listener
            .RequestAccessAsync()
            .ok()
            .and_then(|op| await_op(&op, ACCESS_TIMEOUT))
            .or_else(|| listener.GetAccessStatus().ok());
        let allowed = publish_status(status, access);
        let handler = TypedEventHandler::new(move |_, _| {
            let _ = wake.send(msg());
            Ok(())
        });
        let token = listener.NotificationChanged(&handler).ok();
        Some(Self {
            listener,
            token,
            allowed,
            tracker: ToastTracker::default(),
            binding: KnownNotificationBindings::ToastGeneric().ok(),
            icons: HashMap::new(),
        })
    }

    pub fn allowed(&self) -> bool {
        self.allowed
    }

    /// Windows delivers change events, so no polling is needed.
    pub fn has_events(&self) -> bool {
        self.token.is_some()
    }

    /// Quietly re-reads the access status (no prompt). True when it just became allowed.
    pub fn recheck_access(&mut self, access: &AtomicU8) -> bool {
        let was = self.allowed;
        self.allowed = publish_status(self.listener.GetAccessStatus().ok(), access);
        if self.allowed && !was {
            self.tracker.reset();
            return true;
        }
        false
    }

    /// Reads the Action Center; returns the newest toast that is new or changed since the
    /// last pass (the first pass only seeds). With `apps`, the AppUserModelID of every toast
    /// there is added to it (the seeding pass included).
    pub fn poll(&mut self, mut apps: Option<&mut Vec<String>>) -> Option<FreshToast> {
        let op = self.listener.GetNotificationsAsync(NotificationKinds::Toast).ok()?;
        let list = await_op(&op, LIST_TIMEOUT)?;
        let count = list.Size().unwrap_or(0);
        let mut live = HashSet::with_capacity(count as usize);
        let mut newest: Option<(i64, FreshToast)> = None;
        for i in 0..count {
            let Ok(n) = list.GetAt(i) else { continue };
            let Ok(id) = n.Id() else { continue };
            live.insert(id);
            let ticks = n.CreationTime().map(|t| t.UniversalTime).unwrap_or(0);
            if let Some(apps) = apps.as_deref_mut() {
                if let Some(aumid) = n.AppInfo().and_then(|a| a.AppUserModelId()).ok().map(|s| s.to_string()) {
                    if !aumid.is_empty() && !apps.contains(&aumid) {
                        apps.push(aumid);
                    }
                }
            }
            if self.tracker.is_unchanged(id, ticks) {
                continue;
            }
            let info = n.AppInfo().ok();
            let aumid = info.as_ref().and_then(|a| a.AppUserModelId().ok()).map(|s| s.to_string()).unwrap_or_default();
            let app = info
                .as_ref()
                .and_then(|a| a.DisplayInfo().ok())
                .and_then(|d| d.DisplayName().ok())
                .map(|s| s.to_string())
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| "Notification".to_string());
            let lines = self.text_lines(&n);
            let title = sanitize(lines.first().map_or(app.as_str(), String::as_str), 160);
            let body = if lines.len() > 1 { sanitize(&lines[1..].join(" · "), 240) } else { String::new() };
            if self.tracker.observe(id, ticks, &app, &title, &body)
                && newest.as_ref().is_none_or(|(t, _)| ticks >= *t)
            {
                let icon = info.as_ref().and_then(|a| self.icon(a));
                newest = Some((ticks, FreshToast { aumid, app, title, body, icon, created: ticks }));
            }
        }
        self.tracker.end_pass(&live);
        newest.map(|(_, t)| t)
    }

    fn text_lines(&self, n: &UserNotification) -> Vec<String> {
        let mut lines = Vec::new();
        let Some(binding_name) = &self.binding else { return lines };
        let Some(texts) = n
            .Notification()
            .and_then(|x| x.Visual())
            .and_then(|v| v.GetBinding(binding_name))
            .and_then(|b| b.GetTextElements())
            .ok()
        else {
            return lines;
        };
        for el in texts {
            if let Ok(t) = el.Text() {
                let t = t.to_string();
                if !t.trim().is_empty() {
                    lines.push(t.trim().to_string());
                }
            }
        }
        lines
    }

    /// The app's logo (cached per app).
    fn icon(&mut self, info: &AppInfo) -> Option<Arc<Vec<u8>>> {
        let key = info.AppUserModelId().map(|s| s.to_string()).unwrap_or_default();
        if let Some(cached) = self.icons.get(&key) {
            return cached.clone();
        }
        let icon = read_logo(info).map(Arc::new);
        self.icons.insert(key, icon.clone());
        icon
    }
}

impl Drop for Toasts {
    fn drop(&mut self) {
        if let Some(token) = self.token.take() {
            let _ = self.listener.RemoveNotificationChanged(token);
        }
    }
}

fn publish_status(status: Option<UserNotificationListenerAccessStatus>, access: &AtomicU8) -> bool {
    let state = match status {
        Some(UserNotificationListenerAccessStatus::Allowed) => ToastAccess::Allowed,
        Some(UserNotificationListenerAccessStatus::Denied) => ToastAccess::Denied,
        _ => ToastAccess::Unknown,
    };
    access.store(state as u8, Ordering::Relaxed);
    state == ToastAccess::Allowed
}

fn read_logo(info: &AppInfo) -> Option<Vec<u8>> {
    let reference = info.DisplayInfo().ok()?.GetLogo(Size { Width: 64.0, Height: 64.0 }).ok()?;
    let stream = await_op(&reference.OpenReadAsync().ok()?, ICON_TIMEOUT)?;
    let size = u32::try_from(stream.Size().ok()?).ok()?;
    if size == 0 || size > MAX_ICON_BYTES {
        return None;
    }
    let reader = DataReader::CreateDataReader(&stream).ok()?;
    let loaded = await_op(&reader.LoadAsync(size).ok()?, ICON_TIMEOUT)?;
    let mut buf = vec![0u8; loaded as usize];
    reader.ReadBytes(&mut buf).ok()?;
    (!buf.is_empty()).then_some(buf)
}

/// Waits for a WinRT operation, at most `timeout` (the operation is left running).
fn await_op<T: RuntimeType + 'static>(op: &IAsyncOperation<T>, timeout: Duration) -> Option<T> {
    if op.Status().ok()? == AsyncStatus::Completed {
        return op.GetResults().ok();
    }
    let (tx, rx) = mpsc::sync_channel::<()>(1);
    let handler = AsyncOperationCompletedHandler::<T>::new(move |_, _| {
        let _ = tx.try_send(());
        Ok(())
    });
    op.SetCompleted(&handler).ok()?;
    if rx.recv_timeout(timeout).is_ok() || op.Status().ok() == Some(AsyncStatus::Completed) {
        op.GetResults().ok()
    } else {
        None
    }
}
