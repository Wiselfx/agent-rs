//! Live weather for New York, shown on the main screen.
//!
//! The data comes from Open-Meteo (no API key required) with wttr.in as a
//! fallback.  Fetching happens on a background thread (see
//! [`super::App::refresh_weather`]) so the TUI never blocks on the network;
//! if both sources are unreachable the panel shows a short error and the
//! `/weather` command can be used to retry.

use serde_json::Value;
use std::time::Duration;

/// New York City: the city the weather panel is about.
pub const NEW_YORK_LATITUDE: f64 = 40.7128;
pub const NEW_YORK_LONGITUDE: f64 = -74.0060;

const OPEN_METEO_URL: &str = "https://api.open-meteo.com/v1/forecast?latitude=40.7128&longitude=-74.0060&current=temperature_2m,relative_humidity_2m,apparent_temperature,is_day,weather_code,wind_speed_10m,wind_direction_10m,pressure_msl&temperature_unit=fahrenheit&wind_speed_unit=mph&timezone=America%2FNew_York";
const WTTR_URL: &str = "https://wttr.in/New+York?format=j1";

#[derive(Clone, Debug)]
pub struct WeatherReport {
    pub location: String,
    pub temp_f: f64,
    pub temp_c: f64,
    pub feels_like_f: Option<f64>,
    pub condition: String,
    pub icon: &'static str,
    pub humidity_percent: Option<f64>,
    pub wind_mph: Option<f64>,
    pub wind_direction: Option<String>,
    pub pressure_hpa: Option<f64>,
    pub observed_at: Option<String>,
}

impl WeatherReport {
    /// One-line summary, e.g. `40°F (4°C) · Mainly clear`.
    pub fn headline(&self) -> String {
        format!(
            "{:.0}°F ({:.0}°C) · {}",
            self.temp_f, self.temp_c, self.condition
        )
    }

    /// Secondary details joined for display, e.g.
    /// `Feels like 33°F · Humidity 64% · Wind 9 mph SW · Pressure 1013 hPa · 21:45`.
    pub fn details(&self) -> String {
        let mut parts = Vec::new();
        if let Some(feels_like) = self.feels_like_f {
            parts.push(format!("Feels like {:.0}°F", feels_like));
        }
        if let Some(humidity) = self.humidity_percent {
            parts.push(format!("Humidity {:.0}%", humidity));
        }
        if let Some(wind) = self.wind_mph {
            match &self.wind_direction {
                Some(direction) => parts.push(format!("Wind {:.0} mph {}", wind, direction)),
                None => parts.push(format!("Wind {:.0} mph", wind)),
            }
        }
        if let Some(pressure) = self.pressure_hpa {
            parts.push(format!("Pressure {:.0} hPa", pressure));
        }
        if let Some(observed_at) = &self.observed_at {
            parts.push(observed_at.clone());
        }
        parts.join(" · ")
    }

    /// Compact single-line form used on very short terminals and as the
    /// panel's first line, e.g. `New York: 40°F (4°C) · Mainly clear`.
    pub fn summary(&self) -> String {
        format!("{}: {}", self.location, self.headline())
    }
}

/// What the weather panel should display.
#[derive(Clone, Debug)]
pub enum WeatherState {
    /// First fetch is still in flight.
    Loading,
    /// Live conditions were fetched successfully.
    Ready(WeatherReport),
    /// Both weather sources failed; the string is a short human message.
    Unavailable(String),
}

/// Fetch the current weather in New York. Tries Open-Meteo first and falls
/// back to wttr.in. Intended to run on a background thread.
pub fn fetch_new_york_weather() -> Result<WeatherReport, String> {
    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(6))
        .connect_timeout(Duration::from_secs(4))
        .user_agent("tui-preview/0.1 (New York weather panel)")
        .build()
        .map_err(|error| format!("weather client: {error}"))?;

    match fetch_json(&client, OPEN_METEO_URL).and_then(|value| parse_open_meteo(&value)) {
        Ok(report) => Ok(report),
        Err(primary_error) => {
            match fetch_json(&client, WTTR_URL).and_then(|value| parse_wttr(&value)) {
                Ok(report) => Ok(report),
                Err(fallback_error) => Err(format!(
                    "could not load New York weather ({primary_error}; {fallback_error})"
                )),
            }
        }
    }
}

