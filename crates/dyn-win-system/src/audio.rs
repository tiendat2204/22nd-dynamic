//! Core Audio: output devices, default output volume / mute, change notifications.
//!
//! Everything here is event-driven: `IAudioEndpointVolumeCallback` on the default render
//! endpoint reports volume / mute changes made by anyone, `IMMNotificationClient` reports
//! device add / remove / state / default changes. The callbacks only post a message to the
//! worker thread (they must never call back into MMDevice).

use crate::classify::{
    bluetooth_device_name, classify_device, endpoint_id_hash, is_bluetooth_offload_pin,
    refine_with_known_bluetooth,
};
use crate::worker::{Msg, Waker};
use dyn_core::{AudioDevice, AudioDeviceKind, AudioState};
use std::collections::BTreeSet;
use std::ffi::c_void;
use std::sync::Arc;
use windows::core::{implement, IUnknown, Interface, GUID};
use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
use windows::Win32::Foundation::PROPERTYKEY;
use windows::Win32::Media::Audio::Endpoints::{
    IAudioEndpointVolume, IAudioEndpointVolumeCallback, IAudioEndpointVolumeCallback_Impl,
};
use windows::Win32::Media::Audio::{
    eCapture, eCommunications, eConsole, eMultimedia, eRender, EDataFlow, ERole, IMMDevice, IMMDeviceEnumerator,
    IMMNotificationClient, IMMNotificationClient_Impl, MMDeviceEnumerator,
    AUDIO_VOLUME_NOTIFICATION_DATA, DEVICE_STATE, DEVICE_STATEMASK_ALL, DEVICE_STATE_ACTIVE,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_ALL,
    COINIT_MULTITHREADED, STGM_READ,
};

/// `DEVPKEY_Device_EnumeratorName`: `"BTHENUM"` / `"BTHHFENUM"` / `"BTHLE..."` for Bluetooth
/// audio endpoints, `"USB"`, `"HDAUDIO"`, ... for wired ones.
// Adapted from DynamicRust (AndrewNg/AndrewQng, GPL-3.0), src/audio.rs, modified 2026-12-08
const PKEY_DEVICE_ENUMERATOR_NAME: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0xA45C_254E_DF1C_4EFD_8020_67D1_46A8_50E0),
    pid: 24,
};

/// `PKEY_AudioEndpoint_FormFactor` (`EndpointFormFactor`, VT_UI4).
const PKEY_AUDIO_ENDPOINT_FORM_FACTOR: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0x1DA5_D803_D492_4EDD_8C23_E0C0_FFEE_7F0E),
    pid: 0,
};

/// Event context passed on our own `SetMasterVolumeLevelScalar` / `SetMute` calls, so the
/// volume callback can tell the app's own changes (which it already shows) from others.
// Adapted from DynamicRust (AndrewNg/AndrewQng, GPL-3.0), src/audio.rs, modified 2026-12-08
pub(crate) const APP_EVENT_CONTEXT: GUID = GUID::from_u128(0x7c1e_55d0_3b8a_4f26_9a14_22d0_79e4_b6a1);

/// Initializes COM (MTA) on the current thread for the guard's lifetime. If the thread already
/// runs COM in another mode this is a no-op: the MMDevice objects work in either.
pub(crate) struct ComGuard(bool);

impl ComGuard {
    pub fn new() -> Self {
        // SAFETY: balanced with CoUninitialize in Drop, only when initialization succeeded.
        Self(unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok())
    }
}

impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.0 {
            // SAFETY: matches the successful CoInitializeEx in `new`.
            unsafe { CoUninitialize() };
        }
    }
}

pub(crate) fn create_enumerator() -> Option<IMMDeviceEnumerator> {
    // SAFETY: plain COM activation.
    unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }.ok()
}

fn endpoint_id(dev: &IMMDevice) -> String {
    // SAFETY: GetId returns a CoTaskMem string we free after copying it.
    unsafe {
        let Ok(p) = dev.GetId() else {
            return String::new();
        };
        let s = p.to_string().unwrap_or_default();
        CoTaskMemFree(Some(p.0.cast::<c_void>()));
        s
    }
}

