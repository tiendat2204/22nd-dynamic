//! Audio spectrum for the visualizer: WASAPI loopback capture of the default output, a 64-point
//! FFT and five perceptual bands with automatic gain, sent as `Event::Spectrum` at most ~30
//! times a second, and only while active. Inactive, the thread is parked in a blocking
//! `recv` with the capture client stopped and released: no CPU, no audio session.
//!
//! A switch of the default output is pushed (`IMMNotificationClient::OnDefaultDeviceChanged`,
//! registered only while capturing) and reopens the capture on the new output; nothing is
//! polled for it. Only if the callback can't be registered is the default output re-read
//! every [`DEVICE_CHECK`].

use crate::audio::{create_enumerator, default_render_id, ComGuard};
use dyn_core::{Event, EventSink};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, OnceLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use windows::core::{implement, GUID, PCWSTR};
use windows::Win32::Foundation::PROPERTYKEY;
use windows::Win32::Media::Audio::{
    eMultimedia, eRender, EDataFlow, ERole, IAudioCaptureClient, IAudioClient, IMMDeviceEnumerator,
    IMMNotificationClient, IMMNotificationClient_Impl, AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED,
    AUDCLNT_STREAMFLAGS_LOOPBACK, DEVICE_STATE, WAVEFORMATEX,
};
use windows::Win32::System::Com::{CoTaskMemFree, CLSCTX_ALL};

/// One frame every 34 ms: at most ~29.4 events a second.
pub(crate) const FRAME: Duration = Duration::from_millis(34);
/// How often to check whether the default output changed (then capture is reopened on it),
/// only when the change can't be pushed (see the module docs).
const DEVICE_CHECK: Duration = Duration::from_secs(2);
/// Retry delay while no output can be captured (only while active).
const OPEN_RETRY: Duration = Duration::from_millis(1200);
/// Below this every band counts as silent.
const REST: f32 = 0.002;

const N: usize = 64;

// ------------------------------------------------------------------ pure analysis

struct FftTables {
    hann: [f32; N],
    // Packed twiddles for stages len = 2, 4, .., 64: 1 + 2 + 4 + 8 + 16 + 32 = 63 entries.
    sin_t: [f32; N - 1],
    cos_t: [f32; N - 1],
}

fn fft_tables() -> &'static FftTables {
    static TABLES: OnceLock<FftTables> = OnceLock::new();
    TABLES.get_or_init(|| {
        let mut hann = [0.0f32; N];
        for (i, slot) in hann.iter_mut().enumerate() {
            *slot = 0.5 * (1.0 - ((2.0 * std::f32::consts::PI * i as f32) / (N - 1) as f32).cos());
        }
        let mut sin_t = [0.0f32; N - 1];
        let mut cos_t = [0.0f32; N - 1];
        let mut off = 0usize;
        let mut len = 2usize;
        while len <= N {
            let half = len / 2;
            let angle = -2.0 * std::f32::consts::PI / len as f32;
            for k in 0..half {
                let (s, c) = (angle * k as f32).sin_cos();
                sin_t[off + k] = s;
                cos_t[off + k] = c;
            }
            off += half;
            len <<= 1;
        }
        FftTables { hann, sin_t, cos_t }
    })
}

