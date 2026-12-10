//! The island's UI glyphs: Phosphor Icons (<https://github.com/phosphor-icons/core>,
//! MIT, © 2023 Phosphor Icons), vendored as SVG path data at tag **v2.0.8**
//! (commit d42782b2abe747d904b971ccab48b182a1455f86): only the icons the
//! island uses, each in the weight its use wants — `fill` for status glyphs
//! and media transport, `bold` for chrome (regular's 16-unit stroke reads
//! too thin at the island's 11–14 pt).
//!
//! The shared code names glyphs by their SF Symbol name (`Activity::icon`,
//! `Status::symbol`, …); [`Icon::for_symbol`] maps those names here, so the
//! names stay the vocabulary (and the VoiceOver wording keyed on them,
//! `speech`) while both apps draw the Phosphor path, tinted with the
//! current colour (`crate::mark`). A name with no entry stays a system glyph
//! (SF Symbol on macOS, Segoe Fluent on Windows): see [`KEPT_SYSTEM`].

use crate::brand::{parse, Seg};

/// Side of Phosphor's view box.
pub const VIEW_BOX: f64 = 256.0;

/// The pinned upstream tag.
pub const TAG: &str = "v2.0.8";

/// SF Symbol names kept as system glyphs on purpose: a system meaning
/// Phosphor has no picture for (AirPods, AirPlay, AirDrop) or a lock key
/// it lacks (Num Lock's boxed `#`).
pub const KEPT_SYSTEM: [&str; 5] = ["airpods", "airplayaudio", "airdrop", "number.square", "number.square.fill"];

/// A vendored Phosphor icon (name = upstream file, weight suffix included).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Icon {
    MusicNoteFill,
    PlayFill,
    PauseFill,
    FastForwardFill,
    RewindFill,
    ShuffleBold,
    RepeatBold,
    RepeatOnceBold,
    SpeakerHifiFill,
    TelevisionSimpleBold,
    CheckBold,
    HeadphonesFill,
    SpeakerSlashFill,
    SpeakerSlashBold,
    SpeakerNoneFill,
    SpeakerLowFill,
    SpeakerHighFill,
    SunFill,
    SunDimFill,
    ArrowFatLineUpFill,
    ArrowFatLineUpBold,
    UsbBold,
    PlugsBold,
    BatteryChargingBold,
    BatteryLowBold,
    BatteryFullBold,
    BatteryEmptyBold,
    LightningFill,
    CheckCircleFill,
    XCircleFill,
    WarningCircleFill,
    WarningFill,
    DotsThreeBold,
    TerminalWindowBold,
    TerminalWindowFill,
    FileTextBold,
    TimerBold,
    TrayBold,
    CpuBold,
    GearSixFill,
    PushPinBold,
    PushPinFill,
    BellFill,
    CalendarBlankBold,
    VideoCameraFill,
    SparkleFill,
    CodeBold,
    HammerFill,
    InfoBold,
    XBold,
    ArrowCircleDownBold,
    MicrophoneFill,
    MicrophoneSlashFill,
    GlobeBold,
    WifiSlashBold,
    CoffeeFill,
    CopyBold,
    FolderBold,
    GaugeBold,
    ArrowCounterClockwiseBold,
    ArrowClockwiseBold,
    ArrowUpRightBold,
    ArrowDownBold,
    DownloadSimpleBold,
    ExportBold,
    MoonStarsFill,
    CloudFill,
    CloudSunFill,
    CloudMoonFill,
    CloudRainFill,
    CloudLightningFill,
    CloudSnowFill,
    CloudFogFill,
    MonitorFill,
    BluetoothFill,
}

impl Icon {
    /// Every vendored icon.
    pub const ALL: [Icon; 75] = [Icon::MusicNoteFill, Icon::PlayFill, Icon::PauseFill, Icon::FastForwardFill, Icon::RewindFill, Icon::ShuffleBold, Icon::RepeatBold, Icon::RepeatOnceBold, Icon::SpeakerHifiFill, Icon::TelevisionSimpleBold, Icon::CheckBold, Icon::HeadphonesFill, Icon::SpeakerSlashFill, Icon::SpeakerSlashBold, Icon::SpeakerNoneFill, Icon::SpeakerLowFill, Icon::SpeakerHighFill, Icon::SunFill, Icon::SunDimFill, Icon::ArrowFatLineUpFill, Icon::ArrowFatLineUpBold, Icon::UsbBold, Icon::PlugsBold, Icon::BatteryChargingBold, Icon::BatteryLowBold, Icon::BatteryFullBold, Icon::BatteryEmptyBold, Icon::LightningFill, Icon::CheckCircleFill, Icon::XCircleFill, Icon::WarningCircleFill, Icon::WarningFill, Icon::DotsThreeBold, Icon::TerminalWindowBold, Icon::TerminalWindowFill, Icon::FileTextBold, Icon::TimerBold, Icon::TrayBold, Icon::CpuBold, Icon::GearSixFill, Icon::PushPinBold, Icon::PushPinFill, Icon::BellFill, Icon::CalendarBlankBold, Icon::VideoCameraFill, Icon::SparkleFill, Icon::CodeBold, Icon::HammerFill, Icon::InfoBold, Icon::XBold, Icon::ArrowCircleDownBold, Icon::MicrophoneFill, Icon::MicrophoneSlashFill, Icon::GlobeBold, Icon::WifiSlashBold, Icon::CoffeeFill, Icon::CopyBold, Icon::FolderBold, Icon::GaugeBold, Icon::ArrowCounterClockwiseBold, Icon::ArrowClockwiseBold, Icon::ArrowUpRightBold, Icon::ArrowDownBold, Icon::DownloadSimpleBold, Icon::ExportBold, Icon::MoonStarsFill, Icon::CloudFill, Icon::CloudSunFill, Icon::CloudMoonFill, Icon::CloudRainFill, Icon::CloudLightningFill, Icon::CloudSnowFill, Icon::CloudFogFill, Icon::MonitorFill, Icon::BluetoothFill];