fn fetch_json(client: &reqwest::blocking::Client, url: &str) -> Result<Value, String> {
    let response = client
        .get(url)
        .send()
        .map_err(|error| error.to_string())?
        .error_for_status()
        .map_err(|error| error.to_string())?;
    response.json::<Value>().map_err(|error| error.to_string())
}

pub(super) fn parse_open_meteo(value: &Value) -> Result<WeatherReport, String> {
    let current = value
        .get("current")
        .ok_or_else(|| "Open-Meteo response has no current conditions".to_owned())?;
    let temp_f = current
        .get("temperature_2m")
        .and_then(Value::as_f64)
        .ok_or_else(|| "Open-Meteo response has no temperature".to_owned())?;
    let weather_code = current.get("weather_code").and_then(Value::as_i64);
    let is_day = current
        .get("is_day")
        .and_then(Value::as_i64)
        .map(|is_day| is_day != 0);
    let (condition, icon) = weather_code
        .map(|code| describe_wmo(code, is_day))
        .unwrap_or_else(|| ("Unknown conditions".to_owned(), "🌡"));
    let observed_at = current
        .get("time")
        .and_then(Value::as_str)
        .and_then(|time| time.rsplit('T').next())
        .filter(|time| !time.is_empty())
        .map(str::to_owned);
    Ok(WeatherReport {
        location: "New York".to_owned(),
        temp_f,
        temp_c: fahrenheit_to_celsius(temp_f),
        feels_like_f: current.get("apparent_temperature").and_then(Value::as_f64),
        condition,
        icon,
        humidity_percent: current.get("relative_humidity_2m").and_then(Value::as_f64),
        wind_mph: current.get("wind_speed_10m").and_then(Value::as_f64),
        wind_direction: current
            .get("wind_direction_10m")
            .and_then(Value::as_f64)
            .map(compass_direction),
        pressure_hpa: current.get("pressure_msl").and_then(Value::as_f64),
        observed_at,
    })
}

pub(super) fn parse_wttr(value: &Value) -> Result<WeatherReport, String> {
    let current = value
        .pointer("/current_condition/0")
        .ok_or_else(|| "wttr.in response has no current conditions".to_owned())?;
    let temp_f = parse_number(current.get("temp_F"))
        .ok_or_else(|| "wttr.in response has no temperature".to_owned())?;
    let temp_c =
        parse_number(current.get("temp_C")).unwrap_or_else(|| fahrenheit_to_celsius(temp_f));
    let condition = current
        .pointer("/weatherDesc/0/value")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .unwrap_or("Unknown conditions")
        .to_owned();
    let icon = icon_for_condition(&condition);
    let wind_direction = current
        .get("winddir16Point")
        .and_then(Value::as_str)
        .filter(|text| !text.is_empty())
        .map(str::to_owned);
    Ok(WeatherReport {
        location: "New York".to_owned(),
        temp_f,
        temp_c,
        feels_like_f: parse_number(current.get("FeelsLikeF")),
        condition,
        icon,
        humidity_percent: parse_number(current.get("humidity")),
        wind_mph: parse_number(current.get("windspeedMiles")),
        wind_direction,
        pressure_hpa: parse_number(current.get("pressure")),
        observed_at: current
            .get("observation_time")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .filter(|text| !text.is_empty()),
    })
}

fn parse_number(value: Option<&Value>) -> Option<f64> {
    match value {
        Some(Value::Number(number)) => number.as_f64(),
        Some(Value::String(text)) => text.trim().parse().ok(),
        _ => None,
    }
}

fn fahrenheit_to_celsius(fahrenheit: f64) -> f64 {
    (fahrenheit - 32.0) * 5.0 / 9.0
}