/// 64-point radix-2 FFT (Hann window) folded into five perceptual bands (bass .. treble),
/// each `0.0..=1.0`. With the ~12 kHz decimated input, bins are ~190 Hz wide.
pub(crate) fn compute_5band_spectrum(samples: &[f32; N]) -> [f32; 5] {
    let tbl = fft_tables();
    let mut re = [0.0f32; N];
    let mut im = [0.0f32; N];
    for (i, &s) in samples.iter().enumerate() {
        let rev = (i as u8).reverse_bits() >> 2;
        re[rev as usize] = s * tbl.hann[i];
    }
    let mut off = 0usize;
    let mut len = 2usize;
    while len <= N {
        let half = len / 2;
        for start in (0..N).step_by(len) {
            for k in 0..half {
                let (sin_t, cos_t) = (tbl.sin_t[off + k], tbl.cos_t[off + k]);
                let (u_re, u_im) = (re[start + k], im[start + k]);
                let (x_re, x_im) = (re[start + k + half], im[start + k + half]);
                let v_re = x_re * cos_t - x_im * sin_t;
                let v_im = x_re * sin_t + x_im * cos_t;
                re[start + k] = u_re + v_re;
                im[start + k] = u_im + v_im;
                re[start + k + half] = u_re - v_re;
                im[start + k + half] = u_im - v_im;
            }
        }
        off += half;
        len <<= 1;
    }
    let mag = |bin: usize| (re[bin] * re[bin] + im[bin] * im[bin]).sqrt() / 10.0;
    // Pink-noise tilt compensation so mids and treble move as much as bass.
    let raw = [
        (mag(1) + mag(2)) * 0.55,
        (mag(3) + mag(4) + mag(5)) / 3.0 * 1.9,
        (mag(6) + mag(7) + mag(8) + mag(9) + mag(10)) / 5.0 * 3.4,
        (mag(11) + mag(12) + mag(14) + mag(16) + mag(18)) / 5.0 * 5.2,
        (mag(20) + mag(22) + mag(25) + mag(28) + mag(30)) / 5.0 * 7.2,
    ];
    raw.map(|v| ((v * 3.6).ln_1p() / 1.15).clamp(0.0, 1.0))
}

/// Sample layout of the shared-mode mix format.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SampleFmt {
    F32,
    I32,
    I24,
    I16,
}

impl SampleFmt {
    /// From `wFormatTag` / `wBitsPerSample`; `ext_float` = the `WAVEFORMATEXTENSIBLE`
    /// sub-format is IEEE float (only meaningful for tag `0xFFFE`).
    pub fn from_wave(tag: u16, bits: u16, ext_float: bool) -> Option<Self> {
        const PCM: u16 = 1;
        const IEEE_FLOAT: u16 = 3;
        const EXTENSIBLE: u16 = 0xFFFE;
        let float = tag == IEEE_FLOAT || (tag == EXTENSIBLE && ext_float);
        let pcm = tag == PCM || (tag == EXTENSIBLE && !ext_float);
        match bits {
            32 if float => Some(Self::F32),
            32 if pcm => Some(Self::I32),
            24 if pcm => Some(Self::I24),
            16 if pcm => Some(Self::I16),
            _ => None,
        }
    }

    fn bytes(self) -> usize {
        match self {
            Self::F32 | Self::I32 => 4,
            Self::I24 => 3,
            Self::I16 => 2,
        }
    }

    /// One little-endian sample at the start of `b` (at least [`Self::bytes`] long).
    fn read(self, b: &[u8]) -> f32 {
        match self {
            Self::F32 => {
                let v = f32::from_le_bytes([b[0], b[1], b[2], b[3]]);
                if v.is_finite() {
                    v
                } else {
                    0.0
                }
            }
            Self::I32 => i32::from_le_bytes([b[0], b[1], b[2], b[3]]) as f32 / 2_147_483_648.0,
            Self::I24 => (i32::from_le_bytes([0, b[0], b[1], b[2]]) >> 8) as f32 / 8_388_608.0,
            Self::I16 => i16::from_le_bytes([b[0], b[1]]) as f32 / 32_768.0,
        }
    }
}

/// Decimated mono ring + gain / leveling / smoothing state.
pub(crate) struct Analyzer {
    ring: [f32; N],
    idx: usize,
    smooth: [f32; 5],
    band_peak: [f32; 5],
    agc_peak: f32,
}

impl Analyzer {
    pub fn new() -> Self {
        Self { ring: [0.0; N], idx: 0, smooth: [0.0; 5], band_peak: [0.22; 5], agc_peak: 0.12 }
    }