    /// The upstream file name (`assets/<weight>/<name>.svg`).
    pub const fn name(self) -> &'static str {
        match self {
            Icon::MusicNoteFill => "music-note-fill",
            Icon::PlayFill => "play-fill",
            Icon::PauseFill => "pause-fill",
            Icon::FastForwardFill => "fast-forward-fill",
            Icon::RewindFill => "rewind-fill",
            Icon::ShuffleBold => "shuffle-bold",
            Icon::RepeatBold => "repeat-bold",
            Icon::RepeatOnceBold => "repeat-once-bold",
            Icon::SpeakerHifiFill => "speaker-hifi-fill",
            Icon::TelevisionSimpleBold => "television-simple-bold",
            Icon::MonitorFill => "monitor-fill",
            Icon::BluetoothFill => "bluetooth-fill",
            Icon::CheckBold => "check-bold",
            Icon::HeadphonesFill => "headphones-fill",
            Icon::SpeakerSlashFill => "speaker-slash-fill",
            Icon::SpeakerSlashBold => "speaker-slash-bold",
            Icon::SpeakerNoneFill => "speaker-none-fill",
            Icon::SpeakerLowFill => "speaker-low-fill",
            Icon::SpeakerHighFill => "speaker-high-fill",
            Icon::SunFill => "sun-fill",
            Icon::SunDimFill => "sun-dim-fill",
            Icon::ArrowFatLineUpFill => "arrow-fat-line-up-fill",
            Icon::ArrowFatLineUpBold => "arrow-fat-line-up-bold",
            Icon::UsbBold => "usb-bold",
            Icon::PlugsBold => "plugs-bold",
            Icon::BatteryChargingBold => "battery-charging-bold",
            Icon::BatteryLowBold => "battery-low-bold",
            Icon::BatteryFullBold => "battery-full-bold",
            Icon::BatteryEmptyBold => "battery-empty-bold",
            Icon::LightningFill => "lightning-fill",
            Icon::CheckCircleFill => "check-circle-fill",
            Icon::XCircleFill => "x-circle-fill",
            Icon::WarningCircleFill => "warning-circle-fill",
            Icon::WarningFill => "warning-fill",
            Icon::DotsThreeBold => "dots-three-bold",
            Icon::TerminalWindowBold => "terminal-window-bold",
            Icon::TerminalWindowFill => "terminal-window-fill",
            Icon::FileTextBold => "file-text-bold",
            Icon::TimerBold => "timer-bold",
            Icon::TrayBold => "tray-bold",
            Icon::CpuBold => "cpu-bold",
            Icon::GearSixFill => "gear-six-fill",
            Icon::PushPinBold => "push-pin-bold",
            Icon::PushPinFill => "push-pin-fill",
            Icon::BellFill => "bell-fill",
            Icon::CalendarBlankBold => "calendar-blank-bold",
            Icon::VideoCameraFill => "video-camera-fill",
            Icon::SparkleFill => "sparkle-fill",
            Icon::CodeBold => "code-bold",
            Icon::HammerFill => "hammer-fill",
            Icon::InfoBold => "info-bold",
            Icon::XBold => "x-bold",
            Icon::ArrowCircleDownBold => "arrow-circle-down-bold",
            Icon::MicrophoneFill => "microphone-fill",
            Icon::MicrophoneSlashFill => "microphone-slash-fill",
            Icon::GlobeBold => "globe-bold",
            Icon::WifiSlashBold => "wifi-slash-bold",
            Icon::CoffeeFill => "coffee-fill",
            Icon::CopyBold => "copy-bold",
            Icon::FolderBold => "folder-bold",
            Icon::GaugeBold => "gauge-bold",
            Icon::ArrowCounterClockwiseBold => "arrow-counter-clockwise-bold",
            Icon::ArrowClockwiseBold => "arrow-clockwise-bold",
            Icon::ArrowUpRightBold => "arrow-up-right-bold",
            Icon::ArrowDownBold => "arrow-down-bold",
            Icon::DownloadSimpleBold => "download-simple-bold",
            Icon::ExportBold => "export-bold",
            Icon::MoonStarsFill => "moon-stars-fill",
            Icon::CloudFill => "cloud-fill",
            Icon::CloudSunFill => "cloud-sun-fill",
            Icon::CloudMoonFill => "cloud-moon-fill",
            Icon::CloudRainFill => "cloud-rain-fill",
            Icon::CloudLightningFill => "cloud-lightning-fill",
            Icon::CloudSnowFill => "cloud-snow-fill",
            Icon::CloudFogFill => "cloud-fog-fill",
        }
    }

    /// SVG path data in the 256 × 256 view box (nonzero fill).
    pub const fn path(self) -> &'static str {
        match self {
            Icon::MusicNoteFill => "M210.3,56.34l-80-24A8,8,0,0,0,120,40V148.26A48,48,0,1,0,136,184V98.75l69.7,20.91A8,8,0,0,0,216,112V64A8,8,0,0,0,210.3,56.34Z",
            Icon::PlayFill => "M240,128a15.74,15.74,0,0,1-7.6,13.51L88.32,229.65a16,16,0,0,1-16.2.3A15.86,15.86,0,0,1,64,216.13V39.87a15.86,15.86,0,0,1,8.12-13.82,16,16,0,0,1,16.2.3L232.4,114.49A15.74,15.74,0,0,1,240,128Z",
            Icon::PauseFill => "M216,48V208a16,16,0,0,1-16,16H160a16,16,0,0,1-16-16V48a16,16,0,0,1,16-16h40A16,16,0,0,1,216,48ZM96,32H56A16,16,0,0,0,40,48V208a16,16,0,0,0,16,16H96a16,16,0,0,0,16-16V48A16,16,0,0,0,96,32Z",
            Icon::FastForwardFill => "M248,128a15.76,15.76,0,0,1-7.33,13.34L152.48,197.5A15.91,15.91,0,0,1,128,184.16v-37.3L48.48,197.5A15.91,15.91,0,0,1,24,184.16V71.84A15.91,15.91,0,0,1,48.48,58.5L128,109.14V71.84A15.91,15.91,0,0,1,152.48,58.5l88.19,56.16A15.76,15.76,0,0,1,248,128Z",
            Icon::RewindFill => "M232,71.84V184.16a15.92,15.92,0,0,1-24.48,13.34L128,146.86v37.3a15.92,15.92,0,0,1-24.48,13.34L15.33,141.34a15.8,15.8,0,0,1,0-26.68L103.52,58.5A15.91,15.91,0,0,1,128,71.84v37.3L207.52,58.5A15.91,15.91,0,0,1,232,71.84Z",
            Icon::ShuffleBold => "M240.49,175.51a12,12,0,0,1,0,17l-24,24a12,12,0,0,1-17-17L203,196h-2.09a76.17,76.17,0,0,1-61.85-31.83L97.38,105.78A52.1,52.1,0,0,0,55.06,84H32a12,12,0,0,1,0-24H55.06a76.17,76.17,0,0,1,61.85,31.83l41.71,58.39A52.1,52.1,0,0,0,200.94,172H203l-3.52-3.51a12,12,0,0,1,17-17Zm-95.62-72.62a12,12,0,0,0,16.93-1.13A52,52,0,0,1,200.94,84H203l-3.52,3.51a12,12,0,0,0,17,17l24-24a12,12,0,0,0,0-17l-24-24a12,12,0,0,0-17,17L203,60h-2.09a76,76,0,0,0-57.2,26A12,12,0,0,0,144.87,102.89Zm-33.74,50.22a12,12,0,0,0-16.93,1.13A52,52,0,0,1,55.06,172H32a12,12,0,0,0,0,24H55.06a76,76,0,0,0,57.2-26A12,12,0,0,0,111.13,153.11Z",
            Icon::RepeatBold => "M20,128A76.08,76.08,0,0,1,96,52h99l-3.52-3.51a12,12,0,1,1,17-17l24,24a12,12,0,0,1,0,17l-24,24a12,12,0,0,1-17-17L195,76H96a52.06,52.06,0,0,0-52,52,12,12,0,0,1-24,0Zm204-12a12,12,0,0,0-12,12,52.06,52.06,0,0,1-52,52H61l3.52-3.51a12,12,0,1,0-17-17l-24,24a12,12,0,0,0,0,17l24,24a12,12,0,1,0,17-17L61,204h99a76.08,76.08,0,0,0,76-76A12,12,0,0,0,224,116Z",
            Icon::RepeatOnceBold => "M20,128A76.08,76.08,0,0,1,96,52h99l-3.52-3.51a12,12,0,1,1,17-17l24,24a12,12,0,0,1,0,17l-24,24a12,12,0,0,1-17-17L195,76H96a52.06,52.06,0,0,0-52,52,12,12,0,0,1-24,0Zm204-12a12,12,0,0,0-12,12,52.06,52.06,0,0,1-52,52H61l3.52-3.51a12,12,0,1,0-17-17l-24,24a12,12,0,0,0,0,17l24,24a12,12,0,1,0,17-17L61,204h99a76.08,76.08,0,0,0,76-76A12,12,0,0,0,224,116Zm-88,48a12,12,0,0,0,12-12V104a12,12,0,0,0-17.36-10.74l-16,8a12,12,0,0,0,9.36,22V152A12,12,0,0,0,136,164Z",
            Icon::SpeakerHifiFill => "M152,160a24,24,0,1,1-24-24A24,24,0,0,1,152,160ZM208,40V216a16,16,0,0,1-16,16H64a16,16,0,0,1-16-16V40A16,16,0,0,1,64,24H192A16,16,0,0,1,208,40ZM116,68a12,12,0,1,0,12-12A12,12,0,0,0,116,68Zm52,92a40,40,0,1,0-40,40A40,40,0,0,0,168,160Z",
            Icon::MonitorFill => "M48,40H208a24,24,0,0,1,24,24V176a24,24,0,0,1-24,24H48a24,24,0,0,1-24-24V64A24,24,0,0,1,48,40ZM160,216H96a8,8,0,0,0,0,16h64a8,8,0,0,0,0-16Z",
            Icon::BluetoothFill => "M192,176a8,8,0,0,1-3.2,6.4l-64,48A8,8,0,0,1,120,232a8,8,0,0,1-8-8V144L60.8,182.4a8,8,0,0,1-9.6-12.8L106.67,128,51.2,86.4a8,8,0,0,1,9.6-12.8L112,112V32a8,8,0,0,1,12.8-6.4l64,48a8,8,0,0,1,0,12.8L133.33,128l55.47,41.6A8,8,0,0,1,192,176Z",
            Icon::TelevisionSimpleBold => "M216,60H157l27.52-27.52a12,12,0,0,0-17-17L128,55,88.49,15.51a12,12,0,0,0-17,17L99,60H40A20,20,0,0,0,20,80V200a20,20,0,0,0,20,20H216a20,20,0,0,0,20-20V80A20,20,0,0,0,216,60Zm-4,136H44V84H212Z",
            Icon::CheckBold => "M232.49,80.49l-128,128a12,12,0,0,1-17,0l-56-56a12,12,0,1,1,17-17L96,183,215.51,63.51a12,12,0,0,1,17,17Z",
            Icon::HeadphonesFill => "M232,136v56a24,24,0,0,1-24,24H192a24,24,0,0,1-24-24V152a24,24,0,0,1,24-24h23.65a87.71,87.71,0,0,0-87-80H128a88,88,0,0,0-87.64,80H64a24,24,0,0,1,24,24v40a24,24,0,0,1-24,24H48a24,24,0,0,1-24-24V136A104.11,104.11,0,0,1,201.89,62.66,103.41,103.41,0,0,1,232,136Z",
            Icon::SpeakerSlashFill => "M53.92,34.62A8,8,0,1,0,42.08,45.38L73.55,80H32A16,16,0,0,0,16,96v64a16,16,0,0,0,16,16H77.25l69.84,54.31A8,8,0,0,0,160,224V175.09l42.08,46.29a8,8,0,1,0,11.84-10.76ZM32,96H72v64H32Zm154,47.87a24,24,0,0,0,0-31.72,8,8,0,1,1,12-10.57,40,40,0,0,1,0,52.88,8,8,0,0,1-12-10.59ZM106.23,68.38a8,8,0,0,1,1-11.7l39.85-31A8,8,0,0,1,160,32v74.83a8,8,0,0,1-13.92,5.38ZM248,128a79.9,79.9,0,0,1-20.37,53.34,8,8,0,0,1-11.92-10.67,64,64,0,0,0,0-85.33,8,8,0,1,1,11.92-10.67A79.83,79.83,0,0,1,248,128Z",
            Icon::SpeakerSlashBold => "M56.88,31.93A12,12,0,1,0,39.12,48.07L64.51,76H32A20,20,0,0,0,12,96v64a20,20,0,0,0,20,20H75.88l68.75,53.47A12,12,0,0,0,164,224V185.44l35.12,38.63a12,12,0,0,0,17.76-16.14ZM36,100H68v56H36Zm104,99.46L92,162.13V106.24L140,159Zm-31-134a12,12,0,0,1,2.11-16.84l33.51-26.07A12,12,0,0,1,164,32V94.94a12,12,0,0,1-24,0V56.54l-14.15,11A12,12,0,0,1,109,65.44Zm74,49.35a12,12,0,0,1,18-15.85,44,44,0,0,1,5.55,50.21,12,12,0,0,1-21-11.55A19.67,19.67,0,0,0,188,128,20,20,0,0,0,183,114.79ZM252,128a84.18,84.18,0,0,1-19.11,53.35,12,12,0,1,1-18.53-15.25A60,60,0,0,0,212.73,88a12,12,0,1,1,17.88-16A83.87,83.87,0,0,1,252,128Z",
            Icon::SpeakerNoneFill => "M155.51,24.81a8,8,0,0,0-8.42.88L77.25,80H32A16,16,0,0,0,16,96v64a16,16,0,0,0,16,16H77.25l69.84,54.31A8,8,0,0,0,160,224V32A8,8,0,0,0,155.51,24.81ZM32,96H72v64H32Z",
            Icon::SpeakerLowFill => "M208,128a39.93,39.93,0,0,1-10,26.46,8,8,0,0,1-12-10.58,24,24,0,0,0,0-31.72,8,8,0,0,1,12-10.58A40,40,0,0,1,208,128ZM160,32V224a8,8,0,0,1-12.91,6.31L77.25,176H32a16,16,0,0,1-16-16V96A16,16,0,0,1,32,80H77.25l69.84-54.31A8,8,0,0,1,160,32ZM72,96H32v64H72Z",
            Icon::SpeakerHighFill => "M155.51,24.81a8,8,0,0,0-8.42.88L77.25,80H32A16,16,0,0,0,16,96v64a16,16,0,0,0,16,16H77.25l69.84,54.31A8,8,0,0,0,160,224V32A8,8,0,0,0,155.51,24.81ZM72,160H32V96H72Zm126-58.44a40,40,0,0,1,0,52.88,8,8,0,0,1-12-10.58,24,24,0,0,0,0-31.72,8,8,0,0,1,12-10.58ZM248,128a79.9,79.9,0,0,1-20.37,53.34,8,8,0,0,1-11.92-10.67,64,64,0,0,0,0-85.33,8,8,0,1,1,11.92-10.67A79.83,79.83,0,0,1,248,128Z",
            Icon::SunFill => "M120,40V16a8,8,0,0,1,16,0V40a8,8,0,0,1-16,0Zm8,24a64,64,0,1,0,64,64A64.07,64.07,0,0,0,128,64ZM58.34,69.66A8,8,0,0,0,69.66,58.34l-16-16A8,8,0,0,0,42.34,53.66Zm0,116.68-16,16a8,8,0,0,0,11.32,11.32l16-16a8,8,0,0,0-11.32-11.32ZM192,72a8,8,0,0,0,5.66-2.34l16-16a8,8,0,0,0-11.32-11.32l-16,16A8,8,0,0,0,192,72Zm5.66,114.34a8,8,0,0,0-11.32,11.32l16,16a8,8,0,0,0,11.32-11.32ZM48,128a8,8,0,0,0-8-8H16a8,8,0,0,0,0,16H40A8,8,0,0,0,48,128Zm80,80a8,8,0,0,0-8,8v24a8,8,0,0,0,16,0V216A8,8,0,0,0,128,208Zm112-88H216a8,8,0,0,0,0,16h24a8,8,0,0,0,0-16Z",
            Icon::SunDimFill => "M120,40V32a8,8,0,0,1,16,0v8a8,8,0,0,1-16,0Zm8,24a64,64,0,1,0,64,64A64.07,64.07,0,0,0,128,64ZM58.34,69.66A8,8,0,0,0,69.66,58.34l-8-8A8,8,0,0,0,50.34,61.66Zm0,116.68-8,8a8,8,0,0,0,11.32,11.32l8-8a8,8,0,0,0-11.32-11.32ZM192,72a8,8,0,0,0,5.66-2.34l8-8a8,8,0,0,0-11.32-11.32l-8,8A8,8,0,0,0,192,72Zm5.66,114.34a8,8,0,0,0-11.32,11.32l8,8a8,8,0,0,0,11.32-11.32ZM40,120H32a8,8,0,0,0,0,16h8a8,8,0,0,0,0-16Zm88,88a8,8,0,0,0-8,8v8a8,8,0,0,0,16,0v-8A8,8,0,0,0,128,208Zm96-88h-8a8,8,0,0,0,0,16h8a8,8,0,0,0,0-16Z",
            Icon::ArrowFatLineUpFill => "M184,216a8,8,0,0,1-8,8H80a8,8,0,0,1,0-16h96A8,8,0,0,1,184,216Zm45.66-101.66-96-96a8,8,0,0,0-11.32,0l-96,96A8,8,0,0,0,32,128H72v56a8,8,0,0,0,8,8h96a8,8,0,0,0,8-8V128h40a8,8,0,0,0,5.66-13.66Z",
            Icon::ArrowFatLineUpBold => "M232.48,111.51l-96-96a12,12,0,0,0-17,0l-96,96A12,12,0,0,0,32,132H68v44a12,12,0,0,0,12,12h96a12,12,0,0,0,12-12V132h36a12,12,0,0,0,8.48-20.49ZM176,108a12,12,0,0,0-12,12v44H92V120a12,12,0,0,0-12-12H61l67-67,67,67Zm12,108a12,12,0,0,1-12,12H80a12,12,0,0,1,0-24h96A12,12,0,0,1,188,216Z",
            Icon::UsbBold => "M251.2,118.4l-48-36A12,12,0,0,0,184,92v24H76V76h26.06a36,36,0,1,0,0-24H72A20,20,0,0,0,52,72v44H12a12,12,0,0,0,0,24H52v44a20,20,0,0,0,20,20h28v4a20,20,0,0,0,20,20h32a20,20,0,0,0,20-20V176a20,20,0,0,0-20-20H120a20,20,0,0,0-20,20v4H76V140H184v24a12,12,0,0,0,19.2,9.6l48-36a12,12,0,0,0,0-19.2ZM136,52a12,12,0,1,1-12,12A12,12,0,0,1,136,52ZM124,180h24v24H124Zm84-40V116l16,12Z",
            Icon::PlugsBold => "M137,168l11.52-11.51a12,12,0,0,0-17-17L120,151l-15-15,11.52-11.51a12,12,0,0,0-17-17L88,119,72.49,103.51a12,12,0,0,0-17,17L59,124,38.54,144.49a36,36,0,0,0,0,50.91l2.55,2.54L15.51,223.51a12,12,0,0,0,17,17l25.57-25.58,2.54,2.55a36.06,36.06,0,0,0,50.91,0L132,197l3.51,3.52a12,12,0,0,0,17-17ZM94.54,200.49a12,12,0,0,1-17,0L55.51,178.43a12,12,0,0,1,0-17L76,141l39,39Zm146-185a12,12,0,0,0-17,0L197.94,41.09l-2.54-2.55a36.05,36.05,0,0,0-50.91,0L124,59l-3.51-3.52a12,12,0,0,0-17,17l80,80a12,12,0,0,0,17-17L197,132l20.49-20.49a36,36,0,0,0,0-50.91l-2.55-2.54,25.58-25.57A12,12,0,0,0,240.49,15.51Zm-40,79L180,115,141,76l20.49-20.49a12,12,0,0,1,17,0l22.06,22.06a12,12,0,0,1,0,17Z",
            Icon::BatteryChargingBold => "M196,52H28A28,28,0,0,0,0,80v96a28,28,0,0,0,28,28H196a28,28,0,0,0,28-28V80A28,28,0,0,0,196,52Zm4,124a4,4,0,0,1-4,4H28a4,4,0,0,1-4-4V80a4,4,0,0,1,4-4H196a4,4,0,0,1,4,4Zm56-72v48a12,12,0,0,1-24,0V104a12,12,0,0,1,24,0ZM142.38,122a12,12,0,0,1,0,12l-16,28a12,12,0,1,1-20.84-11.9L111.32,140H100a12,12,0,0,1-10.42-18l16-28A12,12,0,0,1,126.42,106l-5.74,10H132A12,12,0,0,1,142.38,122Z",
            Icon::BatteryLowBold => "M196,52H28A28,28,0,0,0,0,80v96a28,28,0,0,0,28,28H196a28,28,0,0,0,28-28V80A28,28,0,0,0,196,52Zm4,124a4,4,0,0,1-4,4H28a4,4,0,0,1-4-4V80a4,4,0,0,1,4-4H196a4,4,0,0,1,4,4ZM64,104v48a12,12,0,0,1-24,0V104a12,12,0,0,1,24,0Zm192,0v48a12,12,0,0,1-24,0V104a12,12,0,0,1,24,0Z",
            Icon::BatteryFullBold => "M196,52H28A28,28,0,0,0,0,80v96a28,28,0,0,0,28,28H196a28,28,0,0,0,28-28V80A28,28,0,0,0,196,52Zm4,124a4,4,0,0,1-4,4H28a4,4,0,0,1-4-4V80a4,4,0,0,1,4-4H196a4,4,0,0,1,4,4Zm-16-72v48a12,12,0,0,1-24,0V104a12,12,0,0,1,24,0Zm-40,0v48a12,12,0,0,1-24,0V104a12,12,0,0,1,24,0Zm-40,0v48a12,12,0,0,1-24,0V104a12,12,0,0,1,24,0Zm-40,0v48a12,12,0,0,1-24,0V104a12,12,0,0,1,24,0Zm192,0v48a12,12,0,0,1-24,0V104a12,12,0,0,1,24,0Z",
            Icon::BatteryEmptyBold => "M196,52H28A28,28,0,0,0,0,80v96a28,28,0,0,0,28,28H196a28,28,0,0,0,28-28V80A28,28,0,0,0,196,52Zm4,124a4,4,0,0,1-4,4H28a4,4,0,0,1-4-4V80a4,4,0,0,1,4-4H196a4,4,0,0,1,4,4Zm56-72v48a12,12,0,0,1-24,0V104a12,12,0,0,1,24,0Z",
            Icon::LightningFill => "M213.85,125.46l-112,120a8,8,0,0,1-13.69-7l14.66-73.33L45.19,143.49a8,8,0,0,1-3-13l112-120a8,8,0,0,1,13.69,7L153.18,90.9l57.63,21.61a8,8,0,0,1,3,12.95Z",
            Icon::CheckCircleFill => "M128,24A104,104,0,1,0,232,128,104.11,104.11,0,0,0,128,24Zm45.66,85.66-56,56a8,8,0,0,1-11.32,0l-24-24a8,8,0,0,1,11.32-11.32L112,148.69l50.34-50.35a8,8,0,0,1,11.32,11.32Z",
            Icon::XCircleFill => "M128,24A104,104,0,1,0,232,128,104.11,104.11,0,0,0,128,24Zm37.66,130.34a8,8,0,0,1-11.32,11.32L128,139.31l-26.34,26.35a8,8,0,0,1-11.32-11.32L116.69,128,90.34,101.66a8,8,0,0,1,11.32-11.32L128,116.69l26.34-26.35a8,8,0,0,1,11.32,11.32L139.31,128Z",
            Icon::WarningCircleFill => "M128,24A104,104,0,1,0,232,128,104.11,104.11,0,0,0,128,24Zm-8,56a8,8,0,0,1,16,0v56a8,8,0,0,1-16,0Zm8,104a12,12,0,1,1,12-12A12,12,0,0,1,128,184Z",
            Icon::WarningFill => "M236.8,188.09,149.35,36.22h0a24.76,24.76,0,0,0-42.7,0L19.2,188.09a23.51,23.51,0,0,0,0,23.72A24.35,24.35,0,0,0,40.55,224h174.9a24.35,24.35,0,0,0,21.33-12.19A23.51,23.51,0,0,0,236.8,188.09ZM120,104a8,8,0,0,1,16,0v40a8,8,0,0,1-16,0Zm8,88a12,12,0,1,1,12-12A12,12,0,0,1,128,192Z",
            Icon::DotsThreeBold => "M144,128a16,16,0,1,1-16-16A16,16,0,0,1,144,128ZM60,112a16,16,0,1,0,16,16A16,16,0,0,0,60,112Zm136,0a16,16,0,1,0,16,16A16,16,0,0,0,196,112Z",
            Icon::TerminalWindowBold => "M72.5,150.63,100.79,128,72.5,105.37a12,12,0,1,1,15-18.74l40,32a12,12,0,0,1,0,18.74l-40,32a12,12,0,0,1-15-18.74ZM144,172h32a12,12,0,0,0,0-24H144a12,12,0,0,0,0,24ZM236,56V200a20,20,0,0,1-20,20H40a20,20,0,0,1-20-20V56A20,20,0,0,1,40,36H216A20,20,0,0,1,236,56Zm-24,4H44V196H212Z",
            Icon::TerminalWindowFill => "M216,40H40A16,16,0,0,0,24,56V200a16,16,0,0,0,16,16H216a16,16,0,0,0,16-16V56A16,16,0,0,0,216,40Zm-91,94.25-40,32a8,8,0,1,1-10-12.5L107.19,128,75,102.25a8,8,0,1,1,10-12.5l40,32a8,8,0,0,1,0,12.5ZM176,168H136a8,8,0,0,1,0-16h40a8,8,0,0,1,0,16Z",
            Icon::FileTextBold => "M216.49,79.52l-56-56A12,12,0,0,0,152,20H56A20,20,0,0,0,36,40V216a20,20,0,0,0,20,20H200a20,20,0,0,0,20-20V88A12,12,0,0,0,216.49,79.52ZM160,57l23,23H160ZM60,212V44h76V92a12,12,0,0,0,12,12h48V212Zm112-80a12,12,0,0,1-12,12H96a12,12,0,0,1,0-24h64A12,12,0,0,1,172,132Zm0,40a12,12,0,0,1-12,12H96a12,12,0,0,1,0-24h64A12,12,0,0,1,172,172Z",
            Icon::TimerBold => "M128,44a96,96,0,1,0,96,96A96.11,96.11,0,0,0,128,44Zm0,168a72,72,0,1,1,72-72A72.08,72.08,0,0,1,128,212ZM164.49,99.51a12,12,0,0,1,0,17l-28,28a12,12,0,0,1-17-17l28-28A12,12,0,0,1,164.49,99.51ZM92,16A12,12,0,0,1,104,4h48a12,12,0,0,1,0,24H104A12,12,0,0,1,92,16Z",
            Icon::TrayBold => "M208,28H48A20,20,0,0,0,28,48V208a20,20,0,0,0,20,20H208a20,20,0,0,0,20-20V48A20,20,0,0,0,208,28Zm-4,24v92H179.31a19.86,19.86,0,0,0-14.14,5.86L147,168H109L90.83,149.86A19.86,19.86,0,0,0,76.69,144H52V52ZM52,204V168H75l18.14,18.14A19.86,19.86,0,0,0,107.31,192h41.38a19.86,19.86,0,0,0,14.14-5.86L181,168h23v36Z",
            Icon::CpuBold => "M152,92H104a12,12,0,0,0-12,12v48a12,12,0,0,0,12,12h48a12,12,0,0,0,12-12V104A12,12,0,0,0,152,92Zm-12,48H116V116h24Zm92,0H220V116h12a12,12,0,0,0,0-24H220V56a20,20,0,0,0-20-20H164V24a12,12,0,0,0-24,0V36H116V24a12,12,0,0,0-24,0V36H56A20,20,0,0,0,36,56V92H24a12,12,0,0,0,0,24H36v24H24a12,12,0,0,0,0,24H36v36a20,20,0,0,0,20,20H92v12a12,12,0,0,0,24,0V220h24v12a12,12,0,0,0,24,0V220h36a20,20,0,0,0,20-20V164h12a12,12,0,0,0,0-24Zm-36,56H60V60H196Z",
            Icon::GearSixFill => "M237.94,107.21a8,8,0,0,0-3.89-5.4l-29.83-17-.12-33.62a8,8,0,0,0-2.83-6.08,111.91,111.91,0,0,0-36.72-20.67,8,8,0,0,0-6.46.59L128,41.85,97.88,25a8,8,0,0,0-6.47-.6A111.92,111.92,0,0,0,54.73,45.15a8,8,0,0,0-2.83,6.07l-.15,33.65-29.83,17a8,8,0,0,0-3.89,5.4,106.47,106.47,0,0,0,0,41.56,8,8,0,0,0,3.89,5.4l29.83,17,.12,33.63a8,8,0,0,0,2.83,6.08,111.91,111.91,0,0,0,36.72,20.67,8,8,0,0,0,6.46-.59L128,214.15,158.12,231a7.91,7.91,0,0,0,3.9,1,8.09,8.09,0,0,0,2.57-.42,112.1,112.1,0,0,0,36.68-20.73,8,8,0,0,0,2.83-6.07l.15-33.65,29.83-17a8,8,0,0,0,3.89-5.4A106.47,106.47,0,0,0,237.94,107.21ZM128,168a40,40,0,1,1,40-40A40,40,0,0,1,128,168Z",
            Icon::PushPinBold => "M238.15,78.54,177.46,17.86a20,20,0,0,0-28.3,0L97.2,70c-12.43-3.33-36.68-5.72-61.74,14.5a20,20,0,0,0-1.6,29.73l45.46,45.47-39.8,39.8a12,12,0,0,0,17,17l39.8-39.81,45.47,45.46A20,20,0,0,0,155.91,228c.46,0,.93,0,1.4-.05A20,20,0,0,0,171.87,220c4.69-6.23,11-16.13,14.44-28s3.45-22.88.16-33.4l51.7-51.87A20,20,0,0,0,238.15,78.54Zm-74.26,68.79a12,12,0,0,0-2.23,13.84c3.43,6.86,6.9,21-6.28,40.65L54.08,100.53c21.09-14.59,39.53-6.64,41-6a11.67,11.67,0,0,0,13.81-2.29l54.43-54.61,55,55Z",
            Icon::PushPinFill => "M235.33,104l-53.47,53.65c4.56,12.67,6.45,33.89-13.19,60A15.93,15.93,0,0,1,157,224c-.38,0-.75,0-1.13,0a16,16,0,0,1-11.32-4.69L96.29,171,53.66,213.66a8,8,0,0,1-11.32-11.32L85,159.71l-48.3-48.3A16,16,0,0,1,38,87.63c25.42-20.51,49.75-16.48,60.4-13.14L152,20.7a16,16,0,0,1,22.63,0l60.69,60.68A16,16,0,0,1,235.33,104Z",
            Icon::BellFill => "M221.8,175.94C216.25,166.38,208,139.33,208,104a80,80,0,1,0-160,0c0,35.34-8.26,62.38-13.81,71.94A16,16,0,0,0,48,200H88.81a40,40,0,0,0,78.38,0H208a16,16,0,0,0,13.8-24.06ZM128,216a24,24,0,0,1-22.62-16h45.24A24,24,0,0,1,128,216Z",
            Icon::CalendarBlankBold => "M208,28H188V24a12,12,0,0,0-24,0v4H92V24a12,12,0,0,0-24,0v4H48A20,20,0,0,0,28,48V208a20,20,0,0,0,20,20H208a20,20,0,0,0,20-20V48A20,20,0,0,0,208,28ZM68,52a12,12,0,0,0,24,0h72a12,12,0,0,0,24,0h16V76H52V52ZM52,204V100H204V204Z",
            Icon::VideoCameraFill => "M192,72V184a16,16,0,0,1-16,16H32a16,16,0,0,1-16-16V72A16,16,0,0,1,32,56H176A16,16,0,0,1,192,72Zm58,.25a8.23,8.23,0,0,0-6.63,1.22L209.78,95.86A4,4,0,0,0,208,99.19v57.62a4,4,0,0,0,1.78,3.33l33.78,22.52a8,8,0,0,0,8.58.19,8.33,8.33,0,0,0,3.86-7.17V80A8,8,0,0,0,250,72.25Z",
            Icon::SparkleFill => "M208,144a15.78,15.78,0,0,1-10.42,14.94l-51.65,19-19,51.61a15.92,15.92,0,0,1-29.88,0L78,178l-51.62-19a15.92,15.92,0,0,1,0-29.88l51.65-19,19-51.61a15.92,15.92,0,0,1,29.88,0l19,51.65,51.61,19A15.78,15.78,0,0,1,208,144ZM152,48h16V64a8,8,0,0,0,16,0V48h16a8,8,0,0,0,0-16H184V16a8,8,0,0,0-16,0V32H152a8,8,0,0,0,0,16Zm88,32h-8V72a8,8,0,0,0-16,0v8h-8a8,8,0,0,0,0,16h8v8a8,8,0,0,0,16,0V96h8a8,8,0,0,0,0-16Z",
            Icon::CodeBold => "M71.68,97.22,34.74,128l36.94,30.78a12,12,0,1,1-15.36,18.44l-48-40a12,12,0,0,1,0-18.44l48-40A12,12,0,0,1,71.68,97.22Zm176,21.56-48-40a12,12,0,1,0-15.36,18.44L221.26,128l-36.94,30.78a12,12,0,1,0,15.36,18.44l48-40a12,12,0,0,0,0-18.44ZM164.1,28.72a12,12,0,0,0-15.38,7.18l-64,176a12,12,0,0,0,7.18,15.37A11.79,11.79,0,0,0,96,228a12,12,0,0,0,11.28-7.9l64-176A12,12,0,0,0,164.1,28.72Z",
            Icon::HammerFill => "M251.34,112,183.88,44.08a96.1,96.1,0,0,0-135.77,0l-.09.09L34.25,58.4A8,8,0,0,0,45.74,69.53L59.47,55.35a79.92,79.92,0,0,1,18.71-13.9L124.68,88l-96,96a16,16,0,0,0,0,22.63l20.69,20.69a16,16,0,0,0,22.63,0l96-96,32,32a16,16,0,0,0,22.63,0l28.69-28.69A16,16,0,0,0,251.34,112Zm-89,2.33L140,136.67,119.31,116l22.35-22.35a8,8,0,0,0,0-11.32L94.32,35a80,80,0,0,1,78.23,20.41l44.22,44.51L188,128.66l-14.34-14.34A8,8,0,0,0,162.34,114.32Zm49,37.66-12-12L228,111.25l12,12Z",
            Icon::InfoBold => "M108,84a16,16,0,1,1,16,16A16,16,0,0,1,108,84Zm128,44A108,108,0,1,1,128,20,108.12,108.12,0,0,1,236,128Zm-24,0a84,84,0,1,0-84,84A84.09,84.09,0,0,0,212,128Zm-72,36.68V132a20,20,0,0,0-20-20,12,12,0,0,0-4,23.32V168a20,20,0,0,0,20,20,12,12,0,0,0,4-23.32Z",
            Icon::XBold => "M208.49,191.51a12,12,0,0,1-17,17L128,145,64.49,208.49a12,12,0,0,1-17-17L111,128,47.51,64.49a12,12,0,0,1,17-17L128,111l63.51-63.52a12,12,0,0,1,17,17L145,128Z",
            Icon::ArrowCircleDownBold => "M128,20A108,108,0,1,0,236,128,108.12,108.12,0,0,0,128,20Zm0,192a84,84,0,1,1,84-84A84.09,84.09,0,0,1,128,212Zm40.49-84.49a12,12,0,0,1,0,17l-32,32a12,12,0,0,1-17,0l-32-32a12,12,0,1,1,17-17L116,139V88a12,12,0,0,1,24,0v51l11.51-11.52A12,12,0,0,1,168.49,127.51Z",
            Icon::MicrophoneFill => "M80,128V64a48,48,0,0,1,96,0v64a48,48,0,0,1-96,0Zm128,0a8,8,0,0,0-16,0,64,64,0,0,1-128,0,8,8,0,0,0-16,0,80.11,80.11,0,0,0,72,79.6V232a8,8,0,0,0,16,0V207.6A80.11,80.11,0,0,0,208,128Z",
            Icon::MicrophoneSlashFill => "M213.38,221.92a8,8,0,0,1-11.3-.54l-26.46-29.1A79.74,79.74,0,0,1,136,207.59V232a8,8,0,0,1-16,0V207.6A80.11,80.11,0,0,1,48,128a8,8,0,0,1,16,0,64,64,0,0,0,100.79,52.36l-10.88-12A48,48,0,0,1,80,128V87.09L42.08,45.38A8,8,0,1,1,53.92,34.62l160,176A8,8,0,0,1,213.38,221.92Zm-51.3-92.11A8,8,0,0,0,176,124.43V64A48,48,0,0,0,87.16,38.78,8,8,0,0,0,88,48.37Zm30.1,31.83a8,8,0,0,0,10.36-4.55A79.62,79.62,0,0,0,208,128a8,8,0,0,0-16,0,63.71,63.71,0,0,1-4.36,23.27A8,8,0,0,0,192.18,161.64Z",
            Icon::GlobeBold => "M128,20A108,108,0,1,0,236,128,108.12,108.12,0,0,0,128,20ZM107.07,172h41.86A115.75,115.75,0,0,1,128,209.85,115.75,115.75,0,0,1,107.07,172Zm-5.66-24a142.55,142.55,0,0,1,0-40h53.18a142.55,142.55,0,0,1,0,40ZM44,128a83.49,83.49,0,0,1,2.43-20H77.22a164.54,164.54,0,0,0,0,40H46.43A83.49,83.49,0,0,1,44,128ZM148.93,84H107.07A115.75,115.75,0,0,1,128,46.15,115.75,115.75,0,0,1,148.93,84Zm29.85,24h30.79a83.52,83.52,0,0,1,0,40H178.78a164.54,164.54,0,0,0,0-40Zm20.74-24H174a148.59,148.59,0,0,0-13.95-33.63A84.5,84.5,0,0,1,199.52,84ZM96,50.37A148.59,148.59,0,0,0,82,84H56.48A84.5,84.5,0,0,1,96,50.37ZM56.48,172H82a148.59,148.59,0,0,0,14,33.63A84.5,84.5,0,0,1,56.48,172Zm103.57,33.63A148.59,148.59,0,0,0,174,172h25.52A84.5,84.5,0,0,1,160.05,205.63Z",
            Icon::WifiSlashBold => "M216.88,207.93a12,12,0,1,1-17.76,16.14L147.78,167.6a56.06,56.06,0,0,0-52.71,7.1,12,12,0,0,1-14.14-19.4,79.35,79.35,0,0,1,41.92-15.12L103.51,118.9a104.18,104.18,0,0,0-40.06,19.55,12,12,0,0,1-14.9-18.81A128.46,128.46,0,0,1,85.61,99.21l-17.31-19a151.14,151.14,0,0,0-36.68,22.28A12,12,0,1,1,16.39,83.91a175.52,175.52,0,0,1,35-22.38L39.12,48.07A12,12,0,1,1,56.88,31.93ZM128,188a16,16,0,1,0,16,16A16,16,0,0,0,128,188Zm64.55-49.55a12,12,0,0,0,14.9-18.81A127.27,127.27,0,0,0,170,99.05a12,12,0,0,0-7.87,22.67A103.62,103.62,0,0,1,192.55,138.45Zm47.06-54.54A176.33,176.33,0,0,0,128,44c-3.94,0-7.93.13-11.86.39a12,12,0,1,0,1.59,24c3.4-.23,6.86-.34,10.27-.34a152.24,152.24,0,0,1,96.38,34.46,12,12,0,1,0,15.23-18.55Z",
            Icon::CoffeeFill => "M208,80H32a8,8,0,0,0-8,8v48a96.3,96.3,0,0,0,32.54,72H32a8,8,0,0,0,0,16H208a8,8,0,0,0,0-16H183.46a96.59,96.59,0,0,0,27-40.09A40,40,0,0,0,248,128v-8A40,40,0,0,0,208,80Zm24,48a24,24,0,0,1-17.2,23,95.78,95.78,0,0,0,1.2-15V97.38A24,24,0,0,1,232,120ZM112,56V24a8,8,0,0,1,16,0V56a8,8,0,0,1-16,0Zm32,0V24a8,8,0,0,1,16,0V56a8,8,0,0,1-16,0ZM80,56V24a8,8,0,0,1,16,0V56a8,8,0,0,1-16,0Z",
            Icon::CopyBold => "M216,28H88A12,12,0,0,0,76,40V76H40A12,12,0,0,0,28,88V216a12,12,0,0,0,12,12H168a12,12,0,0,0,12-12V180h36a12,12,0,0,0,12-12V40A12,12,0,0,0,216,28ZM156,204H52V100H156Zm48-48H180V88a12,12,0,0,0-12-12H100V52H204Z",
            Icon::FolderBold => "M216,68H133.39l-26-29.29a20,20,0,0,0-15-6.71H40A20,20,0,0,0,20,52V200.62A19.41,19.41,0,0,0,39.38,220H216.89A19.13,19.13,0,0,0,236,200.89V88A20,20,0,0,0,216,68ZM44,56H90.61l10.67,12H44ZM212,196H44V92H212Z",
            Icon::GaugeBold => "M209.88,77.83A115.19,115.19,0,0,0,128,44h-.41C63.85,44.22,12,96.76,12,161.13V184a20,20,0,0,0,20,20H224a20,20,0,0,0,20-20V160A115.25,115.25,0,0,0,209.88,77.83ZM220,180H127.32l46.44-65A12,12,0,1,0,154.24,101L97.82,180H36V161.13c0-1.72,0-3.43.14-5.13H56a12,12,0,0,0,0-24H40.62c10.91-33.39,40-58.52,75.38-63.21V88a12,12,0,0,0,24,0V68.8A92,92,0,0,1,215.66,132H200a12,12,0,0,0,0,24h19.9c.06,1.33.1,2.66.1,4Z",
            Icon::ArrowCounterClockwiseBold => "M228,128a100,100,0,0,1-98.66,100H128a99.39,99.39,0,0,1-68.62-27.29,12,12,0,0,1,16.48-17.45,76,76,0,1,0-1.57-109c-.13.13-.25.25-.39.37L54.89,92H72a12,12,0,0,1,0,24H24a12,12,0,0,1-12-12V56a12,12,0,0,1,24,0V76.72L57.48,57.06A100,100,0,0,1,228,128Z",
            Icon::ArrowClockwiseBold => "M244,56v48a12,12,0,0,1-12,12H184a12,12,0,1,1,0-24H201.1l-19-17.38c-.13-.12-.26-.24-.38-.37A76,76,0,1,0,127,204h1a75.53,75.53,0,0,0,52.15-20.72,12,12,0,0,1,16.49,17.45A99.45,99.45,0,0,1,128,228h-1.37A100,100,0,1,1,198.51,57.06L220,76.72V56a12,12,0,0,1,24,0Z",
            Icon::ArrowUpRightBold => "M204,64V168a12,12,0,0,1-24,0V93L72.49,200.49a12,12,0,0,1-17-17L163,76H88a12,12,0,0,1,0-24H192A12,12,0,0,1,204,64Z",
            Icon::ArrowDownBold => "M208.49,152.49l-72,72a12,12,0,0,1-17,0l-72-72a12,12,0,0,1,17-17L116,187V40a12,12,0,0,1,24,0V187l51.51-51.52a12,12,0,0,1,17,17Z",
            Icon::DownloadSimpleBold => "M228,152v56a20,20,0,0,1-20,20H48a20,20,0,0,1-20-20V152a12,12,0,0,1,24,0v52H204V152a12,12,0,0,1,24,0Zm-108.49,8.49a12,12,0,0,0,17,0l40-40a12,12,0,0,0-17-17L140,123V40a12,12,0,0,0-24,0v83L96.49,103.51a12,12,0,0,0-17,17Z",
            Icon::ExportBold => "M220,112v96a20,20,0,0,1-20,20H56a20,20,0,0,1-20-20V112A20,20,0,0,1,56,92H80a12,12,0,0,1,0,24H60v88H196V116H176a12,12,0,0,1,0-24h24A20,20,0,0,1,220,112ZM96.49,72.49,116,53v83a12,12,0,0,0,24,0V53l19.51,19.52a12,12,0,1,0,17-17l-40-40a12,12,0,0,0-17,0l-40,40a12,12,0,1,0,17,17Z",
            Icon::MoonStarsFill => "M240,96a8,8,0,0,1-8,8H216v16a8,8,0,0,1-16,0V104H184a8,8,0,0,1,0-16h16V72a8,8,0,0,1,16,0V88h16A8,8,0,0,1,240,96ZM144,56h8v8a8,8,0,0,0,16,0V56h8a8,8,0,0,0,0-16h-8V32a8,8,0,0,0-16,0v8h-8a8,8,0,0,0,0,16Zm65.14,94.33A88.07,88.07,0,0,1,105.67,46.86a8,8,0,0,0-10.6-9.06A96,96,0,1,0,218.2,160.93a8,8,0,0,0-9.06-10.6Z",
            Icon::CloudFill => "M160.06,40A88.1,88.1,0,0,0,81.29,88.67h0A87.48,87.48,0,0,0,72,127.73,8.18,8.18,0,0,1,64.57,136,8,8,0,0,1,56,128a103.66,103.66,0,0,1,5.34-32.92,4,4,0,0,0-4.75-5.18A64.09,64.09,0,0,0,8,152c0,35.19,29.75,64,65,64H160a88.09,88.09,0,0,0,87.93-91.48C246.11,77.54,207.07,40,160.06,40Z",
            Icon::CloudSunFill => "M156,72a76.2,76.2,0,0,0-20.26,2.73,55.63,55.63,0,0,0-9.41-11.54l9.51-13.57a8,8,0,1,0-13.11-9.18L113.22,54A55.9,55.9,0,0,0,88,48c-.59,0-1.16,0-1.74,0L83.37,31.71a8,8,0,1,0-15.75,2.77L70.5,50.82A56.1,56.1,0,0,0,47.23,65.67L33.61,56.14a8,8,0,1,0-9.17,13.11L38,78.77A55.55,55.55,0,0,0,32,104c0,.57,0,1.15,0,1.72L15.71,108.6a8,8,0,0,0,1.38,15.88,8.24,8.24,0,0,0,1.39-.12l16.32-2.88a55.74,55.74,0,0,0,5.86,12.42A52,52,0,0,0,76,224h80a76,76,0,0,0,0-152ZM84.92,120.76a52.14,52.14,0,0,0-31,4.17,40,40,0,0,1,66.62-44.17A76.26,76.26,0,0,0,84.92,120.76Z",
            Icon::CloudMoonFill => "M164,72a76.35,76.35,0,0,0-12.36,1A71.93,71.93,0,0,0,96.17,9.83a8,8,0,0,0-9.59,9.58A56.45,56.45,0,0,1,88,32,56.06,56.06,0,0,1,32,88a56.45,56.45,0,0,1-12.59-1.42,8,8,0,0,0-9.59,9.59,72.22,72.22,0,0,0,32.29,45.06A52,52,0,0,0,84,224h80a76,76,0,0,0,0-152ZM29.37,104c.87,0,1.75,0,2.63,0a72.08,72.08,0,0,0,72-72c0-.89,0-1.78,0-2.67a55.64,55.64,0,0,1,32,48.05A76.4,76.4,0,0,0,93,120.78a52.38,52.38,0,0,0-9-.78,51.69,51.69,0,0,0-30,9.59A56.22,56.22,0,0,1,29.37,104Z",
            Icon::CloudRainFill => "M158.66,196.44l-32,48a8,8,0,1,1-13.32-8.88l32-48a8,8,0,0,1,13.32,8.88ZM231.87,87.55a76,76,0,0,0-151.78.73A8.18,8.18,0,0,1,72,96l-.6,0A8.14,8.14,0,0,1,64,87.39a92.48,92.48,0,0,1,2.33-16.51,4,4,0,0,0-5-4.78A52.09,52.09,0,0,0,24,116.36C24.2,145.07,48.12,168,76.84,168h36.21L89.34,203.56a8,8,0,0,0,13.32,8.88L132.28,168H156A76.08,76.08,0,0,0,231.87,87.55Z",
            Icon::CloudLightningFill => "M156,168H132.53l-14.4,24H144a8,8,0,0,1,6.86,12.12l-24,40a8,8,0,0,1-13.72-8.24L129.87,208H104a8,8,0,0,1-6.86-12.12L113.87,168h-37C48.12,168,24.2,145.07,24,116.36A52.09,52.09,0,0,1,61.35,66.1a4,4,0,0,1,5,4.78A92.48,92.48,0,0,0,64,87.39,8.14,8.14,0,0,0,71.41,96l.6,0a8.18,8.18,0,0,0,8.08-7.72A76,76,0,1,1,156,168Z",
            Icon::CloudSnowFill => "M88,196a12,12,0,1,1-12-12A12,12,0,0,1,88,196Zm28,4a12,12,0,1,0,12,12A12,12,0,0,0,116,200Zm48-16a12,12,0,1,0,12,12A12,12,0,0,0,164,184ZM68,224a12,12,0,1,0,12,12A12,12,0,0,0,68,224Zm88,0a12,12,0,1,0,12,12A12,12,0,0,0,156,224ZM231.87,87.55a76,76,0,0,0-151.78.73A8.18,8.18,0,0,1,72,96l-.6,0A8.14,8.14,0,0,1,64,87.39a92.48,92.48,0,0,1,2.33-16.51,4,4,0,0,0-5-4.78A52.09,52.09,0,0,0,24,116.36C24.2,145.07,48.12,168,76.84,168H156A76.08,76.08,0,0,0,231.87,87.55Z",
            Icon::CloudFogFill => "M168,224a8,8,0,0,1-8,8H104a8,8,0,0,1,0-16h56A8,8,0,0,1,168,224Zm-40-32a8,8,0,0,0-8-8H72a8,8,0,0,0,0,16h48A8,8,0,0,0,128,192Zm56-8H160a8,8,0,0,0,0,16h24a8,8,0,0,0,0-16Zm47.87-96.45a76,76,0,0,0-151.78.73A8.18,8.18,0,0,1,72,96l-.6,0A8.14,8.14,0,0,1,64,87.39a92.48,92.48,0,0,1,2.33-16.51,4,4,0,0,0-5-4.78A52.09,52.09,0,0,0,24,116.36C24.2,145.07,48.12,168,76.84,168H156A76.08,76.08,0,0,0,231.87,87.55Z",
        }
    }

    /// The token standing for the icon where a glyph name goes
    /// (`ph:play-fill`); each app's glyph lookup draws it as the path.
    pub fn token(self) -> String {
        format!("{TOKEN_PREFIX}{}", self.name())
    }

    pub fn from_token(token: &str) -> Option<Icon> {
        let name = token.strip_prefix(TOKEN_PREFIX)?;
        Icon::ALL.into_iter().find(|i| i.name() == name)
    }

    /// The icon for an SF Symbol name, or `None`: no Phosphor stand-in (an
    /// unknown name, or one of [`KEPT_SYSTEM`]).
    pub fn for_symbol(name: &str) -> Option<Icon> {
        use Icon::*;
        Some(match name {
            // Media.
            "music.note" => MusicNoteFill,
            "play.fill" => PlayFill,
            "pause.fill" => PauseFill,
            "forward.fill" => FastForwardFill,
            "backward.fill" => RewindFill,
            "shuffle" => ShuffleBold,
            "repeat" => RepeatBold,
            "repeat.1" => RepeatOnceBold,
            // Audio outputs, the picker's check, Bluetooth headphones.
            "hifispeaker.fill" => SpeakerHifiFill,
            "tv" => TelevisionSimpleBold,
            // Output picker: a display's speakers, a Bluetooth device of no
            // known kind (`AudioDeviceKind::symbol`).
            "display" => MonitorFill,
            "bluetooth" => BluetoothFill,
            "checkmark" => CheckBold,
            "headphones" => HeadphonesFill,
            // Volume / brightness HUD (`for_level` picks the volume's waves).
            "speaker.slash.fill" => SpeakerSlashFill,
            "speaker.slash" => SpeakerSlashBold,
            "speaker.wave.1.fill" => SpeakerLowFill,
            "speaker.wave.2.fill" | "speaker.wave.3.fill" => SpeakerHighFill,
            "sun.max.fill" => SunFill,
            "light.max" => SunDimFill,
            // Lock keys, USB devices, power.
            "capslock.fill" => ArrowFatLineUpFill,
            "capslock" => ArrowFatLineUpBold,
            "cable.connector" => UsbBold,
            "cable.connector.slash" => PlugsBold,
            "battery.100.bolt" | "battery.75.bolt" | "battery.100percent.bolt" => BatteryChargingBold,
            "battery.25" | "battery.25percent" => BatteryLowBold,
            "battery.100" | "battery.100percent" => BatteryFullBold,
            "battery.0percent" => BatteryEmptyBold,
            "bolt.fill" => LightningFill,
            // Status vocabulary (`crate::status`) and alerts.
            "checkmark.circle.fill" => CheckCircleFill,
            "xmark.circle.fill" => XCircleFill,
            "exclamationmark.circle.fill" => WarningCircleFill,
            "exclamationmark.triangle.fill" => WarningFill,
            "ellipsis" => DotsThreeBold,
            // Developer cards.
            "terminal" => TerminalWindowBold,
            "terminal.fill" => TerminalWindowFill,
            "doc.text" => FileTextBold,
            "arrow.up.forward" | "arrow.up.right" => ArrowUpRightBold,
            "globe" | "network" => GlobeBold,
            "chevron.left.forwardslash.chevron.right" => CodeBold,
            "hammer.fill" => HammerFill,
            // Tabs and chrome.
            "timer" => TimerBold,
            "tray.full.fill" | "tray.full" | "tray" => TrayBold,
            "cpu" => CpuBold,
            "gearshape" | "gearshape.fill" => GearSixFill,
            "pin" => PushPinBold,
            "pin.fill" => PushPinFill,
            "xmark" => XBold,
            "info.circle" => InfoBold,
            // Notifications, meetings, agents.
            "bell.fill" => BellFill,
            "calendar" => CalendarBlankBold,
            "video.fill" => VideoCameraFill,
            "sparkle" => SparkleFill,
            // Downloads, system notices, Keep Awake, the Shelf.
            "arrow.down.circle" => ArrowCircleDownBold,
            "arrow.down" => ArrowDownBold,
            "mic.fill" => MicrophoneFill,
            "mic.slash.fill" => MicrophoneSlashFill,
            "network.slash" | "wifi.slash" => WifiSlashBold,
            "cup.and.saucer.fill" => CoffeeFill,
            "doc.on.doc" => CopyBold,
            "folder" => FolderBold,
            "tray.and.arrow.down" => DownloadSimpleBold,
            "square.and.arrow.up" => ExportBold,
            // AI quota.
            "gauge.high" => GaugeBold,
            "arrow.counterclockwise" => ArrowCounterClockwiseBold,
            "arrow.clockwise" => ArrowClockwiseBold,
            // Weather (`dyn_core::weather`).
            "moon.stars.fill" => MoonStarsFill,
            "cloud.fill" => CloudFill,
            "cloud.sun.fill" => CloudSunFill,
            "cloud.moon.fill" => CloudMoonFill,
            "cloud.rain.fill" | "cloud.drizzle.fill" | "cloud.sun.rain.fill" | "cloud.moon.rain.fill" => CloudRainFill,
            "cloud.bolt.rain.fill" | "cloud.bolt.fill" => CloudLightningFill,
            "cloud.snow.fill" | "cloud.sleet.fill" | "cloud.hail.fill" => CloudSnowFill,
            "cloud.fog.fill" => CloudFogFill,
            _ => return None,
        })
    }

    /// The icon for an SF Symbol drawn with a variable value (the volume
    /// HUD's waves fill up to the level): Phosphor's speaker has no
    /// variable layers, so the level picks none / one / two waves.
    pub fn for_level(name: &str, value: f64) -> Option<Icon> {
        if name.starts_with("speaker.wave.") {
            return Some(match value {
                v if v <= 0.0 => Icon::SpeakerNoneFill,
                v if v < 0.5 => Icon::SpeakerLowFill,
                _ => Icon::SpeakerHighFill,
            });
        }
        // Brightness / keyboard backlight: SF Symbols fill the sun's rays up
        // to the level; Phosphor's sun has no variable layers, so the level
        // picks the dim sun below half and the full sun above.
        if name == "sun.max.fill" || name == "light.max" {
            return Some(if value < 0.5 { Icon::SunDimFill } else { Icon::SunFill });
        }
        Icon::for_symbol(name)
    }

    /// Optical size against the other icons at the same point size:
    /// Phosphor's skip arrows sit in a short, wide band of the box, where
    /// SF Symbols' `forward.fill` is drawn wider than its point size.
    pub const fn optical(self) -> f64 {
        match self {
            Icon::FastForwardFill | Icon::RewindFill => 1.3,
            _ => 1.0,
        }
    }

    /// The icon's segments in the 256 × 256 view box (y down).
    pub fn segments(self) -> Vec<Seg> {
        parse(self.path())
    }
}

