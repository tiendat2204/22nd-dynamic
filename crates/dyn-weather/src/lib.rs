//! Weather glance for 22nd Dynamic: the current weather in a typed city from Open-Meteo
//! (geocoding + forecast APIs, no key), as `Event::Weather`.
//!
//! [`WeatherService`] runs one thread that is idle (no network, no timer) until it is given a
//! city; then it fetches at once and every [`REFRESH`] while enabled, retrying after
//! [`RETRY`] on a failure. The city's coordinates are looked up once per city. While paused
//! ([`WeatherService::set_active`]: the island hidden, the display off) it fetches nothing and
//! arms no timer; a fetch that fell due meanwhile runs on resume. Every request goes through
//! one `ureq` agent.
//!
//! The JSON parsing and URL building are pure ([`parse_place`], [`parse_forecast`],
//! [`forecast_query`]) and unit-tested; the network test is `#[ignore]`d.

use dyn_core::weather::{TempUnit, WeatherCondition, WeatherNow};
use dyn_core::{Event, EventSink};
use serde::Deserialize;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

/// How often the weather is fetched while enabled.
pub const REFRESH: Duration = Duration::from_secs(30 * 60);
/// The wait after a failed fetch (offline, unknown city) before the next try.
pub const RETRY: Duration = Duration::from_secs(5 * 60);

pub const GEOCODE_URL: &str = "https://geocoding-api.open-meteo.com/v1/search";
pub const FORECAST_URL: &str = "https://api.open-meteo.com/v1/forecast";
const USER_AGENT: &str = "22nd-Dynamic-weather/0.1";

/// What to fetch (`weather.city`, `weather.units`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WeatherConfig {
    pub city: String,
    pub unit: TempUnit,
}

/// A geocoded place.
#[derive(Debug, Clone, PartialEq)]
pub struct Place {
    pub name: String,
    pub country: String,
    pub country_code: String,
    pub latitude: f64,
    pub longitude: f64,
}

// ------------------------------------------------------------------ pure parts

/// `"Paris, FR"` → (`"Paris"`, `Some("FR")`): Open-Meteo matches names only, so a country
/// after a comma picks among the results instead.
pub fn split_city(text: &str) -> (String, Option<String>) {
    match text.split_once(',') {
        Some((name, country)) if !country.trim().is_empty() => (name.trim().to_string(), Some(country.trim().to_string())),
        _ => (text.trim().trim_end_matches(',').trim().to_string(), None),
    }
}

/// Query of the geocoding request for `city`.
pub fn geocode_query(city: &str) -> Vec<(&'static str, String)> {
    vec![
        ("name", split_city(city).0),
        ("count", "10".into()),
        ("language", "en".into()),
        ("format", "json".into()),
    ]
}

#[derive(Deserialize)]
struct GeoResults {
    #[serde(default)]
    results: Vec<GeoResult>,
}

#[derive(Deserialize)]
struct GeoResult {
    name: String,
    latitude: f64,
    longitude: f64,
    #[serde(default)]
    country: String,
    #[serde(default)]
    country_code: String,
}

/// The best place in a geocoding answer for `city` (`"Hanoi"`, `"Paris, FR"`,
/// `"Paris, France"`): the first result, or the first in the named country. `None` when nothing
/// matched.
pub fn parse_place(json: &str, city: &str) -> Option<Place> {
    let r: GeoResults = serde_json::from_str(json).ok()?;
    let (_, country) = split_city(city);
    let pick = match country {
        Some(c) => r
            .results
            .into_iter()
            .find(|p| p.country_code.eq_ignore_ascii_case(&c) || p.country.eq_ignore_ascii_case(&c))?,
        None => r.results.into_iter().next()?,
    };
    Some(Place {
        name: pick.name,
        country: pick.country,
        country_code: pick.country_code,
        latitude: pick.latitude,
        longitude: pick.longitude,
    })
}

/// Query of the forecast request: current temperature, code and day/night, today's high / low.
pub fn forecast_query(place: &Place, unit: TempUnit) -> Vec<(&'static str, String)> {
    vec![
        ("latitude", format!("{:.4}", place.latitude)),
        ("longitude", format!("{:.4}", place.longitude)),
        ("current", "temperature_2m,weather_code,is_day".into()),
        ("daily", "temperature_2m_max,temperature_2m_min".into()),
        ("timezone", "auto".into()),
        ("forecast_days", "1".into()),
        ("temperature_unit", unit.api_name().into()),
    ]
}

