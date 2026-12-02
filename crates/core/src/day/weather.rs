//! Open-Meteo's forecast and city search, which need no key.

use serde::{Deserialize, Serialize};

use super::Error;

const NAME_LIMIT: usize = 80;
const NEXT_HOURS: usize = 5;

/// A named point on the globe.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "Fields")]
pub struct DayPlace {
    name: String,
    latitude: f64,
    longitude: f64,
}

#[derive(Deserialize)]
struct Fields {
    name: String,
    latitude: f64,
    longitude: f64,
}

impl TryFrom<Fields> for DayPlace {
    type Error = Error;

    fn try_from(fields: Fields) -> Result<Self, Error> {
        Self::new(&fields.name, fields.latitude, fields.longitude).ok_or(Error::Malformed)
    }
}

impl DayPlace {
    /// A trimmed name of up to 80 characters on a real latitude and longitude.
    pub fn new(name: &str, latitude: f64, longitude: f64) -> Option<Self> {
        let name: String = name.trim().chars().take(NAME_LIMIT).collect();
        let name = name.trim_end();
        ((-90.0..=90.0).contains(&latitude)
            && (-180.0..=180.0).contains(&longitude)
            && !name.is_empty())
        .then(|| Self {
            name: name.to_owned(),
            latitude,
            longitude,
        })
    }

    pub fn name(&self) -> &str {
        &self.name
    }
}

/// The search for a typed city, cut to a place name's length; `None` when nothing was typed.
pub fn search_url(city: &str) -> Option<String> {
    let city: String = city.trim().chars().take(NAME_LIMIT).collect();
    if city.is_empty() {
        return None;
    }
    url::Url::parse_with_params(
        "https://geocoding-api.open-meteo.com/v1/search",
        [
            ("name", city.as_str()),
            ("count", "1"),
            ("language", "en"),
            ("format", "json"),
        ],
    )
    .ok()
    .map(String::from)
}

pub fn forecast_url(place: &DayPlace) -> String {
    format!(
        "https://api.open-meteo.com/v1/forecast?latitude={:.4}&longitude={:.4}\
         &current=temperature_2m,weather_code,is_day&hourly=temperature_2m,weather_code,is_day\
         &forecast_hours=7&timeformat=unixtime",
        place.latitude, place.longitude
    )
}

#[derive(Deserialize)]
struct Search {
    results: Option<Vec<Fields>>,
}

/// The first place a search found.
pub fn parse_place(body: &[u8]) -> Result<DayPlace, Error> {
    let search: Search = serde_json::from_slice(body).map_err(|_| Error::Malformed)?;
    let first = search
        .results
        .and_then(|results| results.into_iter().next())
        .ok_or(Error::NotFound)?;
    DayPlace::try_from(first)
}

/// The sky by its WMO weather code.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Condition {
    Clear,
    MostlyClear,
    PartlyCloudy,
    Cloudy,
    Fog,
    Drizzle,
    Rain,
    FreezingRain,
    Snow,
    Showers,
    Thunderstorm,
    Unknown,
}

impl Condition {
    pub fn from_wmo(code: i64) -> Self {
        match code {
            0 => Self::Clear,
            1 => Self::MostlyClear,
            2 => Self::PartlyCloudy,
            3 => Self::Cloudy,
            45 | 48 => Self::Fog,
            51 | 53 | 55 => Self::Drizzle,
            56 | 57 | 66 | 67 => Self::FreezingRain,
            61 | 63 | 65 => Self::Rain,
            71 | 73 | 75 | 77 | 85 | 86 => Self::Snow,
            80..=82 => Self::Showers,
            95 | 96 | 99 => Self::Thunderstorm,
            _ => Self::Unknown,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Clear => "Clear",
            Self::MostlyClear => "Mostly Clear",
            Self::PartlyCloudy => "Partly Cloudy",
            Self::Cloudy => "Cloudy",
            Self::Fog => "Fog",
            Self::Drizzle => "Drizzle",
            Self::Rain => "Rain",
            Self::FreezingRain => "Freezing Rain",
            Self::Snow => "Snow",
            Self::Showers => "Showers",
            Self::Thunderstorm => "Thunderstorm",
            Self::Unknown => "Unknown",
        }
    }

