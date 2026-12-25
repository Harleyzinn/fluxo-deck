//! Open-Meteo client (no key): geocoding + forecast parsing, WMO mapping, background worker.

use serde::{Deserialize, Serialize};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread;
use std::time::Duration;

pub const REFRESH: Duration = Duration::from_secs(15 * 60);

/// HTTPS client with the system certificates; connections are reused while it lives.
pub fn http_agent(timeout: Duration) -> ureq::Agent {
    use ureq::tls::{RootCerts, TlsConfig, TlsProvider};
    ureq::Agent::config_builder()
        .timeout_global(Some(timeout))
        // compression would distort the speed test; some servers (G1) compress anyway, and that is decoded
        .accept_encoding("identity")
        // Windows' own certificate store: the bundled list rejects some valid servers
        .tls_config(
            TlsConfig::builder().provider(TlsProvider::NativeTls).root_certs(RootCerts::PlatformVerifier).build(),
        )
        .build()
        .into()
}

/// Blocking GET with timeout and a 5 MB body cap (own thread only). Errors are plain text.
pub fn http_get(url: &str) -> Result<String, String> {
    let mut resp =
        http_agent(Duration::from_secs(20)).get(url).call().map_err(|e| trf!("rede: {e}", "network: {e}"))?;
    resp.body_mut()
        .with_config()
        .limit(5_000_000)
        .lossy_utf8(true)
        .read_to_string()
        .map_err(|e| trf!("rede: {e}", "network: {e}"))
}