#[derive(Deserialize)]
struct Forecast {
    current: Current,
    daily: Daily,
}

#[derive(Deserialize)]
struct Current {
    temperature_2m: f32,
    weather_code: u8,
    #[serde(default = "one")]
    is_day: u8,
}

fn one() -> u8 {
    1
}

#[derive(Deserialize)]
struct Daily {
    temperature_2m_max: Vec<Option<f32>>,
    temperature_2m_min: Vec<Option<f32>>,
}

/// A forecast answer as [`WeatherNow`] for `city` (the geocoded name). A missing daily value
/// falls back to the current temperature.
pub fn parse_forecast(json: &str, city: &str, unit: TempUnit) -> Option<WeatherNow> {
    let f: Forecast = serde_json::from_str(json).ok()?;
    let temp = f.current.temperature_2m;
    let first = |v: &[Option<f32>]| v.first().copied().flatten().unwrap_or(temp);
    Some(WeatherNow {
        temp,
        code: f.current.weather_code,
        condition: WeatherCondition::from_wmo(f.current.weather_code),
        high: first(&f.daily.temperature_2m_max),
        low: first(&f.daily.temperature_2m_min),
        city: city.to_string(),
        unit,
        is_day: f.current.is_day != 0,
    })
}

// ------------------------------------------------------------------ network

/// GETs `url` with `query`; the body on 2xx.
fn get(agent: &ureq::Agent, url: &str, query: &[(&'static str, String)]) -> Result<String, String> {
    let mut req = agent.get(url);
    for (k, v) in query {
        req = req.query(k, v);
    }
    req.call().map_err(|e| e.to_string())?.into_string().map_err(|e| e.to_string())
}

/// One agent for every request (its TLS setup and any kept-alive connection are reused).
fn agent() -> &'static ureq::Agent {
    static AGENT: std::sync::OnceLock<ureq::Agent> = std::sync::OnceLock::new();
    AGENT.get_or_init(|| {
        ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(5))
            .timeout(Duration::from_secs(12))
            .user_agent(USER_AGENT)
            .build()
    })
}

/// Looks `city` up (one request).
pub fn geocode(city: &str) -> Result<Place, String> {
    let body = get(agent(), GEOCODE_URL, &geocode_query(city))?;
    parse_place(&body, city).ok_or_else(|| format!("no place called {city:?}"))
}

/// The weather at `place` now (one request).
pub fn fetch(place: &Place, unit: TempUnit) -> Result<WeatherNow, String> {
    let body = get(agent(), FORECAST_URL, &forecast_query(place, unit))?;
    parse_forecast(&body, &place.name, unit).ok_or_else(|| "unexpected forecast answer".to_string())
}

/// The city's coordinates (looked up once per city), then its weather.
fn lookup_and_fetch(place: &mut Option<(String, Place)>, c: &WeatherConfig) -> Result<WeatherNow, String> {
    let p = match place.as_ref().filter(|(city, _)| *city == c.city) {
        Some((_, p)) => p.clone(),
        None => geocode(&c.city)?,
    };
    *place = Some((c.city.clone(), p.clone()));
    fetch(&p, c.unit)
}

// ------------------------------------------------------------------ service

enum Msg {
    Set(Option<WeatherConfig>),
    Refresh,
    /// The island is on screen and the display on (`true`), or not.
    Active(bool),
}

/// The weather thread; dropping it lets the thread end (after a request in flight, without
/// waiting for it).
pub struct WeatherService {
    tx: Sender<Msg>,
}

impl WeatherService {
    /// Starts the (idle) thread; nothing is fetched until [`WeatherService::set`] gives a city.
    pub fn start(sink: EventSink) -> WeatherService {
        let (tx, rx) = mpsc::channel();
        let _ = std::thread::Builder::new().name("dyn-weather".into()).spawn(move || {
            let mut place = None;
            run(rx, sink, move |c| lookup_and_fetch(&mut place, c))
        });
        WeatherService { tx }
    }

    /// Pause (`false`: the island is hidden or the display off) or resume. Paused, nothing is
    /// fetched and no timer runs; a fetch that fell due meanwhile runs on resume.
    pub fn set_active(&self, active: bool) {
        let _ = self.tx.send(Msg::Active(active));
    }

