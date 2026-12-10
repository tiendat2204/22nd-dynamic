//! Pure helpers: audio endpoint classification, Bluetooth name handling, stable ids.

use dyn_core::AudioDeviceKind;
use std::collections::BTreeSet;

/// `PKEY_AudioEndpoint_FormFactor` values (`EndpointFormFactor`).
pub(crate) mod form_factor {
    pub const SPEAKERS: u32 = 1;
    pub const HEADPHONES: u32 = 3;
    pub const HEADSET: u32 = 5;
    pub const DIGITAL_AUDIO_DISPLAY: u32 = 9;
}

/// Friendly-name heuristic for Bluetooth audio endpoints (used when the enumerator is unknown).
// Adapted from DynamicRust (AndrewNg/AndrewQng, GPL-3.0), src/audio.rs, modified 2026-12-08
pub fn looks_like_bluetooth_name(name: &str) -> bool {
    let l = name.to_lowercase();
    l.contains("bluetooth")
        || l.contains("airpods")
        || l.contains("galaxy buds")
        || l.contains("hands-free")
        || l.contains("a2dp")
        || l.contains("stereo)")
        || l.contains("wh-1000")
        || l.contains("wf-1000")
        || l.contains("qc35")
        || l.contains("qc45")
        || l.contains("quietcomfort")
        || l.contains("beats ")
        || l.contains("soundcore")
}

// Adapted from DynamicRust (AndrewNg/AndrewQng, GPL-3.0), src/audio.rs, modified 2026-12-08
pub(crate) fn looks_like_headphone_name(name: &str) -> bool {
    let l = name.to_lowercase();
    l.contains("headphone")
        || l.contains("headset")
        || l.contains("earbud")
        || l.contains("earphone")
        || l.contains("earpiece")
        || l.contains("airpods")
        || l.contains("buds")
        || l.contains("tai nghe")
}

fn looks_like_display_name(name: &str) -> bool {
    let l = name.to_lowercase();
    l.contains("hdmi")
        || l.contains("displayport")
        || l.contains("display audio")
        || l.contains("nvidia high definition")
        || l.contains("amd high definition")
}

fn looks_like_speaker_name(name: &str) -> bool {
    let l = name.to_lowercase();
    l.contains("speaker")
        // Vietnamese "loa"; match as a whole word so it never hits "bloat" and friends.
        || l.split(|c: char| !c.is_alphanumeric()).any(|w| w == "loa")
}

/// Maps an endpoint's friendly name, device enumerator (`BTHENUM`, `USB`, `HDAUDIO`, ...) and
/// optional `PKEY_AudioEndpoint_FormFactor` to the UI-level kind.
///
/// Order: Bluetooth, display (HDMI/DisplayPort), headphones, USB, built-in speaker, other.
/// The enumerator is authoritative for Bluetooth when it is a known wired bus (`USB`,
/// `HDAUDIO`, ...): a wired device named "... Stereo)" is not Bluetooth. `INTELAUDIO` is not in
/// that list: Intel Smart Sound Technology also hosts Bluetooth offload endpoints. Virtual
/// devices (`ROOT`: Steam Streaming Speakers, NVIDIA Broadcast, ...) are [`Other`].
///
/// [`Other`]: AudioDeviceKind::Other
pub fn classify_device(name: &str, enumerator: &str, form_factor: Option<u32>) -> AudioDeviceKind {
    let en = enumerator.trim().to_ascii_uppercase();
    let wired_bus = matches!(en.as_str(), "USB" | "HDAUDIO" | "PCI" | "ACPI");
    if en.starts_with("BTH") || (!wired_bus && en != "ROOT" && looks_like_bluetooth_name(name)) {
        return AudioDeviceKind::Bluetooth;
    }
    if en == "ROOT" {
        return AudioDeviceKind::Other;
    }
    if form_factor == Some(form_factor::DIGITAL_AUDIO_DISPLAY) || looks_like_display_name(name) {
        return AudioDeviceKind::Display;
    }
    if matches!(form_factor, Some(form_factor::HEADPHONES | form_factor::HEADSET))
        || looks_like_headphone_name(name)
    {
        return AudioDeviceKind::Headphones;
    }
    if en == "USB" {
        return AudioDeviceKind::Usb;
    }
    if form_factor == Some(form_factor::SPEAKERS) || looks_like_speaker_name(name) {
        return AudioDeviceKind::BuiltInSpeaker;
    }
    AudioDeviceKind::Other
}

