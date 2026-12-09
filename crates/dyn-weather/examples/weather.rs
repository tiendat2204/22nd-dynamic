//! Starts the weather service for a city and prints the first `Event::Weather`.
//! `cargo run -p dyn-weather --example weather [city] [c|f]`

use dyn_core::weather::TempUnit;
use dyn_core::{Event, EventSink};
use dyn_weather::{WeatherConfig, WeatherService};
use std::sync::{mpsc, Arc, Mutex};
use std::time::Duration;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let city = args.first().cloned().unwrap_or_else(|| "Hanoi".into());
    let unit = if args.get(1).is_some_and(|u| u.eq_ignore_ascii_case("f")) { TempUnit::Fahrenheit } else { TempUnit::Celsius };
    let (tx, rx) = mpsc::channel();
    let tx = Mutex::new(tx);
    let sink: EventSink = Arc::new(move |e: Event| {
        if let Event::Weather(w) = e {
            let _ = tx.lock().unwrap().send(w);
        }
    });
    let service = WeatherService::start(sink);
    service.set(Some(WeatherConfig { city: city.clone(), unit }));
    match rx.recv_timeout(Duration::from_secs(30)) {
        Ok(w) => println!(
            "{}: {} {} ({}, {}), {} · sf {} · segoe {}",
            w.city,
            w.temp_label(),
            w.unit.suffix(),
            w.condition.key(),
            w.code,
            w.range_label(),
            w.condition.sf_symbol(w.is_day),
            w.condition.segoe_symbol(w.is_day)
        ),
        Err(_) => println!("no weather for {city:?} within 30 s (set DYN_DEBUG=1 for the error)"),
    }
    service.set(None);
}