/// Friendly name, device enumerator name and form factor of an endpoint.
fn read_props(dev: &IMMDevice) -> Option<(String, String, Option<u32>)> {
    // SAFETY: property store reads on a live endpoint.
    unsafe {
        let store = dev.OpenPropertyStore(STGM_READ).ok()?;
        let text = |key: &PROPERTYKEY| -> String {
            store
                .GetValue(key)
                .ok()
                .filter(|p| !p.is_empty())
                .map(|p| p.to_string())
                .unwrap_or_default()
        };
        let name = text(&PKEY_Device_FriendlyName);
        let enumerator = text(&PKEY_DEVICE_ENUMERATOR_NAME);
        let form = store
            .GetValue(&PKEY_AUDIO_ENDPOINT_FORM_FACTOR)
            .ok()
            .and_then(|p| u32::try_from(&p).ok());
        Some((name, enumerator, form))
    }
}

/// One audio endpoint as the worker sees it.
#[derive(Debug, Clone)]
pub(crate) struct Endpoint {
    pub id: String,
    pub name: String,
    pub kind: AudioDeviceKind,
}

/// Every named endpoint of one data flow in any state (active, disabled, unplugged, not
/// present), with its raw classification and whether it is active. Paired Bluetooth devices
/// that are not connected show up here too, which is what lets us recognize their other
/// endpoints (see [`refine_with_known_bluetooth`]).
fn all_endpoints(enumerator: &IMMDeviceEnumerator, flow: EDataFlow) -> Vec<(Endpoint, bool)> {
    // SAFETY: enumeration on a live enumerator; every returned interface is owned.
    unsafe {
        let Ok(col) = enumerator.EnumAudioEndpoints(flow, DEVICE_STATE(DEVICE_STATEMASK_ALL)) else {
            return Vec::new();
        };
        let n = col.GetCount().unwrap_or(0);
        let mut out = Vec::with_capacity(n as usize);
        for i in 0..n {
            let Ok(dev) = col.Item(i) else { continue };
            let id = endpoint_id(&dev);
            if id.is_empty() {
                continue;
            }
            let Some((name, en, ff)) = read_props(&dev) else {
                continue;
            };
            if name.is_empty() {
                continue;
            }
            let active = dev.GetState().is_ok_and(|s| s == DEVICE_STATE_ACTIVE);
            let kind = classify_device(&name, &en, ff);
            out.push((Endpoint { id, name, kind }, active));
        }
        out
    }
}

/// Snapshot of the endpoint topology: the active endpoints of both flows.
pub(crate) struct Scan {
    pub render: Vec<Endpoint>,
    pub capture: Vec<Endpoint>,
    pub default_render_id: Option<String>,
}

pub(crate) fn scan(enumerator: &IMMDeviceEnumerator) -> Scan {
    let render = all_endpoints(enumerator, eRender);
    let capture = all_endpoints(enumerator, eCapture);
    // Names of every paired Bluetooth device, connected or not.
    let known: BTreeSet<String> = render
        .iter()
        .chain(capture.iter())
        .filter(|(e, _)| e.kind == AudioDeviceKind::Bluetooth)
        .map(|(e, _)| bluetooth_device_name(&e.name))
        .filter(|n| !n.is_empty())
        .collect();
    let active = |v: Vec<(Endpoint, bool)>| -> Vec<Endpoint> {
        v.into_iter()
            .filter(|(_, active)| *active)
            .map(|(mut e, _)| {
                e.kind = refine_with_known_bluetooth(e.kind, &e.name, &known);
                e
            })
            .collect()
    };
    Scan {
        render: active(render),
        capture: active(capture),
        default_render_id: default_render_id(enumerator),
    }
}

pub(crate) fn default_render_id(enumerator: &IMMDeviceEnumerator) -> Option<String> {
    // SAFETY: plain COM call.
    let dev = unsafe { enumerator.GetDefaultAudioEndpoint(eRender, eMultimedia) }.ok()?;
    let id = endpoint_id(&dev);
    (!id.is_empty()).then_some(id)
}

impl Scan {
    /// Names of the Bluetooth audio devices with at least one active endpoint (either flow).
    pub fn bluetooth_names(&self) -> BTreeSet<String> {
        self.render
            .iter()
            .chain(self.capture.iter())
            .filter(|e| e.kind == AudioDeviceKind::Bluetooth && !is_bluetooth_offload_pin(&e.name))
            .map(|e| bluetooth_device_name(&e.name))
            .filter(|n| !n.is_empty())
            .collect()
    }
}