/// Prefix of an icon's token (`ph:music-note-fill`).
pub const TOKEN_PREFIX: &str = "ph:";

#[cfg(test)]
mod tests {
    use super::*;
    use crate::brand::bounds;

    #[test]
    fn every_icon_parses_inside_its_view_box() {
        for i in Icon::ALL {
            let segs = i.segments();
            assert!(segs.len() > 4, "{i:?} parsed to {} segments", segs.len());
            assert!(matches!(segs[0], Seg::Move(..)), "{i:?} starts with a move");
            let (x0, y0, x1, y1) = bounds(&segs);
            assert!(x0 >= -0.5 && y0 >= -0.5 && x1 <= VIEW_BOX + 0.5 && y1 <= VIEW_BOX + 0.5, "{i:?} out of the box: {x0} {y0} {x1} {y1}");
            // Drawn big enough to read: at least half the box on one side.
            assert!((x1 - x0).max(y1 - y0) > VIEW_BOX / 2.0, "{i:?} too small");
        }
    }

    #[test]
    fn names_are_unique_and_tokens_round_trip() {
        let mut seen = std::collections::HashSet::new();
        for i in Icon::ALL {
            assert!(seen.insert(i.name()), "{} twice", i.name());
            assert_eq!(Icon::from_token(&i.token()), Some(i));
            let weighted = ["-fill", "-bold"].iter().any(|w| i.name().ends_with(w));
            assert!(weighted, "{}: pick fill or bold", i.name());
        }
        assert_eq!(Icon::from_token("ph:no-such-icon"), None);
        assert_eq!(Icon::from_token("play-fill"), None);
    }

