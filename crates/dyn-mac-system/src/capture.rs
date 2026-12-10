//! Who is capturing audio: Core Audio's process objects (macOS 14+,
//! `kAudioHardwarePropertyProcessObjectList`, the same family as the
//! mixer's process taps) say per process whether it is running input
//! (`kAudioProcessPropertyIsRunningInput`). That names the app behind the
//! microphone dot, and keeps this app's own capture out of it: the mixer's
//! process taps run a private aggregate device whose input is the tap (and,
//! for a headset output, the headset's microphone streams), which makes the
//! device look "running somewhere" although nobody records the user.
//!
//! Where process objects are missing (macOS 13), the dot falls back to the
//! devices, our own aggregates left out, and names nobody.

use crate::audio::{get, get_string, input_device_ids};
use crate::ffi::*;
use crate::mixer::tap::{is_ours, object_list};
use objc2_app_kit::NSRunningApplication;

pub(crate) const PROCESS_LIST: u32 = fourcc(b"prs#");
const PROCESS_PID: u32 = fourcc(b"ppid");
const PROCESS_BUNDLE_ID: u32 = fourcc(b"pbid");
pub(crate) const PROCESS_RUNNING_INPUT: u32 = fourcc(b"piri");
const DEVICE_UID: u32 = fourcc(b"uid ");

/// The process objects (empty where the API is missing).
pub(crate) fn process_objects() -> Vec<u32> {
    object_list(kAudioObjectSystemObject, PROCESS_LIST)
}

/// Whether the process-object API answers on this system.
fn supported() -> bool {
    audio_has(kAudioObjectSystemObject, PropertyAddress::new(PROCESS_LIST, SCOPE_GLOBAL))
}

fn audio_has(id: u32, a: PropertyAddress) -> bool {
    crate::audio::has(id, a)
}

/// Input devices running for someone, our own aggregate devices left out.
fn devices_running() -> bool {
    let running = PropertyAddress::new(kAudioDevicePropertyDeviceIsRunningSomewhere, SCOPE_GLOBAL);
    input_device_ids().into_iter().any(|d| {
        let ours = get_string(d, PropertyAddress::new(DEVICE_UID, SCOPE_GLOBAL)).is_some_and(|u| is_ours(&u));
        !ours && get::<u32>(d, running).unwrap_or(0) != 0
    })
}

/// The app behind `pid`: itself when it is an app bundle, else the app
/// responsible for it (a helper's host). `(name, bundle path)`.
pub fn app_for_pid(pid: u32) -> Option<(String, String)> {
    let app = |p: u32| {
        let a = NSRunningApplication::runningApplicationWithProcessIdentifier(p as i32)?;
        let path = a.bundleURL()?.path()?.to_string();
        path.ends_with(".app").then(|| (a.localizedName().map(|n| n.to_string()).unwrap_or_default(), path))
    };
    app(pid).or_else(|| crate::mixer::responsible_pid(pid).filter(|&r| r != pid).and_then(app))
}

/// A process's display name: its app's (a helper's responsible app), else
/// the bundle id's last word.
fn app_name(pid: u32, bundle: Option<&str>) -> String {
    if let Some((n, _)) = app_for_pid(pid).filter(|(n, _)| !n.is_empty()) {
        return n;
    }
    if let Some(b) = bundle.filter(|b| !b.is_empty()) {
        return dyn_core::mixer::fallback_name(b);
    }
    format!("pid {pid}")
}

/// (microphone in use by someone else, the apps capturing).
pub(crate) fn mic_state() -> (bool, Vec<String>) {
    if !supported() {
        return (devices_running(), Vec::new());
    }
    let own = std::process::id();
    let mut names = Vec::new();
    for obj in process_objects() {
        if get::<u32>(obj, PropertyAddress::new(PROCESS_RUNNING_INPUT, SCOPE_GLOBAL)).unwrap_or(0) == 0 {
            continue;
        }
        let pid = get::<i32>(obj, PropertyAddress::new(PROCESS_PID, SCOPE_GLOBAL)).unwrap_or(0).max(0) as u32;
        if pid == own || pid == 0 {
            continue;
        }
        let bundle = get_string(obj, PropertyAddress::new(PROCESS_BUNDLE_ID, SCOPE_GLOBAL));
        names.push(app_name(pid, bundle.as_deref()));
    }
    let names = dyn_core::privacy::tidy(names);
    // Process objects list only processes doing Core Audio I/O through the
    // HAL; a device running with none of them named still counts (unnamed).
    let in_use = !names.is_empty() || (devices_running() && !own_capture_only());
    (in_use, names)
}

/// Is this process the only one running input (the mixer's taps)?
fn own_capture_only() -> bool {
    let own = std::process::id();
    let mut ours = false;
    for obj in process_objects() {
        if get::<u32>(obj, PropertyAddress::new(PROCESS_RUNNING_INPUT, SCOPE_GLOBAL)).unwrap_or(0) == 0 {
            continue;
        }
        let pid = get::<i32>(obj, PropertyAddress::new(PROCESS_PID, SCOPE_GLOBAL)).unwrap_or(0).max(0) as u32;
        if pid != own {
            return false;
        }
        ours = true;
    }
    ours
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reading_capture_state_does_not_crash() {
        // Read-only: whatever the machine is doing, this process (a test
        // binary, never capturing) is not in the names.
        let (_, names) = mic_state();
        assert!(names.len() <= dyn_core::privacy::MAX_NAMES);
    }
}