/// `(volume 0..=1, muted)` of the default render endpoint.
fn default_volume(enumerator: &IMMDeviceEnumerator) -> Option<(f32, bool)> {
    with_default_endpoint(enumerator, |ep| {
        // SAFETY: plain COM calls on a live endpoint-volume interface.
        unsafe {
            let v = ep.GetMasterVolumeLevelScalar().map_err(|e| e.to_string())?;
            let m = ep.GetMute().map_err(|e| e.to_string())?.as_bool();
            Ok((v.clamp(0.0, 1.0), m))
        }
    })
    .ok()
}

/// Builds the app-facing state from a scan plus a fresh volume read.
pub(crate) fn audio_state_from(enumerator: &IMMDeviceEnumerator, scan: &Scan) -> AudioState {
    let default_output = scan.default_render_id.as_deref().map(endpoint_id_hash);
    let (volume, muted) = match default_output {
        Some(_) => default_volume(enumerator).unwrap_or((1.0, false)),
        None => (0.0, false),
    };
    let outputs = scan
        .render
        .iter()
        .map(|e| AudioDevice {
            id: endpoint_id_hash(&e.id),
            name: e.name.clone(),
            kind: e.kind,
            ..Default::default()
        })
        .collect();
    AudioState { default_output, outputs, volume, muted }
}

/// Full snapshot of the output side (device list, default, volume, mute).
pub fn read_audio_state() -> AudioState {
    let _com = ComGuard::new();
    let Some(en) = create_enumerator() else {
        return AudioState { default_output: None, outputs: Vec::new(), volume: 0.0, muted: false };
    };
    let sc = scan(&en);
    audio_state_from(&en, &sc)
}

/// `(volume 0..=1, muted)` of the default output without enumerating devices: much cheaper
/// than [`read_audio_state`], for callers that only need the level (e.g. volume nudging).
pub fn read_volume() -> Option<(f32, bool)> {
    let _com = ComGuard::new();
    // Bound to a local (declared after the guard) so the enumerator is released before COM is
    // uninitialized; a temporary in the tail expression would outlive the guard.
    let en = create_enumerator()?;
    default_volume(&en)
}

fn with_default_endpoint<R>(
    enumerator: &IMMDeviceEnumerator,
    f: impl FnOnce(&IAudioEndpointVolume) -> Result<R, String>,
) -> Result<R, String> {
    // SAFETY: plain COM calls.
    unsafe {
        let dev = enumerator
            .GetDefaultAudioEndpoint(eRender, eMultimedia)
            .map_err(|e| format!("no default output device: {e}"))?;
        let ep: IAudioEndpointVolume = dev
            .Activate(CLSCTX_ALL, None)
            .map_err(|e| format!("IAudioEndpointVolume unavailable: {e}"))?;
        f(&ep)
    }
}

fn with_default_output<R>(
    f: impl FnOnce(&IAudioEndpointVolume) -> Result<R, String>,
) -> Result<R, String> {
    let _com = ComGuard::new();
    let en = create_enumerator().ok_or_else(|| "MMDeviceEnumerator unavailable".to_string())?;
    with_default_endpoint(&en, f)
}

/// Sets the default output's volume (0..=1). Unmutes only when raising the volume, like macOS.
///
/// The change is tagged with this app's event context: the monitor reports it as
/// [`Event::Audio`](dyn_core::Event::Audio) (state sync) but **not** as
/// [`Event::Hud`](dyn_core::Event::Hud). The caller shows its own HUD for volume changes it
/// makes itself (as the macOS controller does for scroll-volume); changes by anyone else do
/// produce a `Hud` event.
pub fn set_volume(v: f32) -> Result<(), String> {
    let v = v.clamp(0.0, 1.0);
    with_default_output(|ep| {
        // SAFETY: plain COM calls on a live endpoint-volume interface.
        unsafe {
            let before = ep.GetMasterVolumeLevelScalar().ok();
            ep.SetMasterVolumeLevelScalar(v, &APP_EVENT_CONTEXT)
                .map_err(|e| e.to_string())?;
            // Only *raising* the volume unmutes; lowering a muted device stays silent.
            let raising = before.is_none_or(|b| v > b + 1e-4);
            if v > 0.0 && raising && ep.GetMute().map(|m| m.as_bool()).unwrap_or(false) {
                let _ = ep.SetMute(false, &APP_EVENT_CONTEXT);
            }
            Ok(())
        }
    })
}