    #[test]
    fn every_vendored_icon_is_reachable() {
        // A symbol name or the level pick reaches each one (no dead copies).
        let src = include_str!("phosphor.rs");
        let (_, rest) = src.split_once("pub fn for_symbol").expect("mapping");
        let (mapping, _) = rest.split_once("pub fn segments").expect("mapping end");
        for i in Icon::ALL {
            let variant = format!("{i:?}");
            assert!(mapping.contains(&format!("=> {variant}")) || mapping.contains(&format!("Icon::{variant}")), "{variant} is vendored but never mapped");
        }
    }

    #[test]
    fn symbols_map_by_use() {
        assert_eq!(Icon::for_symbol("play.fill"), Some(Icon::PlayFill));
        assert_eq!(Icon::for_symbol("pin"), Some(Icon::PushPinBold));
        assert_eq!(Icon::for_symbol("pin.fill"), Some(Icon::PushPinFill));
        assert_eq!(Icon::for_symbol(crate::dev::FINISHED_ICON), Some(Icon::TerminalWindowBold));
        assert_eq!(Icon::for_symbol(crate::dev::RUNNING_ICON), Some(Icon::TerminalWindowFill));
        assert_eq!(Icon::for_symbol(crate::dev::OPEN_HINT_ICON), Some(Icon::FileTextBold));
        assert_eq!(Icon::for_symbol(crate::dev::FOCUS_HINT_ICON), Some(Icon::ArrowUpRightBold));
        assert_eq!(Icon::for_symbol(crate::agent::FOOTNOTE_SYMBOL), Some(Icon::InfoBold));
        for s in crate::status::Status::ALL {
            assert!(Icon::for_symbol(s.symbol()).is_some(), "{s:?}");
        }
        for kept in KEPT_SYSTEM {
            assert_eq!(Icon::for_symbol(kept), None, "{kept}");
        }
        assert_eq!(Icon::for_symbol("no.such.symbol"), None);
    }

    #[test]
    fn volume_waves_follow_the_level() {
        assert_eq!(Icon::for_level("speaker.wave.3.fill", 0.0), Some(Icon::SpeakerNoneFill));
        assert_eq!(Icon::for_level("speaker.wave.3.fill", 0.2), Some(Icon::SpeakerLowFill));
        assert_eq!(Icon::for_level("speaker.wave.3.fill", 0.8), Some(Icon::SpeakerHighFill));
        assert_eq!(Icon::for_level("sun.max.fill", 0.5), Some(Icon::SunFill));
        assert_eq!(Icon::for_level("sun.max.fill", 0.25), Some(Icon::SunDimFill));
        assert_eq!(Icon::for_level("light.max", 0.75), Some(Icon::SunFill));
    }
}