    /// Appends interleaved frames: the first two channels mixed to mono, then a 4-sample boxcar
    /// (~48 kHz → ~12 kHz) so bass and vocals land in the 64-point FFT without aliasing jitter.
    pub fn push(&mut self, data: &[u8], frames: usize, block_align: usize, channels: usize, fmt: SampleFmt) {
        const STEP: usize = 4;
        let ch = channels.clamp(1, 2);
        let bytes = fmt.bytes();
        if block_align < ch * bytes {
            return;
        }
        let frames = frames.min(data.len() / block_align);
        let mono = |k: usize| {
            let f = &data[k * block_align..];
            (0..ch).map(|c| fmt.read(&f[c * bytes..])).sum::<f32>() / ch as f32
        };
        let mut f = 0;
        while f < frames {
            let end = (f + STEP).min(frames);
            let sum: f32 = (f..end).map(mono).sum();
            self.ring[self.idx] = sum / (end - f) as f32;
            self.idx = (self.idx + 1) % N;
            f = end;
        }
    }

    /// Bands for the newest 64 samples, with automatic gain (quiet output still moves) and
    /// per-band leveling; fast attack, slower release.
    pub fn analyze(&mut self) -> [f32; 5] {
        let frame_peak = self.ring.iter().fold(0.0f32, |m, s| m.max(s.abs()));
        if frame_peak > self.agc_peak {
            self.agc_peak += (frame_peak - self.agc_peak) * 0.25;
        } else {
            self.agc_peak = (self.agc_peak * 0.992).max(0.035);
        }
        let gain = if frame_peak > 0.0008 {
            (0.55 / self.agc_peak.max(0.035)).clamp(1.0, 14.0)
        } else {
            1.0
        };
        let mut window = [0.0f32; N];
        for (i, slot) in window.iter_mut().enumerate() {
            *slot = (self.ring[(self.idx + i) % N] * gain).clamp(-1.0, 1.0);
        }
        let raw = compute_5band_spectrum(&window);
        for i in 0..5 {
            let peak = &mut self.band_peak[i];
            if raw[i] > *peak {
                *peak += (raw[i] - *peak) * 0.22;
            } else {
                *peak = (*peak * 0.994).max(0.14);
            }
            let target = (raw[i] / *peak).powf(0.78).clamp(0.0, 1.0);
            let k = if target > self.smooth[i] { 0.46 } else { 0.18 };
            self.smooth[i] += (target - self.smooth[i]) * k;
        }
        self.smooth
    }

    /// No audio this frame: let the bars fall.
    pub fn decay(&mut self) -> [f32; 5] {
        for v in &mut self.smooth {
            *v *= 0.86;
        }
        self.smooth
    }
}

/// Whether to send `bands`, given the last frame sent: always while anything moves, once
/// when everything comes to rest (as all zeros), then nothing until sound returns.
pub(crate) fn frame_to_send(bands: [f32; 5], last: Option<[f32; 5]>) -> Option<[f32; 5]> {
    let rest = |b: &[f32; 5]| b.iter().all(|v| *v < REST);
    if rest(&bands) {
        (!last.as_ref().is_some_and(rest)).then_some([0.0; 5])
    } else {
        Some(bands)
    }
}

// ------------------------------------------------------------------ capture

struct Capture {
    client: IAudioClient,
    capture: IAudioCaptureClient,
    fmt: SampleFmt,
    channels: usize,
    block_align: usize,
    device_id: String,
}

impl Capture {
    fn open(en: &IMMDeviceEnumerator) -> Option<Self> {
        const KSDATAFORMAT_SUBTYPE_IEEE_FLOAT: GUID =
            GUID::from_u128(0x0000_0003_0000_0010_8000_00AA_0038_9B71);
        // SAFETY: plain COM calls; the mix format is read, used for Initialize, then freed.
        unsafe {
            let device = en.GetDefaultAudioEndpoint(eRender, eMultimedia).ok()?;
            let device_id = default_render_id(en)?;
            let client: IAudioClient = device.Activate(CLSCTX_ALL, None).ok()?;
            let mix: *mut WAVEFORMATEX = client.GetMixFormat().ok()?;
            if mix.is_null() {
                return None;
            }
            let wf = mix.read_unaligned();
            // WAVEFORMATEXTENSIBLE::SubFormat sits at byte 24 (18 + 2 + 4).
            let ext_float = wf.wFormatTag == 0xFFFE
                && wf.cbSize >= 22
                && mix.cast::<u8>().add(24).cast::<GUID>().read_unaligned()
                    == KSDATAFORMAT_SUBTYPE_IEEE_FLOAT;
            let fmt = SampleFmt::from_wave(wf.wFormatTag, wf.wBitsPerSample, ext_float);
            let init = fmt.map(|_| {
                client.Initialize(
                    AUDCLNT_SHAREMODE_SHARED,
                    AUDCLNT_STREAMFLAGS_LOOPBACK,
                    300_000, // 30 ms buffer
                    0,
                    mix,
                    None,
                )
            });
            CoTaskMemFree(Some(mix.cast()));
            init?.ok()?;
            let capture: IAudioCaptureClient = client.GetService().ok()?;
            client.Start().ok()?;
            Some(Self {
                client,
                capture,
                fmt: fmt?,
                channels: wf.nChannels as usize,
                block_align: wf.nBlockAlign as usize,
                device_id,
            })
        }
    }