/// Mutes / unmutes the default output. Like [`set_volume`], the monitor reports it as
/// `Event::Audio` only, never as `Event::Hud` (the caller shows its own HUD).
pub fn set_muted(m: bool) -> Result<(), String> {
    with_default_output(|ep| {
        // SAFETY: plain COM call on a live endpoint-volume interface.
        unsafe { ep.SetMute(m, &APP_EVENT_CONTEXT) }.map_err(|e| e.to_string())
    })
}

// ------------------------------------------------------------------ default output

/// The undocumented `PolicyConfig` COM class every output switcher uses (the
/// Settings app's own route): CLSID and the `IPolicyConfig` IID.
const CLSID_POLICY_CONFIG_CLIENT: GUID = GUID::from_u128(0x870A_F99C_171D_4F9E_AF0D_E63D_F40C_2BC9);
const IID_POLICY_CONFIG: GUID = GUID::from_u128(0xF867_9F50_850A_41CF_9C72_430F_2902_90C8);

/// `IPolicyConfig`'s vtable up to `SetDefaultEndpoint` (the only call used).
#[repr(C)]
struct PolicyConfigVtbl {
    query_interface: *const c_void,
    add_ref: *const c_void,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
    get_mix_format: *const c_void,
    get_device_format: *const c_void,
    reset_device_format: *const c_void,
    set_device_format: *const c_void,
    get_processing_period: *const c_void,
    set_processing_period: *const c_void,
    get_share_mode: *const c_void,
    set_share_mode: *const c_void,
    get_property_value: *const c_void,
    set_property_value: *const c_void,
    set_default_endpoint: unsafe extern "system" fn(*mut c_void, *const u16, i32) -> i32,
    set_endpoint_visibility: *const c_void,
}

#[repr(C)]
struct RawPolicyConfig {
    vtbl: *const PolicyConfigVtbl,
}

/// An owned `IPolicyConfig` pointer, released on drop.
struct OwnedPolicyConfig(*mut RawPolicyConfig);

impl Drop for OwnedPolicyConfig {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: a live interface pointer from QueryInterface, released once.
            unsafe { ((*(*self.0).vtbl).release)(self.0.cast()) };
        }
    }
}

/// The active output endpoints, as `(AudioDevice id, endpoint id)`: what
/// [`set_default_output`] picks from.
fn output_endpoint_ids(enumerator: &IMMDeviceEnumerator) -> Vec<(u32, String)> {
    scan(enumerator).render.into_iter().map(|e| (endpoint_id_hash(&e.id), e.id)).collect()
}

/// The output devices (as listed in [`AudioState::outputs`]).
pub fn list_output_devices() -> Vec<AudioDevice> {
    read_audio_state().outputs
}

/// Makes output `id` (an [`AudioDevice::id`] from [`AudioState::outputs`]) the
/// default for every role (console, multimedia, communications), like
/// choosing it in the Windows sound flyout. The monitor then reports the new
/// default as `Event::Audio`.
pub fn set_default_output(id: u32) -> Result<(), String> {
    let _com = ComGuard::new();
    let en = create_enumerator().ok_or_else(|| "MMDeviceEnumerator unavailable".to_string())?;
    let endpoint = output_endpoint_ids(&en)
        .into_iter()
        .find(|(h, _)| *h == id)
        .map(|(_, e)| e)
        .ok_or_else(|| format!("no active output device {id}"))?;
    let wide: Vec<u16> = endpoint.encode_utf16().chain(std::iter::once(0)).collect();
    // SAFETY: plain COM activation; the raw vtable call gets a NUL-terminated
    // endpoint id that outlives it, and the interface is released by its guard.
    unsafe {
        let unk: IUnknown = CoCreateInstance(&CLSID_POLICY_CONFIG_CLIENT, None, CLSCTX_ALL)
            .map_err(|e| format!("PolicyConfig unavailable: {e}"))?;
        let mut raw: *mut c_void = std::ptr::null_mut();
        let hr = unk.query(&IID_POLICY_CONFIG, &mut raw);
        if hr.is_err() || raw.is_null() {
            return Err(format!("IPolicyConfig unavailable: {hr:?}"));
        }
        let policy = OwnedPolicyConfig(raw.cast());
        let set = (*(*policy.0).vtbl).set_default_endpoint;
        let results = [eConsole, eMultimedia, eCommunications].map(|role| set(policy.0.cast(), wide.as_ptr(), role.0));
        if results.iter().any(|&hr| hr >= 0) {
            Ok(())
        } else {
            Err(format!("SetDefaultEndpoint failed: {:#x}", results[0]))
        }
    }
}

