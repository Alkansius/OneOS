//! Keyless background Weather fetcher for the OneOS Home right desktop frame.
//!
//! Uses Open-Meteo (`https://api.open-meteo.com/v1/forecast`, no API key required)
//! with optional override in `~/.config/oneos/weather.conf` (`city=...`, `lat=...`, `lon=...`).
//! When unconfigured, auto-detects approximate coordinates via GeoJS / ipwho.is,
//! falling back gracefully to Kyiv (50.4501, 30.5234) when reachable.

use std::fs;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::Duration;

use serde_json::Value;

#[derive(Clone, Debug, PartialEq)]
pub struct HourlyPoint {
    pub label: String,
    pub temp_c: f64,
    pub icon_name: &'static str,
    pub wind_deg: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct WeatherState {
    pub city: String,
    pub temp_c: i32,
    pub feels_c: i32,
    pub humidity: u8,
    pub wind_kmh: i32,
    pub condition: String,
    pub icon_name: &'static str,
    pub hourly: Vec<HourlyPoint>,
    pub ready: bool,
}

impl WeatherState {
    pub fn placeholder() -> Self {
        let uk = is_ukrainian_locale();
        Self {
            city: if uk { "Погода" } else { "Weather" }.to_string(),
            temp_c: 0,
            feels_c: 0,
            humidity: 0,
            wind_kmh: 0,
            condition: if uk {
                "Оновлення прогнозу..."
            } else {
                "Updating forecast..."
            }
            .to_string(),
            icon_name: "weather-clear",
            hourly: Vec::new(),
            ready: false,
        }
    }
}

#[derive(Clone, Debug)]
struct Location {
    city: String,
    lat: f64,
    lon: f64,
}

fn is_ukrainian_locale() -> bool {
    for var in ["LC_ALL", "LC_MESSAGES", "LANG"] {
        if let Ok(val) = std::env::var(var) {
            let trimmed = val.trim().to_ascii_lowercase();
            if !trimmed.is_empty() {
                return trimmed.starts_with("uk");
            }
        }
    }
    false
}

fn weather_conf_path() -> PathBuf {
    let base = std::env::var("XDG_CONFIG_HOME")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var("HOME")
                .ok()
                .filter(|s| !s.trim().is_empty())
                .map(|h| PathBuf::from(h).join(".config"))
        })
        .unwrap_or_else(|| PathBuf::from("/tmp"));
    base.join("oneos").join("weather.conf")
}

fn curl_get(url: &str, timeout_secs: u32) -> Option<String> {
    let timeout_str = timeout_secs.to_string();
    let out = Command::new("curl")
        .args(["-fsSL", "--max-time", &timeout_str, "-A", "OneOS-Weather/1.0", url])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8(out.stdout).ok()?;
    if text.trim().is_empty() {
        None
    } else {
        Some(text)
    }
}

fn load_location_from_conf() -> Option<Location> {
    let raw = fs::read_to_string(weather_conf_path()).ok()?;
    let mut city = String::new();
    let mut lat: Option<f64> = None;
    let mut lon: Option<f64> = None;

    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let Some((k, v)) = trimmed.split_once('=') else {
            continue;
        };
        match k.trim().to_ascii_lowercase().as_str() {
            "city" | "name" => city = v.trim().to_string(),
            "lat" | "latitude" => lat = v.trim().parse::<f64>().ok(),
            "lon" | "longitude" => lon = v.trim().parse::<f64>().ok(),
            _ => {}
        }
    }

    let (lat, lon) = (lat?, lon?);
    if city.is_empty() {
        city = format!("{lat:.2}, {lon:.2}");
    }
    Some(Location { city, lat, lon })
}

fn parse_f64_or_str(val: &Value) -> Option<f64> {
    val.as_f64()
        .or_else(|| val.as_str().and_then(|s| s.trim().parse::<f64>().ok()))
}

fn detect_location_geoip() -> Option<Location> {
    if let Some(body) = curl_get("https://get.geojs.io/v1/ip/geo.json", 6)
        && let Ok(v) = serde_json::from_str::<Value>(&body)
        && let (Some(lat), Some(lon)) = (
            v.get("latitude").and_then(parse_f64_or_str),
            v.get("longitude").and_then(parse_f64_or_str),
        )
    {
        let city = v
            .get("city")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .or_else(|| v.get("region").and_then(Value::as_str))
            .unwrap_or("Local")
            .trim()
            .to_string();
        return Some(Location { city, lat, lon });
    }

    if let Some(body) = curl_get("https://ipwho.is/", 6)
        && let Ok(v) = serde_json::from_str::<Value>(&body)
        && v.get("success").and_then(Value::as_bool).unwrap_or(true)
        && let (Some(lat), Some(lon)) = (
            v.get("latitude").and_then(parse_f64_or_str),
            v.get("longitude").and_then(parse_f64_or_str),
        )
    {
        let city = v
            .get("city")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("Local")
            .trim()
            .to_string();
        return Some(Location { city, lat, lon });
    }

    None
}

fn wmo_icon_and_label(code: u64, is_day: bool, uk: bool) -> (&'static str, String) {
    let (icon, en, ua) = match code {
        0 => (
            if is_day {
                "weather-clear"
            } else {
                "weather-clear-night"
            },
            "Clear",
            "Ясно",
        ),
        1 | 2 => (
            if is_day {
                "weather-few-clouds"
            } else {
                "weather-few-clouds-night"
            },
            "Partly cloudy",
            "Мінлива хмарність",
        ),
        3 => ("weather-overcast", "Overcast", "Похмуро"),
        45 | 48 => ("weather-fog", "Fog", "Туман"),
        51 | 53 | 55 | 56 | 57 => ("weather-showers-scattered", "Drizzle", "Мряка"),
        61 | 63 | 65 | 66 | 67 | 80..=82 => ("weather-showers", "Rain", "Дощ"),
        71 | 73 | 75 | 77 | 85 | 86 => ("weather-snow", "Snow", "Сніг"),
        95 | 96 | 99 => ("weather-storm", "Thunderstorm", "Гроза"),
        _ => ("weather-overcast", "Cloudy", "Хмарно"),
    };
    (icon, if uk { ua } else { en }.to_string())
}