    /// The SF Symbol drawn for it, by day or by night.
    pub fn symbol(self, is_day: bool) -> &'static str {
        match (self, is_day) {
            (Self::Clear, true) => "sun.max.fill",
            (Self::Clear, false) => "moon.stars.fill",
            (Self::MostlyClear | Self::PartlyCloudy, true) => "cloud.sun.fill",
            (Self::MostlyClear | Self::PartlyCloudy, false) => "cloud.moon.fill",
            (Self::Cloudy, _) => "cloud.fill",
            (Self::Fog, _) => "cloud.fog.fill",
            (Self::Drizzle, _) => "cloud.drizzle.fill",
            (Self::Rain, _) => "cloud.rain.fill",
            (Self::FreezingRain, _) => "cloud.sleet.fill",
            (Self::Snow, _) => "cloud.snow.fill",
            (Self::Showers, _) => "cloud.heavyrain.fill",
            (Self::Thunderstorm, _) => "cloud.bolt.rain.fill",
            (Self::Unknown, _) => "questionmark",
        }
    }
}

/// A rounded temperature in the user's unit: `22°`.
pub fn degrees_str(celsius: f64, fahrenheit: bool) -> String {
    let value = if fahrenheit {
        celsius * 9.0 / 5.0 + 32.0
    } else {
        celsius
    };
    // `+ 0.0` turns a rounded -0 into 0.
    format!("{}°", value.round() + 0.0)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hour {
    pub unix: i64,
    pub celsius: f64,
    pub condition: Condition,
    pub is_day: bool,
}

impl Hour {
    fn read(
        time: f64,
        celsius: Option<f64>,
        code: Option<f64>,
        is_day: Option<f64>,
    ) -> Option<Self> {
        let celsius = celsius.filter(|value| (-100.0..=100.0).contains(value))?;
        // Past 1e12 seconds is no date this page will see, and would not fit an i64 as f64.
        (time.is_finite() && time > 0.0 && time < 1e12).then(|| Self {
            unix: time as i64,
            celsius,
            condition: code
                .filter(|code| code.is_finite())
                .map_or(Condition::Unknown, |code| Condition::from_wmo(code as i64)),
            is_day: is_day != Some(0.0),
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Weather {
    pub current: Hour,
    /// Up to five hours after `current`, earliest first.
    pub next: Vec<Hour>,
}

#[derive(Deserialize)]
struct Forecast {
    current: Current,
    hourly: Hourly,
}

#[derive(Deserialize)]
struct Current {
    time: f64,
    temperature_2m: Option<f64>,
    weather_code: Option<f64>,
    is_day: Option<f64>,
}

#[derive(Deserialize)]
struct Hourly {
    time: Vec<f64>,
    temperature_2m: Vec<Option<f64>>,
    weather_code: Vec<Option<f64>>,
    is_day: Vec<Option<f64>>,
}

/// The current conditions and the next five hours; an hour Open-Meteo has no value for is left
/// out.
pub fn parse_weather(body: &[u8]) -> Result<Weather, Error> {
    let forecast: Forecast = serde_json::from_slice(body).map_err(|_| Error::Malformed)?;
    let Current {
        time,
        temperature_2m,
        weather_code,
        is_day,
    } = forecast.current;
    let current = Hour::read(time, temperature_2m, weather_code, is_day).ok_or(Error::Malformed)?;
    let hourly = forecast.hourly;
    let count = hourly.time.len();
    if [
        hourly.temperature_2m.len(),
        hourly.weather_code.len(),
        hourly.is_day.len(),
    ] != [count; 3]
    {
        return Err(Error::Malformed);
    }
    let mut next: Vec<Hour> = (0..count)
        .filter_map(|index| {
            Hour::read(
                hourly.time[index],
                hourly.temperature_2m[index],
                hourly.weather_code[index],
                hourly.is_day[index],
            )
        })
        .filter(|hour| hour.unix > current.unix)
        .collect();
    next.sort_by_key(|hour| hour.unix);
    next.dedup_by_key(|hour| hour.unix);
    next.truncate(NEXT_HOURS);
    Ok(Weather { current, next })
}
