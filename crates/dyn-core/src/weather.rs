//! Weather glance types (`Event::Weather`): the current conditions in the chosen city, and the
//! WMO weather-code table (Open-Meteo's `weather_code`) with an SF Symbol, a Segoe glyph and an
//! i18n key per condition.

use serde::{Deserialize, Serialize};

/// Temperature unit of [`WeatherNow`] (`weather.units`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TempUnit {
    #[default]
    Celsius,
    Fahrenheit,
}

impl TempUnit {
    pub const ALL: [TempUnit; 2] = [Self::Celsius, Self::Fahrenheit];

    /// `"°C"` / `"°F"`.
    pub fn suffix(self) -> &'static str {
        match self {
            Self::Celsius => "°C",
            Self::Fahrenheit => "°F",
        }
    }

    /// Open-Meteo's `temperature_unit` value.
    pub fn api_name(self) -> &'static str {
        match self {
            Self::Celsius => "celsius",
            Self::Fahrenheit => "fahrenheit",
        }
    }
}

/// What the sky is doing, from a WMO code.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WeatherCondition {
    Clear,
    MainlyClear,
    PartlyCloudy,
    Overcast,
    Fog,
    Drizzle,
    FreezingDrizzle,
    Rain,
    FreezingRain,
    Snow,
    SnowGrains,
    RainShowers,
    SnowShowers,
    Thunderstorm,
    ThunderstormHail,
    Unknown,
}

impl WeatherCondition {
    /// WMO 4677 present-weather code as Open-Meteo reports it.
    pub fn from_wmo(code: u8) -> WeatherCondition {
        match code {
            0 => Self::Clear,
            1 => Self::MainlyClear,
            2 => Self::PartlyCloudy,
            3 => Self::Overcast,
            45 | 48 => Self::Fog,
            51 | 53 | 55 => Self::Drizzle,
            56 | 57 => Self::FreezingDrizzle,
            61 | 63 | 65 => Self::Rain,
            66 | 67 => Self::FreezingRain,
            71 | 73 | 75 => Self::Snow,
            77 => Self::SnowGrains,
            80..=82 => Self::RainShowers,
            85 | 86 => Self::SnowShowers,
            95 => Self::Thunderstorm,
            96 | 99 => Self::ThunderstormHail,
            _ => Self::Unknown,
        }
    }

    /// SF Symbol (macOS), by day or night.
    pub fn sf_symbol(self, is_day: bool) -> &'static str {
        match self {
            Self::Clear | Self::MainlyClear if is_day => "sun.max.fill",
            Self::Clear | Self::MainlyClear => "moon.stars.fill",
            Self::PartlyCloudy if is_day => "cloud.sun.fill",
            Self::PartlyCloudy => "cloud.moon.fill",
            Self::Overcast | Self::Unknown => "cloud.fill",
            Self::Fog => "cloud.fog.fill",
            Self::Drizzle => "cloud.drizzle.fill",
            Self::FreezingDrizzle | Self::FreezingRain => "cloud.sleet.fill",
            Self::Rain => "cloud.rain.fill",
            Self::Snow | Self::SnowGrains | Self::SnowShowers => "cloud.snow.fill",
            Self::RainShowers if is_day => "cloud.sun.rain.fill",
            Self::RainShowers => "cloud.moon.rain.fill",
            Self::Thunderstorm => "cloud.bolt.rain.fill",
            Self::ThunderstormHail => "cloud.hail.fill",
        }
    }

    /// Glyph in **Segoe UI Symbol** (Windows; monochrome weather pictographs that Segoe Fluent
    /// Icons lacks), by day or night.
    pub fn segoe_symbol(self, is_day: bool) -> char {
        match self {
            Self::Clear if is_day => '\u{2600}',          // ☀
            Self::MainlyClear if is_day => '\u{1F324}',   // 🌤
            Self::Clear | Self::MainlyClear => '\u{263E}', // ☾
            Self::PartlyCloudy => '\u{26C5}',             // ⛅
            Self::Overcast | Self::Unknown => '\u{2601}', // ☁
            Self::Fog => '\u{1F32B}',                     // 🌫
            Self::Drizzle | Self::Rain => '\u{1F327}',    // 🌧
            Self::FreezingDrizzle | Self::FreezingRain | Self::Snow | Self::SnowGrains | Self::SnowShowers => {
                '\u{1F328}' // 🌨
            }
            Self::RainShowers => '\u{1F326}',                          // 🌦
            Self::Thunderstorm | Self::ThunderstormHail => '\u{26C8}', // ⛈
        }
    }

    /// Glyph in **Segoe Fluent Icons** / MDL2 when it has one (sun `Brightness`, moon
    /// `QuietHours`, `Cloud`); otherwise use [`WeatherCondition::segoe_symbol`].
    pub fn fluent_glyph(self, is_day: bool) -> Option<char> {
        match self {
            Self::Clear | Self::MainlyClear if is_day => Some('\u{E706}'),
            Self::Clear | Self::MainlyClear => Some('\u{E708}'),
            Self::Overcast => Some('\u{E753}'),
            _ => None,
        }
    }

    /// i18n key of the condition's name (`dyn_settings::i18n`).
    pub fn key(self) -> &'static str {
        match self {
            Self::Clear => "weather.clear",
            Self::MainlyClear => "weather.mainly_clear",
            Self::PartlyCloudy => "weather.partly_cloudy",
            Self::Overcast => "weather.overcast",
            Self::Fog => "weather.fog",
            Self::Drizzle => "weather.drizzle",
            Self::FreezingDrizzle => "weather.freezing_drizzle",
            Self::Rain => "weather.rain",
            Self::FreezingRain => "weather.freezing_rain",
            Self::Snow => "weather.snow",
            Self::SnowGrains => "weather.snow_grains",
            Self::RainShowers => "weather.rain_showers",
            Self::SnowShowers => "weather.snow_showers",
            Self::Thunderstorm => "weather.thunderstorm",
            Self::ThunderstormHail => "weather.thunderstorm_hail",
            Self::Unknown => "weather.unknown",
        }
    }

    /// Every condition (tests, i18n checks).
    pub const ALL: [WeatherCondition; 16] = [
        Self::Clear,
        Self::MainlyClear,
        Self::PartlyCloudy,
        Self::Overcast,
        Self::Fog,
        Self::Drizzle,
        Self::FreezingDrizzle,
        Self::Rain,
        Self::FreezingRain,
        Self::Snow,
        Self::SnowGrains,
        Self::RainShowers,
        Self::SnowShowers,
        Self::Thunderstorm,
        Self::ThunderstormHail,
        Self::Unknown,
    ];
}

