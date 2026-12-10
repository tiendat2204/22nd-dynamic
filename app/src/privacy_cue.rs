//! Camera / microphone in use, beyond the dots (`island.privacy_dots`):
//!
//! - a short pill names who just started capturing ("Zoom" by an orange
//!   microphone, "Camera" by a green camera when nobody is named), once per
//!   start or new app (`dyn_core::privacy::CueGate`): the island expands to
//!   say it, then the dots stay;
//! - the dots carry the sentence ("Zoom is using the microphone") as their
//!   tooltip and VoiceOver label;
//! - the dots pulse once as they appear, never under Reduce Motion / motion
//!   Off / Low Power (`motion::fades`).

use crate::island::Activity;
use dyn_core::activity::Kind;
use dyn_core::privacy::{sentence, Cue, CueGate, Device};
use dyn_core::PrivacyState;
use objc2_app_kit::NSView;
use objc2_foundation::{NSNumber, NSString};
use objc2_quartz_core::{kCAMediaTimingFunctionEaseInEaseOut, CABasicAnimation, CAMediaTiming, CAMediaTimingFunction};
use std::cell::RefCell;
use std::time::Instant;

/// How long the naming pill stays.
const CUE_SECS: f64 = 3.0;

thread_local! {
    static GATE: RefCell<(CueGate, Instant)> = RefCell::new((CueGate::default(), Instant::now()));
}

fn t(key: &'static str) -> String {
    crate::settings::t(key).to_owned()
}

/// The pill for one cue: the device glyph in its privacy colour, the app
/// (or the device) as the text, the full sentence for VoiceOver.
fn pill(cue: &Cue) -> Activity {
    let (tint, device_key) = match cue.device {
        Device::Mic => (dyn_style::look::SYSTEM_ORANGE, "privacy.mic"),
        Device::Camera => (dyn_style::look::SYSTEM_GREEN, "privacy.camera"),
    };
    let apps: Vec<String> = cue.app.iter().cloned().collect();
    Activity {
        icon: cue.device.symbol().into(),
        text: cue.app.clone().unwrap_or_else(|| t(device_key)),
        tint,
        speech: Some(sentence(cue.device, &apps, t)),
        ..Default::default()
    }
}

/// A new privacy state (`Event::Privacy`): the cues it calls for.
pub fn on_state(p: &PrivacyState) {
    let cues = GATE.with(|g| {
        let mut g = g.borrow_mut();
        let now = g.1.elapsed().as_secs();
        g.0.observe(now, p)
    });
    if !crate::settings::read(|c| c.island.privacy_dots) {
        return;
    }
    // One Notification slot: several cues in one event share one pill (the
    // camera's look leads; each text and sentence is kept), so none is lost.
    let mut pills = cues.iter().map(pill);
    let Some(mut first) = pills.next() else { return };
    for p in pills {
        if p.text != first.text {
            first.text = format!("{} · {}", first.text, p.text);
        }
        first.speech = match (first.speech.take(), p.speech) {
            (Some(a), Some(b)) => Some(format!("{a} {b}")),
            (a, b) => a.or(b),
        };
    }
    crate::controller::push_activity(Kind::Notification, first, CUE_SECS);
}

/// The dots were laid out: `text` as their tooltip / label; a single pulse
/// when they just appeared (`was` = shown before).
pub fn dots_shown(view: &NSView, show: bool, was: bool, text: &str) {
    let tip = show.then(|| NSString::from_str(text)).filter(|_| !text.is_empty());
    if view.toolTip().map(|s| s.to_string()) != tip.as_ref().map(|s| s.to_string()) {
        view.setToolTip(tip.as_deref());
    }
    if show && !text.is_empty() {
        crate::accessibility::set_label(view, text);
    }
    if !show || was || crate::motion::fades() {
        return;
    }
    let Some(layer) = view.layer() else { return };
    let Some(dots) = (unsafe { layer.sublayers() }) else { return };
    for d in dots.iter() {
        let a = CABasicAnimation::animationWithKeyPath(Some(&NSString::from_str("transform.scale")));
        unsafe {
            a.setFromValue(Some(&NSNumber::new_f64(1.0)));
            a.setToValue(Some(&NSNumber::new_f64(1.5)));
            a.setTimingFunction(Some(&CAMediaTimingFunction::functionWithName(kCAMediaTimingFunctionEaseInEaseOut)));
        }
        a.setDuration(crate::motion::secs(0.28));
        a.setAutoreverses(true);
        a.setBeginTime(objc2_quartz_core::CACurrentMediaTime() + crate::motion::secs(0.12));
        d.addAnimation_forKey(&a, Some(&NSString::from_str("privacy-pulse")));
    }
}

/// `--demo-mic` / `--demo-cam`: a made-up capture (Zoom on the microphone,
/// an unnamed camera as macOS reports it), after a quiet baseline. Nothing
/// is opened.
pub fn demo(mic: bool, cam: bool) {
    crate::controller::demo_event(dyn_core::Event::Privacy(PrivacyState::default()));
    crate::controller::demo_event(dyn_core::Event::Privacy(PrivacyState {
        camera_in_use: cam,
        mic_in_use: mic,
        camera_apps: Vec::new(),
        mic_apps: if mic { vec!["Zoom".into()] } else { Vec::new() },
    }));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pills_name_the_app_or_the_device() {
        let p = pill(&Cue { device: Device::Mic, app: Some("Zoom".into()) });
        assert_eq!(p.text, "Zoom");
        assert_eq!(p.icon, "mic.fill");
        assert_eq!(p.tint, dyn_style::look::SYSTEM_ORANGE);
        assert_eq!(p.speech.as_deref(), Some("Zoom is using the microphone"));
        let c = pill(&Cue { device: Device::Camera, app: None });
        assert_eq!(c.text, "Camera");
        assert_eq!(c.tint, dyn_style::look::SYSTEM_GREEN);
        assert_eq!(c.speech.as_deref(), Some("Camera in use"));
    }
}