/// Map a WMO weather code (as used by Open-Meteo) to a short description
/// and a simple icon.
fn describe_wmo(code: i64, is_day: Option<bool>) -> (String, &'static str) {
    let night = is_day == Some(false);
    match code {
        0 if night => ("Clear night".into(), "🌙"),
        0 => ("Clear sky".into(), "☀️"),
        1 if night => ("Mainly clear".into(), "🌙"),
        1 => ("Mainly clear".into(), "🌤️"),
        2 => ("Partly cloudy".into(), "⛅"),
        3 => ("Overcast".into(), "☁️"),
        45 | 48 => ("Fog".into(), "🌫️"),
        51 | 53 | 55 | 56 | 57 => ("Drizzle".into(), "🌦️"),
        61 | 63 | 65 | 66 | 67 | 80 | 81 | 82 => ("Rain".into(), "🌧️"),
        71 | 73 | 75 | 77 | 85 | 86 => ("Snow".into(), "🌨️"),
        95 | 96 | 99 => ("Thunderstorm".into(), "⛈️"),
        _ => ("Unknown conditions".into(), "🌡️"),
    }
}

fn icon_for_condition(condition: &str) -> &'static str {
    let text = condition.to_ascii_lowercase();
    if text.contains("thunder") {
        "⛈️"
    } else if text.contains("snow") || text.contains("blizzard") || text.contains("sleet") {
        "🌨️"
    } else if text.contains("rain") || text.contains("drizzle") || text.contains("shower") {
        "🌧️"
    } else if text.contains("fog") || text.contains("mist") || text.contains("haze") {
        "🌫️"
    } else if text.contains("partly") || text.contains("mostly sunny") {
        "⛅"
    } else if text.contains("cloud") || text.contains("overcast") {
        "☁️"
    } else if text.contains("clear") || text.contains("sunny") {
        "☀️"
    } else {
        "🌡️"
    }
}

/// Degrees -> 16-point compass label, e.g. 229 -> "SW".
pub(super) fn compass_direction(degrees: f64) -> String {
    const POINTS: [&str; 16] = [
        "N", "NNE", "NE", "ENE", "E", "ESE", "SE", "SSE", "S", "SSW", "SW", "WSW", "W", "WNW",
        "NW", "NNW",
    ];
    let index = ((degrees.rem_euclid(360.0) / 22.5).round() as usize) % 16;
    POINTS[index].to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_open_meteo_new_york_response() {
        let value = json!({
            "current": {
                "time": "2026-12-20T21:45",
                "temperature_2m": 40.8,
                "relative_humidity_2m": 64,
                "apparent_temperature": 32.9,
                "is_day": 0,
                "weather_code": 1,
                "wind_speed_10m": 8.7,
                "wind_direction_10m": 229,
                "pressure_msl": 1012.6
            }
        });
        let report = parse_open_meteo(&value).expect("valid Open-Meteo payload");
        assert_eq!(report.location, "New York");
        assert_eq!(report.summary(), "New York: 41°F (5°C) · Mainly clear");
        assert!(
            report.details().contains("Feels like 33°F"),
            "{}",
            report.details()
        );
        assert!(report.details().contains("Humidity 64%"));
        assert!(report.details().contains("Wind 9 mph SW"));
        assert_eq!(report.observed_at.as_deref(), Some("21:45"));
    }

    #[test]
    fn parses_wttr_fallback_response() {
        let value = json!({
            "current_condition": [{
                "temp_F": "40",
                "temp_C": "5",
                "FeelsLikeF": "36",
                "humidity": "66",
                "weatherDesc": [{"value": "Cloudy "}],
                "windspeedMiles": "6",
                "winddir16Point": "WSW",
                "pressure": "1013",
                "observation_time": "12:55 AM"
            }]
        });
        let report = parse_wttr(&value).expect("valid wttr.in payload");
        assert_eq!(report.headline(), "40°F (5°C) · Cloudy");
        assert_eq!(report.wind_direction.as_deref(), Some("WSW"));
    }

    #[test]
    fn rejects_payloads_without_a_temperature() {
        assert!(parse_open_meteo(&json!({})).is_err());
        assert!(parse_wttr(&json!({"current_condition": []})).is_err());
    }

    #[test]
    fn converts_wind_direction_to_compass_points() {
        assert_eq!(compass_direction(0.0), "N");
        assert_eq!(compass_direction(90.0), "E");
        assert_eq!(compass_direction(229.0), "SW");
        assert_eq!(compass_direction(360.0), "N");
    }
}