fn parse_hourly_points(root: &Value, cur_time: &str, fallback_icon: &'static str) -> Vec<HourlyPoint> {
    let Some(hourly) = root.get("hourly") else {
        return Vec::new();
    };
    let Some(times) = hourly.get("time").and_then(Value::as_array) else {
        return Vec::new();
    };
    let Some(temps) = hourly.get("temperature_2m").and_then(Value::as_array) else {
        return Vec::new();
    };
    let codes = hourly.get("weather_code").and_then(Value::as_array);
    let winds = hourly.get("wind_direction_10m").and_then(Value::as_array);
    let days = hourly.get("is_day").and_then(Value::as_array);

    let cur_hour_prefix = cur_time.get(..13).unwrap_or(cur_time);
    let start_idx = times
        .iter()
        .position(|t| t.as_str().is_some_and(|s| s >= cur_hour_prefix))
        .unwrap_or(0);

    let mut out = Vec::new();
    // Sample 6 points spaced 2 hours apart to show a clear day/evening curve
    for offset in (0..12).step_by(2) {
        let idx = start_idx + offset;
        let (Some(t_val), Some(temp_val)) = (times.get(idx), temps.get(idx)) else {
            break;
        };
        let (Some(t_str), Some(temp_c)) = (t_val.as_str(), temp_val.as_f64()) else {
            continue;
        };
        let label = t_str
            .split_once('T')
            .map(|(_, hm)| hm.get(..5).unwrap_or(hm).to_string())
            .unwrap_or_else(|| t_str.to_string());
        let icon_name = if let Some(code) = codes.and_then(|a| a.get(idx)).and_then(Value::as_u64) {
            let is_day = days
                .and_then(|a| a.get(idx))
                .and_then(Value::as_i64)
                .unwrap_or(1)
                != 0;
            wmo_icon_and_label(code, is_day, false).0
        } else {
            fallback_icon
        };
        let wind_deg = winds
            .and_then(|a| a.get(idx))
            .and_then(Value::as_f64)
            .unwrap_or(0.0);
        out.push(HourlyPoint {
            label,
            temp_c,
            icon_name,
            wind_deg,
        });
        if out.len() >= 6 {
            break;
        }
    }
    out
}

fn fetch_weather(loc: &Location) -> Option<WeatherState> {
    let url = format!(
        "https://api.open-meteo.com/v1/forecast?latitude={:.4}&longitude={:.4}&current=temperature_2m,apparent_temperature,relative_humidity_2m,is_day,weather_code,wind_speed_10m&hourly=temperature_2m,weather_code,wind_direction_10m,is_day&forecast_days=2&timezone=auto",
        loc.lat, loc.lon
    );
    let body = curl_get(&url, 8)?;
    let v: Value = serde_json::from_str(&body).ok()?;
    let cur = v.get("current")?;

    let cur_time = cur.get("time").and_then(Value::as_str).unwrap_or("");
    let temp_c = cur.get("temperature_2m")?.as_f64()?.round() as i32;
    let feels_c = cur
        .get("apparent_temperature")
        .and_then(Value::as_f64)
        .unwrap_or(temp_c as f64)
        .round() as i32;
    let humidity = cur
        .get("relative_humidity_2m")
        .and_then(Value::as_f64)
        .unwrap_or(0.0)
        .round()
        .clamp(0.0, 100.0) as u8;
    let wind_kmh = cur
        .get("wind_speed_10m")
        .and_then(Value::as_f64)
        .unwrap_or(0.0)
        .round() as i32;
    let is_day = cur.get("is_day").and_then(Value::as_i64).unwrap_or(1) != 0;
    let code = cur.get("weather_code").and_then(Value::as_u64).unwrap_or(3);
    let (icon_name, condition) = wmo_icon_and_label(code, is_day, is_ukrainian_locale());
    let hourly = parse_hourly_points(&v, cur_time, icon_name);

    Some(WeatherState {
        city: loc.city.clone(),
        temp_c,
        feels_c,
        humidity,
        wind_kmh,
        condition,
        icon_name,
        hourly,
        ready: true,
    })
}

pub fn spawn_weather_poller() -> Receiver<WeatherState> {
    let (tx, rx) = mpsc::channel();
    let _ = thread::Builder::new()
        .name("oneos-weather".into())
        .spawn(move || {
            let mut cached_loc: Option<Location> = None;
            loop {
                let loc = load_location_from_conf()
                    .or_else(|| cached_loc.clone())
                    .or_else(|| {
                        let detected = detect_location_geoip();
                        if detected.is_some() {
                            cached_loc = detected.clone();
                        }
                        detected
                    })
                    .unwrap_or_else(|| Location {
                        city: if is_ukrainian_locale() {
                            "Київ".to_string()
                        } else {
                            "Kyiv".to_string()
                        },
                        lat: 50.4501,
                        lon: 30.5234,
                    });

                let wait = if let Some(state) = fetch_weather(&loc) {
                    if tx.send(state).is_err() {
                        break;
                    }
                    Duration::from_secs(20 * 60)
                } else {
                    Duration::from_secs(60)
                };
                thread::sleep(wait);
            }
        });
    rx
}