    /// `Some` = enabled for that city and unit (fetches now when it changed); `None` = off
    /// (no more requests).
    pub fn set(&self, cfg: Option<WeatherConfig>) {
        let cfg = cfg.filter(|c| !c.city.trim().is_empty());
        let _ = self.tx.send(Msg::Set(cfg));
    }

    /// Fetch now (while enabled).
    pub fn refresh(&self) {
        let _ = self.tx.send(Msg::Refresh);
    }
}

/// The service loop: `fetch` gets the weather for a config (the network in the app, a stub in
/// the tests).
fn run(rx: Receiver<Msg>, sink: EventSink, mut fetch: impl FnMut(&WeatherConfig) -> Result<WeatherNow, String>) {
    let mut cfg: Option<WeatherConfig> = None;
    let mut next: Option<Instant> = None;
    let mut active = true;
    loop {
        // Paused: no timer; the due fetch waits for the resume.
        let msg = match next.filter(|_| active) {
            Some(t) => rx.recv_timeout(t.saturating_duration_since(Instant::now())),
            None => rx.recv().map_err(|_| RecvTimeoutError::Disconnected),
        };
        match msg {
            Ok(Msg::Set(c)) => {
                if c != cfg {
                    cfg = c;
                    next = cfg.as_ref().map(|_| Instant::now());
                }
            }
            Ok(Msg::Refresh) => next = cfg.as_ref().map(|_| Instant::now()),
            Ok(Msg::Active(a)) => active = a,
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
        let Some(c) = cfg.clone() else {
            next = None;
            continue;
        };
        if !active || next.is_some_and(|t| Instant::now() < t) {
            continue;
        }
        match fetch(&c) {
            Ok(w) => {
                sink(Event::Weather(w));
                next = Some(Instant::now() + REFRESH);
            }
            Err(e) => {
                if std::env::var_os("DYN_DEBUG").is_some() {
                    eprintln!("[weather] {e}");
                }
                next = Some(Instant::now() + RETRY);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GEO: &str = r#"{"results":[{"id":1581130,"name":"Hanoi","latitude":21.0245,"longitude":105.84117,"elevation":10.0,"feature_code":"PPLC","country_code":"VN","timezone":"Asia/Bangkok","country":"Vietnam","admin1":"Hanoi"},{"id":2,"name":"Paris","latitude":33.66,"longitude":-95.55,"country_code":"US","country":"United States"},{"id":3,"name":"Paris","latitude":48.85,"longitude":2.35,"country_code":"FR","country":"France"}],"generationtime_ms":0.08}"#;
    const FORECAST: &str = r#"{"latitude":21.05448,"longitude":105.807106,"timezone":"Asia/Bangkok","current_units":{"time":"iso8601","interval":"seconds","temperature_2m":"°C","weather_code":"wmo code","is_day":""},"current":{"time":"2026-12-10T01:30","interval":900,"temperature_2m":20.3,"weather_code":3,"is_day":0},"daily_units":{"time":"iso8601","temperature_2m_max":"°C","temperature_2m_min":"°C"},"daily":{"time":["2026-12-10"],"temperature_2m_max":[20.5],"temperature_2m_min":[17.2]}}"#;

    #[test]
    fn city_text_splits_off_a_country() {
        assert_eq!(split_city(" Hanoi "), ("Hanoi".into(), None));
        assert_eq!(split_city("Paris, FR"), ("Paris".into(), Some("FR".into())));
        assert_eq!(split_city("Paris,"), ("Paris".into(), None));
        assert_eq!(geocode_query("Paris, France")[0], ("name", "Paris".to_string()));
    }

    #[test]
    fn geocoding_picks_the_first_or_the_named_country() {
        let p = parse_place(GEO, "Hanoi").unwrap();
        assert_eq!((p.name.as_str(), p.country_code.as_str()), ("Hanoi", "VN"));
        assert!((p.latitude - 21.0245).abs() < 1e-9);
        assert_eq!(parse_place(GEO, "Paris, fr").unwrap().latitude, 48.85);
        assert_eq!(parse_place(GEO, "Paris, United States").unwrap().country_code, "US");
        assert_eq!(parse_place(GEO, "Paris, DE"), None);
        // No match: Open-Meteo leaves `results` out.
        assert_eq!(parse_place(r#"{"generationtime_ms":0.07}"#, "Zzqx"), None);
        assert_eq!(parse_place("not json", "Hanoi"), None);
    }

    #[test]
    fn forecast_parses_into_weather_now() {
        let w = parse_forecast(FORECAST, "Hanoi", TempUnit::Celsius).unwrap();
        assert_eq!(
            w,
            WeatherNow {
                temp: 20.3,
                code: 3,
                condition: WeatherCondition::Overcast,
                high: 20.5,
                low: 17.2,
                city: "Hanoi".into(),
                unit: TempUnit::Celsius,
                is_day: false,
            }
        );
        // Missing daily values fall back to the current temperature.
        let j = r#"{"current":{"temperature_2m":-3.0,"weather_code":71,"is_day":1},"daily":{"temperature_2m_max":[null],"temperature_2m_min":[]}}"#;
        let w = parse_forecast(j, "Oslo", TempUnit::Fahrenheit).unwrap();
        assert_eq!((w.high, w.low, w.condition, w.is_day), (-3.0, -3.0, WeatherCondition::Snow, true));
        assert_eq!(parse_forecast(r#"{"error":true,"reason":"bad"}"#, "x", TempUnit::Celsius), None);
    }

    #[test]
    fn forecast_query_asks_for_the_unit() {
        let p = parse_place(GEO, "Hanoi").unwrap();
        let q = forecast_query(&p, TempUnit::Fahrenheit);
        assert!(q.contains(&("temperature_unit", "fahrenheit".to_string())));
        assert!(q.contains(&("latitude", "21.0245".to_string())));
        assert!(q.contains(&("current", "temperature_2m,weather_code,is_day".to_string())));
    }

    /// The loop on a thread with a counting stub for the network.
    fn stub_service() -> (Sender<Msg>, std::sync::Arc<std::sync::atomic::AtomicUsize>, std::thread::JoinHandle<()>) {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::Arc;
        let (tx, rx) = mpsc::channel();
        let calls = Arc::new(AtomicUsize::new(0));
        let n = calls.clone();
        let sink: EventSink = Arc::new(|_| {});
        let t = std::thread::spawn(move || {
            run(rx, sink, move |c| {
                n.fetch_add(1, Ordering::SeqCst);
                parse_forecast(FORECAST, &c.city, c.unit).ok_or_else(|| "stub".to_string())
            })
        });
        (tx, calls, t)
    }

    fn settle() {
        std::thread::sleep(Duration::from_millis(150));
    }

    #[test]
    fn paused_service_fetches_nothing_until_resumed() {
        use std::sync::atomic::Ordering;
        let (tx, calls, t) = stub_service();
        let hanoi = || Some(WeatherConfig { city: "Hanoi".into(), unit: TempUnit::Celsius });
        // Hidden before the city came: nothing.
        tx.send(Msg::Active(false)).unwrap();
        tx.send(Msg::Set(hanoi())).unwrap();
        tx.send(Msg::Refresh).unwrap();
        settle();
        assert_eq!(calls.load(Ordering::SeqCst), 0);
        // Shown again: the due fetch runs once.
        tx.send(Msg::Active(true)).unwrap();
        settle();
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        // Hiding and showing again before the next one is due: nothing more.
        tx.send(Msg::Active(false)).unwrap();
        tx.send(Msg::Active(true)).unwrap();
        settle();
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        // A refresh while shown: at once.
        tx.send(Msg::Refresh).unwrap();
        settle();
        assert_eq!(calls.load(Ordering::SeqCst), 2);
        drop(tx);
        t.join().unwrap();
    }

    #[test]
    fn one_agent_serves_every_request() {
        assert!(std::ptr::eq(agent(), agent()));
    }

    /// Network: `cargo test -p dyn-weather -- --ignored`.
    #[test]
    #[ignore]
    fn live_hanoi() {
        let p = geocode("Hanoi").expect("geocode");
        assert_eq!(p.country_code, "VN");
        let w = fetch(&p, TempUnit::Celsius).expect("forecast");
        assert!(w.temp > -60.0 && w.temp < 60.0 && w.low <= w.high);
        println!("{w:?}");
    }
}