/// The current weather in the chosen city.
#[derive(Debug, Clone, PartialEq)]
pub struct WeatherNow {
    /// Now, in `unit`.
    pub temp: f32,
    /// WMO code.
    pub code: u8,
    pub condition: WeatherCondition,
    /// Today's high / low, in `unit`.
    pub high: f32,
    pub low: f32,
    /// The place as the geocoder named it (`"Hanoi"`).
    pub city: String,
    pub unit: TempUnit,
    /// Daytime at the place (sun vs moon glyphs).
    pub is_day: bool,
}

impl WeatherNow {
    /// `"24°"` (rounded, no unit letter: the island is small).
    pub fn temp_label(&self) -> String {
        format!("{}°", self.temp.round() as i32)
    }

    /// `"H:26° L:18°"`.
    pub fn range_label(&self) -> String {
        format!("H:{}° L:{}°", self.high.round() as i32, self.low.round() as i32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wmo_codes_map_to_conditions() {
        use WeatherCondition::*;
        let cases = [
            (0, Clear),
            (1, MainlyClear),
            (2, PartlyCloudy),
            (3, Overcast),
            (45, Fog),
            (48, Fog),
            (51, Drizzle),
            (55, Drizzle),
            (56, FreezingDrizzle),
            (61, Rain),
            (65, Rain),
            (66, FreezingRain),
            (71, Snow),
            (75, Snow),
            (77, SnowGrains),
            (80, RainShowers),
            (82, RainShowers),
            (85, SnowShowers),
            (86, SnowShowers),
            (95, Thunderstorm),
            (96, ThunderstormHail),
            (99, ThunderstormHail),
            (4, Unknown),
            (100, Unknown),
        ];
        for (code, want) in cases {
            assert_eq!(WeatherCondition::from_wmo(code), want, "code {code}");
        }
    }

    #[test]
    fn symbols_follow_day_and_night() {
        use WeatherCondition::*;
        assert_eq!(Clear.sf_symbol(true), "sun.max.fill");
        assert_eq!(Clear.sf_symbol(false), "moon.stars.fill");
        assert_eq!(PartlyCloudy.sf_symbol(false), "cloud.moon.fill");
        assert_eq!(Thunderstorm.sf_symbol(true), "cloud.bolt.rain.fill");
        assert_eq!(Clear.segoe_symbol(true), '☀');
        assert_eq!(Clear.segoe_symbol(false), '☾');
        assert_eq!(Overcast.fluent_glyph(true), Some('\u{E753}'));
        assert_eq!(Rain.fluent_glyph(true), None);
        for c in WeatherCondition::ALL {
            assert!(c.key().starts_with("weather."));
            assert!(!c.sf_symbol(true).is_empty() && !c.sf_symbol(false).is_empty());
        }
    }

    #[test]
    fn labels_round() {
        let w = WeatherNow {
            temp: 23.6,
            code: 3,
            condition: WeatherCondition::Overcast,
            high: 26.4,
            low: -0.4,
            city: "Hanoi".into(),
            unit: TempUnit::Celsius,
            is_day: true,
        };
        assert_eq!(w.temp_label(), "24°");
        assert_eq!(w.range_label(), "H:26° L:0°");
        assert_eq!(TempUnit::Fahrenheit.suffix(), "°F");
        assert_eq!(TempUnit::Fahrenheit.api_name(), "fahrenheit");
    }
}