    /// Drains every queued packet into `an`. `Ok(true)` if any carried sound; `Err` when the
    /// device went away (reopen).
    fn drain(&self, an: &mut Analyzer) -> windows::core::Result<bool> {
        let mut got = false;
        // SAFETY: each GetBuffer is paired with ReleaseBuffer; the slice covers exactly the
        // `frames * block_align` bytes WASAPI handed out.
        unsafe {
            while self.capture.GetNextPacketSize()? > 0 {
                let mut data: *mut u8 = std::ptr::null_mut();
                let mut frames = 0u32;
                let mut flags = 0u32;
                self.capture.GetBuffer(&mut data, &mut frames, &mut flags, None, None)?;
                let silent = flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 || data.is_null();
                if !silent && frames > 0 {
                    let len = frames as usize * self.block_align;
                    let bytes = std::slice::from_raw_parts(data, len);
                    an.push(bytes, frames as usize, self.block_align, self.channels, self.fmt);
                    got = true;
                }
                self.capture.ReleaseBuffer(frames)?;
            }
        }
        Ok(got)
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        // SAFETY: stops the stream started in `open`.
        let _ = unsafe { self.client.Stop() };
    }
}

// ------------------------------------------------------------------ thread

enum Ctl {
    Wake,
    /// The default output changed (`OnDefaultDeviceChanged`).
    Device,
    Stop,
}

/// Outcome of waiting for the next frame.
#[derive(Debug, PartialEq)]
enum Wait {
    Tick,
    Woken,
    /// The default output changed: reopen on the new one.
    Device,
    Stop,
}

fn wait_until(rx: &Receiver<Ctl>, deadline: Instant) -> Wait {
    match rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
        Ok(Ctl::Wake) => Wait::Woken,
        Ok(Ctl::Device) => Wait::Device,
        Ok(Ctl::Stop) | Err(RecvTimeoutError::Disconnected) => Wait::Stop,
        Err(RecvTimeoutError::Timeout) => Wait::Tick,
    }
}

/// Wakes the capture loop when the default output (render, multimedia: the one captured)
/// changes.
#[implement(IMMNotificationClient)]
struct DefaultOutput {
    tx: Sender<Ctl>,
}

impl IMMNotificationClient_Impl for DefaultOutput_Impl {
    fn OnDeviceStateChanged(&self, _id: &PCWSTR, _state: DEVICE_STATE) -> windows::core::Result<()> {
        Ok(())
    }

    fn OnDeviceAdded(&self, _id: &PCWSTR) -> windows::core::Result<()> {
        Ok(())
    }

    fn OnDeviceRemoved(&self, _id: &PCWSTR) -> windows::core::Result<()> {
        Ok(())
    }

    fn OnDefaultDeviceChanged(&self, flow: EDataFlow, role: ERole, _id: &PCWSTR) -> windows::core::Result<()> {
        if flow == eRender && role == eMultimedia {
            let _ = self.tx.send(Ctl::Device);
        }
        Ok(())
    }

    fn OnPropertyValueChanged(&self, _id: &PCWSTR, _key: &PROPERTYKEY) -> windows::core::Result<()> {
        Ok(())
    }
}