/// Profile suffixes Windows appends to Bluetooth endpoint names.
const BT_PROFILE_SUFFIXES: [&str; 6] = [
    "hands-free ag audio",
    "hands-free hf audio",
    "hands-free",
    "stereo",
    "a2dp",
    "avrcp",
];

/// Windows numbers re-paired devices: `"2- SRS-XB41"` -> `"SRS-XB41"`.
fn strip_duplicate_prefix(s: &str) -> &str {
    let digits = s.bytes().take_while(u8::is_ascii_digit).count();
    match s[digits..].strip_prefix("- ") {
        Some(rest) if digits > 0 => rest.trim_start(),
        _ => s,
    }
}

/// `"Headphones (WH-1000XM4 Stereo)"` -> `"WH-1000XM4"`: the user-facing device name of a
/// Bluetooth endpoint, without the profile suffix, so the A2DP and Hands-Free endpoints of one
/// headset resolve to the same name.
pub fn bluetooth_device_name(friendly: &str) -> String {
    let s = friendly.trim();
    let inner = match (s.find('('), s.rfind(')')) {
        (Some(a), Some(b)) if b > a => &s[a + 1..b],
        _ => s,
    };
    let mut name = strip_duplicate_prefix(inner.trim());
    'strip: loop {
        let lower = name.to_ascii_lowercase();
        for suf in BT_PROFILE_SUFFIXES {
            if lower.ends_with(suf) && name.len() > suf.len() {
                let head = &name[..name.len() - suf.len()];
                if head.ends_with(' ') {
                    name = head.trim_end();
                    continue 'strip;
                }
            }
        }
        break;
    }
    name.to_string()
}

/// Upgrades an endpoint to [`AudioDeviceKind::Bluetooth`] when its device name matches a paired
/// Bluetooth device (`known`, names as from [`bluetooth_device_name`]). Needed for offload
/// stacks (Intel Smart Sound Technology) that expose Bluetooth audio under a non-`BTH`
/// enumerator with a plain "Headphones (Name)" friendly name. Only generic kinds are upgraded.
pub fn refine_with_known_bluetooth(
    kind: AudioDeviceKind,
    name: &str,
    known: &BTreeSet<String>,
) -> AudioDeviceKind {
    if !matches!(
        kind,
        AudioDeviceKind::Headphones | AudioDeviceKind::BuiltInSpeaker | AudioDeviceKind::Other
    ) {
        return kind;
    }
    if known.contains(&bluetooth_device_name(name)) {
        AudioDeviceKind::Bluetooth
    } else {
        kind
    }
}

/// The generic Intel SST "Internal AUX Jack (... for Bluetooth Audio)" offload pin, which is a
/// transport, not a device the user would recognize.
pub fn is_bluetooth_offload_pin(friendly: &str) -> bool {
    let l = friendly.to_lowercase();
    l.contains("smart sound technology") && l.contains("bluetooth")
}

/// Endpoint names Windows puts in front of the device's own name
/// ("Speakers (Wuzhi Audio)"): they say what the jack is, not what the device is.
const GENERIC_ENDPOINTS: [&str; 16] = [
    "speakers",
    "speaker",
    "headphones",
    "headphone",
    "headset",
    "headset earphone",
    "earphones",
    "speakers/headphones",
    "speakers / headphones",
    "line",
    "line out",
    "output",
    "audio",
    "digital output",
    "loa",
    "tai nghe",
];

/// Splits `"Outer (Inner)"` at the parenthesis that closes the name (nested ones inside the
/// inner part are kept: `"Speakers (Realtek(R) Audio)"`).
fn split_trailing_parens(s: &str) -> Option<(&str, &str)> {
    let body = s.strip_suffix(')')?;
    let mut depth = 1usize;
    for (i, c) in body.char_indices().rev() {
        match c {
            ')' => depth += 1,
            '(' => {
                depth -= 1;
                if depth == 0 {
                    return Some((body[..i].trim(), body[i + 1..].trim()));
                }
            }
            _ => {}
        }
    }
    None
}