// ------------------------------------------------------------------ callbacks

/// Volume / mute changes on the attached endpoint, from any process.
#[implement(IAudioEndpointVolumeCallback)]
struct VolumeCallback {
    waker: Arc<Waker>,
    /// Which attachment this callback belongs to; stale ones are dropped by the worker.
    epoch: u64,
    /// On the default microphone: only its mute is reported (`Msg::MicMute`).
    capture: bool,
}

impl IAudioEndpointVolumeCallback_Impl for VolumeCallback_Impl {
    fn OnNotify(&self, pnotify: *mut AUDIO_VOLUME_NOTIFICATION_DATA) -> windows::core::Result<()> {
        if pnotify.is_null() {
            return Ok(());
        }
        // SAFETY: Core Audio passes a valid notification struct for the call's duration.
        let d = unsafe { &*pnotify };
        if self.capture {
            self.waker.send(Msg::MicMute { epoch: self.epoch, muted: d.bMuted.as_bool() });
            return Ok(());
        }
        self.waker.send(Msg::Volume {
            epoch: self.epoch,
            level: d.fMasterVolume,
            muted: d.bMuted.as_bool(),
            own: d.guidEventContext == APP_EVENT_CONTEXT,
        });
        Ok(())
    }
}

/// The default render endpoint with our volume callback registered on it.
pub(crate) struct Attached {
    ep: IAudioEndpointVolume,
    cb: IAudioEndpointVolumeCallback,
    pub id: String,
}

impl Attached {
    pub fn new(enumerator: &IMMDeviceEnumerator, waker: &Arc<Waker>, epoch: u64) -> Option<Self> {
        // SAFETY: plain COM calls; the callback object is kept alive until unregistered.
        unsafe {
            let dev = enumerator.GetDefaultAudioEndpoint(eRender, eMultimedia).ok()?;
            let id = endpoint_id(&dev);
            let ep: IAudioEndpointVolume = dev.Activate(CLSCTX_ALL, None).ok()?;
            let cb: IAudioEndpointVolumeCallback =
                VolumeCallback { waker: waker.clone(), epoch, capture: false }.into();
            ep.RegisterControlChangeNotify(&cb).ok()?;
            Some(Self { ep, cb, id })
        }
    }

    /// The default microphone (console role) with a mute-only callback, and whether it is
    /// muted now (the baseline).
    pub fn capture(enumerator: &IMMDeviceEnumerator, waker: &Arc<Waker>, epoch: u64) -> Option<(Self, bool)> {
        // SAFETY: as in `new`.
        unsafe {
            let dev = enumerator.GetDefaultAudioEndpoint(eCapture, eConsole).ok()?;
            let id = endpoint_id(&dev);
            let ep: IAudioEndpointVolume = dev.Activate(CLSCTX_ALL, None).ok()?;
            let muted = ep.GetMute().map(|m| m.as_bool()).unwrap_or(false);
            let cb: IAudioEndpointVolumeCallback =
                VolumeCallback { waker: waker.clone(), epoch, capture: true }.into();
            ep.RegisterControlChangeNotify(&cb).ok()?;
            Some((Self { ep, cb, id }, muted))
        }
    }
}

/// Id of the default microphone (console role), if any.
pub(crate) fn default_capture_id(enumerator: &IMMDeviceEnumerator) -> Option<String> {
    // SAFETY: plain COM call.
    let dev = unsafe { enumerator.GetDefaultAudioEndpoint(eCapture, eConsole) }.ok()?;
    let id = endpoint_id(&dev);
    (!id.is_empty()).then_some(id)
}