/// The default-output callback, registered while a capture runs; unregistered on drop.
struct DeviceWatch {
    en: IMMDeviceEnumerator,
    client: IMMNotificationClient,
}

impl DeviceWatch {
    /// `None` when the callback can't be registered (the caller polls instead).
    fn register(en: &IMMDeviceEnumerator, tx: &Sender<Ctl>) -> Option<Self> {
        let client: IMMNotificationClient = DefaultOutput { tx: tx.clone() }.into();
        // SAFETY: the client stays alive (held here) until unregistered in `drop`.
        unsafe { en.RegisterEndpointNotificationCallback(&client) }.ok()?;
        Some(Self { en: en.clone(), client })
    }
}

impl Drop for DeviceWatch {
    fn drop(&mut self) {
        // SAFETY: unregisters the callback registered in `register`.
        let _ = unsafe { self.en.UnregisterEndpointNotificationCallback(&self.client) };
    }
}

/// When the capture loop next re-reads the default output by itself: never while the change
/// is pushed (`watched`), else [`DEVICE_CHECK`] from `now`.
fn device_check_after(now: Instant, watched: bool) -> Option<Instant> {
    (!watched).then(|| now + DEVICE_CHECK)
}

fn run(rx: Receiver<Ctl>, tx: Sender<Ctl>, active: Arc<AtomicBool>, sink: EventSink) {
    let _com = ComGuard::new();
    loop {
        if !active.load(Relaxed) {
            // Parked: no capture, no timer.
            match rx.recv() {
                Ok(Ctl::Wake | Ctl::Device) => continue,
                Ok(Ctl::Stop) | Err(_) => return,
            }
        }
        let opened = create_enumerator().and_then(|en| Capture::open(&en).map(|c| (en, c)));
        let Some((en, cap)) = opened else {
            match wait_until(&rx, Instant::now() + OPEN_RETRY) {
                Wait::Stop => return,
                Wait::Tick | Wait::Woken | Wait::Device => continue,
            }
        };
        // Lives as long as this capture (any `break` / `return` below unregisters it).
        let watch = DeviceWatch::register(&en, &tx);
        let mut an = Analyzer::new();
        let mut last_sent: Option<[f32; 5]> = None;
        let mut next_check = device_check_after(Instant::now(), watch.is_some());
        let mut next_frame = Instant::now() + FRAME;
        while active.load(Relaxed) {
            match wait_until(&rx, next_frame) {
                Wait::Stop => return, // `cap` drops: stream stopped
                Wait::Woken => continue, // re-check `active`; same deadline
                Wait::Device => break, // default output changed: reopen on the new one
                Wait::Tick => {}
            }
            let now = Instant::now();
            next_frame = (next_frame + FRAME).max(now);
            if next_check.is_some_and(|t| now >= t) {
                next_check = device_check_after(now, false);
                if default_render_id(&en).as_deref() != Some(cap.device_id.as_str()) {
                    break; // default output changed: reopen on the new one
                }
            }
            let bands = match cap.drain(&mut an) {
                Ok(true) => an.analyze(),
                Ok(false) => an.decay(),
                Err(_) => break, // device invalidated: reopen
            };
            if let Some(b) = frame_to_send(bands, last_sent) {
                last_sent = Some(b);
                sink(Event::Spectrum(b));
            }
        }
    }
}

/// Loopback spectrum for the visualizer. Starts parked; [`set_active`](Self::set_active)`(true)`
/// opens a loopback capture on the default output and emits `Event::Spectrum` at most ~30 Hz
/// (frames while sound plays, one all-zero frame when it falls silent). `set_active(false)`
/// stops and releases the capture: no events, no CPU. Dropping it joins the thread.
pub struct SpectrumMonitor {
    active: Arc<AtomicBool>,
    tx: Sender<Ctl>,
    thread: Option<JoinHandle<()>>,
}