/// Drops trademark marks: `"Realtek(R) Audio"` -> `"Realtek Audio"`.
fn strip_marks(s: &str) -> String {
    let mut out = s.to_string();
    for mark in ["(R)", "(r)", "(TM)", "(tm)", "\u{ae}", "\u{2122}"] {
        out = out.replace(mark, "");
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// What the output picker calls an endpoint: the device's product name, not the endpoint's
/// `"Speakers (…)"` wrapper. `"Speakers (Wuzhi Audio)"` -> `"Wuzhi Audio"`,
/// `"MSI MP251L E2 (NVIDIA High Definition Audio)"` -> `"MSI MP251L E2"` (a named endpoint
/// keeps its own name and drops the driver), `"Speakers (Realtek(R) Audio)"` ->
/// `"Realtek Audio"`. A Bluetooth endpoint also loses its profile suffix and the re-pair
/// number (`"Headphones (2- WH-1000XM4 Stereo)"` -> `"WH-1000XM4"`).
pub fn output_display_name(friendly: &str, bluetooth: bool) -> String {
    let s = friendly.trim();
    let name = match split_trailing_parens(s) {
        Some((outer, inner)) if !inner.is_empty() && (outer.is_empty() || GENERIC_ENDPOINTS.contains(&outer.to_lowercase().as_str())) => {
            if bluetooth {
                bluetooth_device_name(s)
            } else {
                strip_duplicate_prefix(inner).to_string()
            }
        }
        Some((outer, _)) if !outer.is_empty() => outer.to_string(),
        _ if bluetooth => bluetooth_device_name(s),
        _ => s.to_string(),
    };
    let clean = strip_marks(&name);
    if clean.is_empty() {
        s.to_string()
    } else {
        clean
    }
}

/// Stable 32-bit id (FNV-1a) for an endpoint id string, for `AudioDevice::id`.
pub fn endpoint_id_hash(id: &str) -> u32 {
    let mut h: u32 = 0x811c_9dc5;
    for b in id.bytes() {
        h ^= b as u32;
        h = h.wrapping_mul(0x0100_0193);
    }
    h
}

#[cfg(test)]
mod tests {
    use super::*;
    use AudioDeviceKind::*;

    #[test]
    fn bluetooth_name_heuristic() {
        assert!(looks_like_bluetooth_name("AirPods Pro (Stereo)"));
        assert!(looks_like_bluetooth_name("Sony WH-1000XM5 Bluetooth"));
        assert!(looks_like_bluetooth_name("Headset (J201 Hands-Free)"));
        assert!(looks_like_bluetooth_name("Headphones (Huy\u{2019}s Beats Studio\u{b3})"));
        assert!(looks_like_bluetooth_name("Galaxy Buds2 Pro"));
        assert!(!looks_like_bluetooth_name("Speakers (Realtek(R) Audio)"));
        assert!(!looks_like_bluetooth_name("Speakers (Steam Streaming Speakers)"));
        assert!(!looks_like_bluetooth_name("MSI MP251L E2 (NVIDIA High Definition Audio)"));
        assert!(!looks_like_bluetooth_name(""));
    }

    #[test]
    fn classify_by_enumerator_wins() {
        // Bluetooth stacks report BTHENUM / BTHHFENUM / BTHLE... for the endpoint's device.
        assert_eq!(classify_device("Headphones (J201)", "BTHENUM", Some(3)), Bluetooth);
        assert_eq!(classify_device("Speakers (Wuzhi Audio)", "BTHENUM", Some(1)), Bluetooth);
        assert_eq!(classify_device("Headset (Foo)", "bthhfenum", None), Bluetooth);
        assert_eq!(classify_device("Speaker", "BTHLEAUDIO", None), Bluetooth);
    }

    #[test]
    fn classify_bluetooth_by_name_when_enumerator_unknown() {
        assert_eq!(classify_device("Headphones (AirPods Pro Stereo)", "", None), Bluetooth);
        assert_eq!(classify_device("Headphones (AirPods Pro Stereo)", "SWD", None), Bluetooth);
    }

    #[test]
    fn known_hardware_bus_overrides_misleading_name() {
        // "(... Stereo)" on a wired device must not become Bluetooth.
        assert_eq!(classify_device("Speakers (USB Audio Stereo)", "USB", Some(1)), Usb);
        assert_eq!(classify_device("Speakers (Realtek Stereo)", "HDAUDIO", Some(1)), BuiltInSpeaker);
    }

    #[test]
    fn classify_headphones() {
        assert_eq!(classify_device("Headphones (Realtek(R) Audio)", "HDAUDIO", Some(3)), Headphones);
        assert_eq!(classify_device("Headset (Wired)", "INTELAUDIO", Some(5)), Headphones);
        assert_eq!(classify_device("Tai nghe (Realtek)", "HDAUDIO", None), Headphones);
        // A wired USB headset is still headphones to the user.
        assert_eq!(classify_device("Headset (Logitech USB Headset)", "USB", Some(5)), Headphones);
    }

    #[test]
    fn classify_speakers_usb_display() {
        assert_eq!(classify_device("Speakers (Realtek(R) Audio)", "HDAUDIO", Some(1)), BuiltInSpeaker);
        assert_eq!(classify_device("Speakers (Realtek(R) Audio)", "", None), BuiltInSpeaker);
        assert_eq!(classify_device("Loa (Realtek)", "HDAUDIO", None), BuiltInSpeaker);
        assert_eq!(classify_device("DAC (USB Audio DAC)", "USB", None), Usb);
        assert_eq!(
            classify_device("MSI MP251L E2 (NVIDIA High Definition Audio)", "HDAUDIO", Some(9)),
            Display
        );
        assert_eq!(classify_device("LG TV (HDMI)", "", None), Display);
        assert_eq!(classify_device("DELL U2720Q (DisplayPort)", "", None), Display);
        assert_eq!(classify_device("Digital Output (S/PDIF)", "HDAUDIO", Some(8)), Other);
        assert_eq!(classify_device("Line Out", "", None), Other);
    }

    #[test]
    fn virtual_root_devices_are_other() {
        // Steam Streaming Speakers, NVIDIA Broadcast, ... enumerate under ROOT.
        assert_eq!(classify_device("Speakers (Steam Streaming Speakers)", "ROOT", Some(1)), Other);
        assert_eq!(classify_device("Speakers (NVIDIA Broadcast)", "ROOT", Some(9)), Other);
    }

    #[test]
    fn intel_sst_bluetooth_offload_pins() {
        // Intel Smart Sound Technology hosts Bluetooth offload endpoints under INTELAUDIO.
        assert_eq!(
            classify_device("Internal AUX Jack (CHARGE MINI Hands-Free)", "INTELAUDIO", Some(10)),
            Bluetooth
        );
        // Without a hint in the name it looks like a wired headphone jack on its own...
        assert_eq!(classify_device("Headphones (J201)", "INTELAUDIO", Some(3)), Headphones);
        // ...until it matches a paired Bluetooth device.
        let known: BTreeSet<String> = ["J201", "JBL Go 3"].iter().map(|s| s.to_string()).collect();
        assert_eq!(refine_with_known_bluetooth(Headphones, "Headphones (J201)", &known), Bluetooth);
        assert_eq!(refine_with_known_bluetooth(BuiltInSpeaker, "Speakers (JBL Go 3)", &known), Bluetooth);
        assert_eq!(refine_with_known_bluetooth(Other, "Microphone (J201)", &known), Bluetooth);
        // Wired / unrelated devices are untouched.
        assert_eq!(
            refine_with_known_bluetooth(Headphones, "Headphones (Realtek(R) Audio)", &known),
            Headphones
        );
        assert_eq!(refine_with_known_bluetooth(Display, "J201 (HDMI)", &known), Display);
        assert_eq!(refine_with_known_bluetooth(Usb, "Speakers (J201)", &known), Usb);
        assert_eq!(refine_with_known_bluetooth(Bluetooth, "Speakers (X)", &known), Bluetooth);
    }

    #[test]
    fn offload_pin_names_are_not_devices() {
        assert!(is_bluetooth_offload_pin(
            "Internal AUX Jack (Intel\u{ae} Smart Sound Technology for Bluetooth\u{ae} Audio)"
        ));
        assert!(!is_bluetooth_offload_pin("Headphones (J201)"));
        assert!(!is_bluetooth_offload_pin(
            "Microphone Array (Intel\u{ae} Smart Sound Technology for Digital Microphones)"
        ));
    }

    #[test]
    fn bluetooth_device_name_drops_duplicate_prefix() {
        // Windows numbers re-paired devices: "Speakers (2- SRS-XB41)".
        assert_eq!(bluetooth_device_name("Speakers (2- SRS-XB41)"), "SRS-XB41");
        assert_eq!(bluetooth_device_name("Speakers (12- Foo Bar Stereo)"), "Foo Bar");
        // Only a numeric prefix, and only with the dash.
        assert_eq!(bluetooth_device_name("Headphones (2 Pro)"), "2 Pro");
        assert_eq!(bluetooth_device_name("Headphones (WH-1000XM4)"), "WH-1000XM4");
    }

    #[test]
    fn bluetooth_device_name_strips_profile_suffix() {
        assert_eq!(bluetooth_device_name("Headphones (WH-1000XM4 Stereo)"), "WH-1000XM4");
        assert_eq!(bluetooth_device_name("Headset (WH-1000XM4 Hands-Free)"), "WH-1000XM4");
        assert_eq!(bluetooth_device_name("Headset (J201 Hands-Free AG Audio)"), "J201");
        assert_eq!(
            bluetooth_device_name("Headphones (Huy\u{2019}s Beats Studio\u{b3})"),
            "Huy\u{2019}s Beats Studio\u{b3}"
        );
        assert_eq!(bluetooth_device_name("Speakers (Wuzhi Audio)"), "Wuzhi Audio");
        assert_eq!(bluetooth_device_name("AirPods Pro"), "AirPods Pro");
        assert_eq!(bluetooth_device_name("Headphones (AirPods Pro - Find My Stereo)"), "AirPods Pro - Find My");
        assert_eq!(bluetooth_device_name(""), "");
    }

    #[test]
    fn output_names_drop_the_endpoint_wrapper() {
        assert_eq!(output_display_name("Speakers (Wuzhi Audio)", true), "Wuzhi Audio");
        assert_eq!(output_display_name("Speakers (Steam Streaming Speakers)", false), "Steam Streaming Speakers");
        assert_eq!(output_display_name("Speakers (Steam Streaming Microphone)", false), "Steam Streaming Microphone");
        assert_eq!(output_display_name("Speakers (Realtek(R) Audio)", false), "Realtek Audio");
        assert_eq!(output_display_name("Headphones (2- WH-1000XM4 Stereo)", true), "WH-1000XM4");
        assert_eq!(output_display_name("Headset Earphone (Jabra Evolve 65)", false), "Jabra Evolve 65");
        assert_eq!(output_display_name("Speakers/Headphones (Realtek Audio)", false), "Realtek Audio");
    }

    #[test]
    fn named_endpoints_keep_their_name_and_drop_the_driver() {
        assert_eq!(output_display_name("MSI MP251L E2 (NVIDIA High Definition Audio)", false), "MSI MP251L E2");
        assert_eq!(output_display_name("Digital Audio (S/PDIF) (High Definition Audio Device)", false), "Digital Audio (S/PDIF)");
        assert_eq!(output_display_name("LG HDR 4K (Intel(R) Display Audio)", false), "LG HDR 4K");
    }

    #[test]
    fn plain_names_pass_through() {
        assert_eq!(output_display_name("  AirPods Pro  ", true), "AirPods Pro");
        assert_eq!(output_display_name("CABLE Input", false), "CABLE Input");
        assert_eq!(output_display_name("Speakers", false), "Speakers");
        assert_eq!(output_display_name("Speakers ()", false), "Speakers");
        assert_eq!(output_display_name("Odd (name", false), "Odd (name");
        assert_eq!(output_display_name("", false), "");
    }

    #[test]
    fn id_hash_is_stable_and_distinct() {
        let a = "{0.0.0.00000000}.{AD44B9B2-ACF3-4E60-9535-AA94F59256B3}";
        let b = "{0.0.0.00000000}.{71A3E0F5-43E3-4914-8DE1-87572AD9DE75}";
        assert_eq!(endpoint_id_hash(a), endpoint_id_hash(a));
        assert_ne!(endpoint_id_hash(a), endpoint_id_hash(b));
        // FNV-1a 32 reference vectors.
        assert_eq!(endpoint_id_hash(""), 0x811c_9dc5);
        assert_eq!(endpoint_id_hash("a"), 0xe40c_292c);
    }
}