impl Drop for Attached {
    fn drop(&mut self) {
        // SAFETY: unregisters the callback registered in `new`.
        let _ = unsafe { self.ep.UnregisterControlChangeNotify(&self.cb) };
    }
}

/// Device add / remove / state / default changes. Only wakes the worker.
#[implement(IMMNotificationClient)]
pub(crate) struct DeviceClient {
    pub waker: Arc<Waker>,
}

impl IMMNotificationClient_Impl for DeviceClient_Impl {
    fn OnDeviceStateChanged(
        &self,
        _id: &windows::core::PCWSTR,
        _state: DEVICE_STATE,
    ) -> windows::core::Result<()> {
        self.waker.send(Msg::Devices);
        Ok(())
    }

    fn OnDeviceAdded(&self, _id: &windows::core::PCWSTR) -> windows::core::Result<()> {
        self.waker.send(Msg::Devices);
        Ok(())
    }

    fn OnDeviceRemoved(&self, _id: &windows::core::PCWSTR) -> windows::core::Result<()> {
        self.waker.send(Msg::Devices);
        Ok(())
    }

    fn OnDefaultDeviceChanged(
        &self,
        flow: EDataFlow,
        role: ERole,
        _id: &windows::core::PCWSTR,
    ) -> windows::core::Result<()> {
        if (flow == eRender && (role == eMultimedia || role == eConsole)) || (flow == eCapture && role == eConsole) {
            self.waker.send(Msg::Devices);
        }
        Ok(())
    }

    fn OnPropertyValueChanged(
        &self,
        _id: &windows::core::PCWSTR,
        _key: &PROPERTYKEY,
    ) -> windows::core::Result<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ep(name: &str, kind: AudioDeviceKind) -> Endpoint {
        Endpoint { id: format!("id-{name}"), name: name.into(), kind }
    }

    fn scan_of(render: Vec<Endpoint>, capture: Vec<Endpoint>) -> Scan {
        Scan { render, capture, default_render_id: None }
    }

    #[test]
    fn bluetooth_names_merge_profiles_of_one_headset() {
        let s = scan_of(
            vec![
                ep("Headphones (WH-1000XM4 Stereo)", AudioDeviceKind::Bluetooth),
                ep("Headset (WH-1000XM4 Hands-Free)", AudioDeviceKind::Bluetooth),
                ep("Speakers (Realtek(R) Audio)", AudioDeviceKind::BuiltInSpeaker),
            ],
            vec![ep("Headset (WH-1000XM4 Hands-Free)", AudioDeviceKind::Bluetooth)],
        );
        assert_eq!(s.bluetooth_names(), BTreeSet::from(["WH-1000XM4".to_string()]));
    }

    #[test]
    fn bluetooth_names_cover_both_flows_and_skip_offload_pins() {
        let s = scan_of(
            vec![
                ep("Speakers (2- SRS-XB41)", AudioDeviceKind::Bluetooth),
                ep(
                    "Internal AUX Jack (Intel\u{ae} Smart Sound Technology for Bluetooth\u{ae} Audio)",
                    AudioDeviceKind::Bluetooth,
                ),
            ],
            vec![ep("Headset (J201 Hands-Free)", AudioDeviceKind::Bluetooth)],
        );
        assert_eq!(
            s.bluetooth_names(),
            BTreeSet::from(["SRS-XB41".to_string(), "J201".to_string()])
        );
    }

    /// Read-only: every listed output resolves to an endpoint the switch can
    /// address, and an unknown id is refused without touching anything.
    #[test]
    fn listed_outputs_resolve_to_endpoints() {
        let _com = ComGuard::new();
        let Some(en) = create_enumerator() else { return };
        let ids = output_endpoint_ids(&en);
        for d in list_output_devices() {
            assert!(ids.iter().any(|(h, _)| *h == d.id), "{} has no endpoint", d.name);
        }
        let unknown = (0..u32::MAX).find(|i| !ids.iter().any(|(h, _)| h == i)).unwrap();
        assert!(set_default_output(unknown).is_err());
    }

    #[test]
    fn no_bluetooth_means_empty_set() {
        let s = scan_of(
            vec![ep("Speakers (Realtek(R) Audio)", AudioDeviceKind::BuiltInSpeaker)],
            vec![],
        );
        assert!(s.bluetooth_names().is_empty());
    }
}