impl SpectrumMonitor {
    /// # Panics
    /// If the OS refuses to create the thread.
    pub fn start(sink: EventSink) -> Self {
        let active = Arc::new(AtomicBool::new(false));
        let (tx, rx) = channel();
        let a = active.clone();
        let wake = tx.clone();
        let thread = std::thread::Builder::new()
            .name("dyn-win-spectrum".into())
            .stack_size(256 * 1024)
            .spawn(move || run(rx, wake, a, sink))
            .expect("spawn dyn-win-spectrum");
        Self { active, tx, thread: Some(thread) }
    }

    /// Capture and emit (`true`) or park (`false`). Cheap; repeated calls are no-ops.
    pub fn set_active(&self, on: bool) {
        if self.active.swap(on, Relaxed) != on {
            let _ = self.tx.send(Ctl::Wake);
        }
    }

    pub fn is_active(&self) -> bool {
        self.active.load(Relaxed)
    }
}

impl Drop for SpectrumMonitor {
    fn drop(&mut self) {
        self.active.store(false, Relaxed);
        let _ = self.tx.send(Ctl::Stop);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::PI;
    use std::sync::Mutex;

    fn sine(bin: f32) -> [f32; N] {
        std::array::from_fn(|i| (2.0 * PI * bin * i as f32 / N as f32).sin())
    }

    #[test]
    fn silence_is_all_zero() {
        assert_eq!(compute_5band_spectrum(&[0.0; N]), [0.0; 5]);
    }

    #[test]
    fn bass_sine_lights_the_bass_band() {
        let b = compute_5band_spectrum(&sine(2.0));
        assert!(b[0] > 0.35, "{b:?}");
        assert!(b[0] > b[4] && b[0] > b[2], "{b:?}");
    }

    #[test]
    fn treble_sine_lights_the_treble_band() {
        let b = compute_5band_spectrum(&sine(25.0));
        assert!(b[4] > 0.35, "{b:?}");
        assert!(b[4] > b[0] && b[4] > b[1], "{b:?}");
    }

    #[test]
    fn mid_sine_peaks_in_the_middle() {
        let b = compute_5band_spectrum(&sine(8.0));
        let max = b.iter().cloned().fold(0.0, f32::max);
        assert_eq!(b[2], max, "{b:?}");
    }

    #[test]
    fn wave_formats() {
        assert_eq!(SampleFmt::from_wave(3, 32, false), Some(SampleFmt::F32));
        assert_eq!(SampleFmt::from_wave(0xFFFE, 32, true), Some(SampleFmt::F32));
        assert_eq!(SampleFmt::from_wave(0xFFFE, 32, false), Some(SampleFmt::I32));
        assert_eq!(SampleFmt::from_wave(1, 24, false), Some(SampleFmt::I24));
        assert_eq!(SampleFmt::from_wave(1, 16, false), Some(SampleFmt::I16));
        assert_eq!(SampleFmt::from_wave(3, 64, false), None);
        assert_eq!(SampleFmt::from_wave(1, 8, false), None);
    }

    #[test]
    fn samples_decode_little_endian() {
        assert_eq!(SampleFmt::I16.read(&(-16384i16).to_le_bytes()), -0.5);
        assert_eq!(SampleFmt::I32.read(&(1i32 << 30).to_le_bytes()), 0.5);
        assert_eq!(SampleFmt::I24.read(&[0x00, 0x00, 0xC0]), -0.5);
        assert_eq!(SampleFmt::I24.read(&[0x00, 0x00, 0x40]), 0.5);
        assert_eq!(SampleFmt::F32.read(&0.25f32.to_le_bytes()), 0.25);
        assert_eq!(SampleFmt::F32.read(&f32::NAN.to_le_bytes()), 0.0);
    }

    #[test]
    fn push_mixes_two_channels_and_decimates_by_four() {
        let mut an = Analyzer::new();
        // 8 stereo i16 frames, 4 extra channels ignored (6-ch layout, block 12 bytes).
        let mut data = Vec::new();
        for _ in 0..8 {
            for c in 0..6i16 {
                let v: i16 = match c {
                    0 => 16384,  // 0.5
                    1 => -8192,  // -0.25
                    _ => 32767,  // ignored
                };
                data.extend_from_slice(&v.to_le_bytes());
            }
        }
        an.push(&data, 8, 12, 6, SampleFmt::I16);
        assert_eq!(an.idx, 2);
        assert!((an.ring[0] - 0.125).abs() < 1e-6 && (an.ring[1] - 0.125).abs() < 1e-6);
        // Truncated buffers never read past the end.
        an.push(&data[..20], 8, 12, 6, SampleFmt::I16);
        assert_eq!(an.idx, 3);
    }

    #[test]
    fn analyzer_levels_quiet_music_and_decays() {
        let mut an = Analyzer::new();
        // A quiet (5 %) 375 Hz-ish tone in the decimated domain: bin 2.
        let tone = sine(2.0);
        for _ in 0..30 {
            an.ring = tone.map(|v| v * 0.05);
            an.idx = 0;
            let b = an.analyze();
            assert!(b.iter().all(|v| (0.0..=1.0).contains(v)), "{b:?}");
        }
        let b = an.smooth;
        assert!(b[0] > 0.5, "gain control lifts quiet input: {b:?}");
        let mut d = b;
        for _ in 0..50 {
            d = an.decay();
        }
        assert!(d.iter().all(|v| *v < REST), "{d:?}");
    }

    #[test]
    fn silence_sends_one_zero_frame_then_nothing() {
        let loud = [0.5, 0.1, 0.0, 0.0, 0.0];
        assert_eq!(frame_to_send(loud, None), Some(loud));
        assert_eq!(frame_to_send([0.001; 5], Some(loud)), Some([0.0; 5]));
        assert_eq!(frame_to_send([0.001; 5], Some([0.0; 5])), None);
        assert_eq!(frame_to_send(loud, Some([0.0; 5])), Some(loud));
    }

    #[test]
    fn a_pushed_device_change_needs_no_polling() {
        let now = Instant::now();
        assert_eq!(device_check_after(now, true), None);
        assert_eq!(device_check_after(now, false), Some(now + DEVICE_CHECK));
    }

    #[test]
    fn a_device_change_wakes_the_wait() {
        let (tx, rx) = channel();
        tx.send(Ctl::Device).unwrap();
        let t = Instant::now();
        assert_eq!(wait_until(&rx, t + Duration::from_secs(5)), Wait::Device);
        assert!(t.elapsed() < Duration::from_secs(1));
        tx.send(Ctl::Wake).unwrap();
        assert_eq!(wait_until(&rx, Instant::now() + Duration::from_secs(5)), Wait::Woken);
        assert_eq!(wait_until(&rx, Instant::now()), Wait::Tick);
        drop(tx);
        assert_eq!(wait_until(&rx, Instant::now() + Duration::from_secs(5)), Wait::Stop);
    }

    #[test]
    fn frame_rate_is_at_most_30_hz() {
        assert!(FRAME >= Duration::from_secs_f64(1.0 / 30.0));
    }

    /// Parked by default; toggling never blocks; drop joins promptly. Spectrum events only
    /// while active (silence may legitimately send none).
    #[test]
    fn monitor_is_silent_while_inactive_and_drops_promptly() {
        let events: Arc<Mutex<Vec<(Instant, Event)>>> = Arc::default();
        let e = events.clone();
        let sink: EventSink = Arc::new(move |ev| e.lock().unwrap().push((Instant::now(), ev)));
        let mon = SpectrumMonitor::start(sink);
        std::thread::sleep(Duration::from_millis(200));
        assert!(events.lock().unwrap().is_empty());
        mon.set_active(true);
        std::thread::sleep(Duration::from_millis(400));
        mon.set_active(false);
        let off = Instant::now();
        std::thread::sleep(Duration::from_millis(200));
        let ev = events.lock().unwrap();
        // ≤ 30 Hz: in 400 ms at most ~12 frames (+1 for scheduling slack).
        assert!(ev.len() <= 13, "{} frames", ev.len());
        assert!(ev.iter().all(|(_, e)| matches!(e, Event::Spectrum(_))));
        assert!(ev.iter().all(|(t, _)| *t <= off + Duration::from_millis(60)), "event after off");
        drop(ev);
        let t = Instant::now();
        drop(mon);
        assert!(t.elapsed() < Duration::from_secs(1));
    }
}