/// Blocking GET that returns the raw bytes (for images), with a timeout and a 10 MB cap.
pub fn http_bytes(url: &str) -> Result<Vec<u8>, String> {
    let mut resp =
        http_agent(Duration::from_secs(20)).get(url).call().map_err(|e| trf!("rede: {e}", "network: {e}"))?;
    resp.body_mut().with_config().limit(10_000_000).read_to_vec().map_err(|e| trf!("rede: {e}", "network: {e}"))
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Place {
    pub name: String,
    pub country: String,
    pub lat: f64,
    pub lon: f64,
}

impl Place {
    pub fn key(&self) -> String {
        format!("{:.3},{:.3}", self.lat, self.lon)
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Hour {
    pub label: String,
    pub temp: f32,
    pub code: u8,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Day {
    pub date: String,
    pub code: u8,
    pub max: f32,
    pub min: f32,
    pub rain_pct: Option<f32>,
    pub uv: Option<f32>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Forecast {
    pub temp: f32,
    pub feels: f32,
    pub humidity: f32,
    pub wind: f32,
    pub precip: f32,
    pub code: u8,
    pub is_day: bool,
    pub sunrise: String,
    pub sunset: String,
    pub hours: Vec<Hour>,
    pub days: Vec<Day>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Sun,
    Moon,
    Cloud,
    Fog,
    Rain,
    Snow,
    Storm,
}

/// WMO weather code -> (icon kind, pt-BR label). `day` only matters for clear sky.
pub fn wmo(code: u8, day: bool) -> (Kind, &'static str) {
    match code {
        0 => (if day { Kind::Sun } else { Kind::Moon }, tr!("Céu limpo", "Clear sky")),
        1 => (if day { Kind::Sun } else { Kind::Moon }, tr!("Quase limpo", "Mostly clear")),
        2 => (Kind::Cloud, tr!("Parcialmente nublado", "Partly cloudy")),
        3 => (Kind::Cloud, tr!("Nublado", "Cloudy")),
        45 | 48 => (Kind::Fog, tr!("Neblina", "Fog")),
        51 | 53 | 55 => (Kind::Rain, tr!("Garoa", "Drizzle")),
        56 | 57 => (Kind::Rain, tr!("Garoa congelante", "Freezing drizzle")),
        61 | 63 | 65 => (Kind::Rain, tr!("Chuva", "Rain")),
        66 | 67 => (Kind::Rain, tr!("Chuva congelante", "Freezing rain")),
        71 | 73 | 75 | 77 => (Kind::Snow, tr!("Neve", "Snow")),
        80..=82 => (Kind::Rain, tr!("Pancadas de chuva", "Rain showers")),
        85 | 86 => (Kind::Snow, tr!("Pancadas de neve", "Snow showers")),
        95 | 96 | 97 | 99 => (Kind::Storm, tr!("Tempestade", "Thunderstorm")),
        _ => (Kind::Cloud, tr!("Indefinido", "Unknown")),
    }
}

// ---- raw API shapes (every field optional: the API drops what it cannot compute)
#[derive(Deserialize, Default)]
#[serde(default)]
struct RawCur {
    time: String,
    temperature_2m: f32,
    relative_humidity_2m: f32,
    apparent_temperature: f32,
    is_day: u8,
    weather_code: u8,
    wind_speed_10m: f32,
    precipitation: f32,
}
#[derive(Deserialize, Default)]
#[serde(default)]
struct RawHourly {
    time: Vec<String>,
    temperature_2m: Vec<Option<f32>>,
    weather_code: Vec<Option<u8>>,
}
#[derive(Deserialize, Default)]
#[serde(default)]
struct RawDaily {
    time: Vec<String>,
    weather_code: Vec<Option<u8>>,
    temperature_2m_max: Vec<Option<f32>>,
    temperature_2m_min: Vec<Option<f32>>,
    precipitation_probability_max: Vec<Option<f32>>,
    uv_index_max: Vec<Option<f32>>,
    sunrise: Vec<String>,
    sunset: Vec<String>,
}
#[derive(Deserialize, Default)]
#[serde(default)]
struct Raw {
    error: bool,
    reason: String,
    current: RawCur,
    hourly: RawHourly,
    daily: RawDaily,
}

/// Part after the 'T' of an ISO local time ("2026-12-22T05:41" -> "05:41").
fn hhmm(s: &str) -> String {
    s.split('T').nth(1).unwrap_or("--:--").to_string()
}

pub fn parse_forecast(json: &str) -> Result<Forecast, String> {
    let r: Raw = serde_json::from_str(json).map_err(|e| trf!("resposta inválida: {e}", "invalid response: {e}"))?;
    if r.error {
        return Err(r.reason);
    }
    if r.current.time.is_empty() {
        return Err(tr!("resposta sem dados atuais", "response without current data").into());
    }
    let c = &r.current;
    // 24 hours starting at the current hour (ISO strings compare chronologically)
    let now_h = c.time.get(..13).unwrap_or(&c.time);
    let start = r.hourly.time.iter().position(|t| t.as_str() >= now_h).unwrap_or(0);
    let hours = r
        .hourly
        .time
        .iter()
        .enumerate()
        .skip(start)
        .take(24)
        .filter_map(|(i, t)| {
            Some(Hour {
                label: hhmm(t).get(..2)?.to_string(),
                temp: (*r.hourly.temperature_2m.get(i)?)?,
                code: r.hourly.weather_code.get(i).copied().flatten().unwrap_or(0),
            })
        })
        .collect();
    let d = &r.daily;
    let days = d
        .time
        .iter()
        .enumerate()
        .map(|(i, date)| Day {
            date: date.clone(),
            code: d.weather_code.get(i).copied().flatten().unwrap_or(0),
            max: d.temperature_2m_max.get(i).copied().flatten().unwrap_or(0.0),
            min: d.temperature_2m_min.get(i).copied().flatten().unwrap_or(0.0),
            rain_pct: d.precipitation_probability_max.get(i).copied().flatten(),
            uv: d.uv_index_max.get(i).copied().flatten(),
        })
        .collect();
    Ok(Forecast {
        temp: c.temperature_2m,
        feels: c.apparent_temperature,
        humidity: c.relative_humidity_2m,
        wind: c.wind_speed_10m,
        precip: c.precipitation,
        code: c.weather_code,
        is_day: c.is_day != 0,
        sunrise: d.sunrise.first().map(|s| hhmm(s)).unwrap_or_default(),
        sunset: d.sunset.first().map(|s| hhmm(s)).unwrap_or_default(),
        hours,
        days,
    })
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct RawGeo {
    results: Vec<RawPlace>,
}
#[derive(Deserialize, Default)]
#[serde(default)]
struct RawPlace {
    name: String,
    country: String,
    admin1: String,
    latitude: f64,
    longitude: f64,
}

pub fn parse_places(json: &str) -> Result<Vec<Place>, String> {
    let g: RawGeo = serde_json::from_str(json).map_err(|e| trf!("resposta inválida: {e}", "invalid response: {e}"))?;
    Ok(g.results
        .into_iter()
        .map(|p| Place {
            name: if p.admin1.is_empty() { p.name } else { format!("{}, {}", p.name, p.admin1) },
            country: p.country,
            lat: p.latitude,
            lon: p.longitude,
        })
        .collect())
}

fn urlenc(s: &str) -> String {
    s.bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
                (b as char).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect()
}

pub fn fetch_forecast(p: &Place) -> Result<Forecast, String> {
    let url = format!(
        "https://api.open-meteo.com/v1/forecast?latitude={}&longitude={}&timezone=auto&forecast_days=7\
         &current=temperature_2m,relative_humidity_2m,apparent_temperature,is_day,weather_code,wind_speed_10m,precipitation\
         &hourly=temperature_2m,weather_code\
         &daily=weather_code,temperature_2m_max,temperature_2m_min,precipitation_probability_max,uv_index_max,sunrise,sunset",
        p.lat, p.lon
    );
    // a 400 carries {"error":true,"reason":..}; ureq reports it as an HTTP error, fine as a quiet line
    parse_forecast(&http_get(&url)?)
}

pub fn search_places(q: &str) -> Result<Vec<Place>, String> {
    let url = format!(
        "https://geocoding-api.open-meteo.com/v1/search?name={}&count=6&language=pt&format=json",
        urlenc(q.trim())
    );
    parse_places(&http_get(&url)?)
}

pub enum Cmd {
    /// make this the polled place and fetch now
    Fetch(Place),
    Search(String),
    Quit,
}

pub enum Msg {
    Forecast(String, Result<Forecast, String>),
    Places(Result<Vec<Place>, String>),
}

/// Worker: blocks on its channel, refetches the active place every 15 min. Zero CPU while idle.
pub fn spawn(ctx: eframe::egui::Context) -> (Sender<Cmd>, Receiver<Msg>) {
    let (tx, rx) = mpsc::channel::<Cmd>();
    let (otx, orx) = mpsc::channel::<Msg>();
    let spawned = thread::Builder::new().name("weather".into()).spawn(move || {
        let mut place: Option<Place> = None;
        loop {
            match rx.recv_timeout(REFRESH) {
                Ok(Cmd::Quit) | Err(RecvTimeoutError::Disconnected) => return,
                Ok(Cmd::Search(q)) => {
                    let _ = otx.send(Msg::Places(search_places(&q)));
                }
                Ok(Cmd::Fetch(p)) => place = Some(p),
                Err(RecvTimeoutError::Timeout) => {}
            }
            if let Some(p) = &place {
                let _ = otx.send(Msg::Forecast(p.key(), fetch_forecast(p)));
            }
            ctx.request_repaint();
        }
    });
    if spawned.is_err() {
        crate::store::log_line("weather thread failed to start");
    }
    (tx, orx)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wmo_mapping() {
        assert_eq!(wmo(0, true).0, Kind::Sun);
        assert_eq!(wmo(0, false).0, Kind::Moon);
        assert_eq!(wmo(3, true).0, Kind::Cloud);
        assert_eq!(wmo(45, true).0, Kind::Fog);
        assert_eq!(wmo(63, true).0, Kind::Rain);
        assert_eq!(wmo(81, true).0, Kind::Rain);
        assert_eq!(wmo(75, true).0, Kind::Snow);
        assert_eq!(wmo(99, true).0, Kind::Storm);
        assert_eq!(wmo(200, true).1, "Indefinido");
    }

    #[test]
    fn forecast_parses_and_picks_current_hour() {
        let j = r#"{"current":{"time":"2026-12-22T01:15","temperature_2m":20.5,"relative_humidity_2m":70,
          "apparent_temperature":21,"is_day":0,"weather_code":2,"wind_speed_10m":9.5,"precipitation":0.2},
          "hourly":{"time":["2026-12-22T00:00","2026-12-22T01:00","2026-12-22T02:00"],
          "temperature_2m":[19,20,null],"weather_code":[1,2,3]},
          "daily":{"time":["2026-12-22"],"weather_code":[80],"temperature_2m_max":[30],"temperature_2m_min":[18],
          "precipitation_probability_max":[60],"sunrise":["2026-12-22T05:41"],"sunset":["2026-12-22T18:50"]}}"#;
        let f = parse_forecast(j).expect("parse");
        assert_eq!(f.temp, 20.5);
        assert!(!f.is_day);
        assert_eq!(f.hours.len(), 1); // 01:00 kept, 02:00 dropped (null temp), 00:00 is in the past
        assert_eq!(f.hours[0].label, "01");
        assert_eq!(f.days[0].rain_pct, Some(60.0));
        assert_eq!(f.days[0].uv, None);
        assert_eq!(f.sunset, "18:50");
    }

    #[test]
    fn api_error_and_garbage() {
        assert_eq!(parse_forecast(r#"{"error":true,"reason":"bad lat"}"#).unwrap_err(), "bad lat");
        assert!(parse_forecast("nope").is_err());
        assert!(parse_forecast("{}").is_err());
    }

    #[test]
    fn places_and_encoding() {
        let p = parse_places(r#"{"results":[{"name":"São Paulo","admin1":"São Paulo","country":"Brasil","latitude":-23.5,"longitude":-46.6}]}"#)
            .expect("parse");
        assert_eq!(p[0].name, "São Paulo, São Paulo");
        assert!(parse_places("{}").expect("no results key").is_empty());
        assert_eq!(urlenc("São Paulo"), "S%C3%A3o%20Paulo");
    }
}
