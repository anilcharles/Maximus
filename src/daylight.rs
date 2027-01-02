//! Where the sun is at a place on earth, on a date and at a time, as architects need it to see how
//! light falls into a building.

use jiff::{
    civil::{Date, date},
    tz::TimeZone,
};
use serde::{Deserialize, Serialize};

/// A city, and where it is: north and east, in degrees. Then its time zone, and how many hours that is
/// ahead of UTC in winter, for computers that don't know time zones.
pub type City = (&'static str, f32, f32, &'static str, f32);

pub const CITIES: [City; 38] = [
    ("Amsterdam", 52.37, 4.9, "Europe/Amsterdam", 1.0),
    ("Athens", 37.98, 23.73, "Europe/Athens", 2.0),
    ("Auckland", -36.85, 174.76, "Pacific/Auckland", 12.0),
    ("Bangkok", 13.76, 100.5, "Asia/Bangkok", 7.0),
    ("Barcelona", 41.39, 2.17, "Europe/Madrid", 1.0),
    ("Beijing", 39.9, 116.41, "Asia/Shanghai", 8.0),
    ("Berlin", 52.52, 13.4, "Europe/Berlin", 1.0),
    (
        "Buenos Aires",
        -34.6,
        -58.38,
        "America/Argentina/Buenos_Aires",
        -3.0,
    ),
    ("Cairo", 30.04, 31.24, "Africa/Cairo", 2.0),
    ("Cape Town", -33.92, 18.42, "Africa/Johannesburg", 2.0),
    ("Chicago", 41.88, -87.63, "America/Chicago", -6.0),
    ("Copenhagen", 55.68, 12.57, "Europe/Copenhagen", 1.0),
    ("Delhi", 28.61, 77.21, "Asia/Kolkata", 5.5),
    ("Dubai", 25.2, 55.27, "Asia/Dubai", 4.0),
    ("Hamburg", 53.55, 9.99, "Europe/Berlin", 1.0),
    ("Hong Kong", 22.32, 114.17, "Asia/Hong_Kong", 8.0),
    ("Istanbul", 41.01, 28.98, "Europe/Istanbul", 3.0),
    ("Jakarta", -6.21, 106.85, "Asia/Jakarta", 7.0),
    ("Lagos", 6.52, 3.38, "Africa/Lagos", 1.0),
    ("Lisbon", 38.72, -9.14, "Europe/Lisbon", 0.0),
    ("London", 51.51, -0.13, "Europe/London", 0.0),
    ("Los Angeles", 34.05, -118.24, "America/Los_Angeles", -8.0),
    ("Madrid", 40.42, -3.7, "Europe/Madrid", 1.0),
    ("Mexico City", 19.43, -99.13, "America/Mexico_City", -6.0),
    ("Milan", 45.46, 9.19, "Europe/Rome", 1.0),
    ("Mumbai", 19.08, 72.88, "Asia/Kolkata", 5.5),
    ("Munich", 48.14, 11.58, "Europe/Berlin", 1.0),
    ("Nairobi", -1.29, 36.82, "Africa/Nairobi", 3.0),
    ("New York", 40.71, -74.01, "America/New_York", -5.0),
    ("Oslo", 59.91, 10.75, "Europe/Oslo", 1.0),
    ("Paris", 48.86, 2.35, "Europe/Paris", 1.0),
    ("São Paulo", -23.55, -46.63, "America/Sao_Paulo", -3.0),
    ("Seoul", 37.57, 126.98, "Asia/Seoul", 9.0),
    ("Singapore", 1.35, 103.82, "Asia/Singapore", 8.0),
    ("Stockholm", 59.33, 18.07, "Europe/Stockholm", 1.0),
    ("Sydney", -33.87, 151.21, "Australia/Sydney", 10.0),
    ("Tokyo", 35.68, 139.69, "Asia/Tokyo", 9.0),
    ("Vienna", 48.21, 16.37, "Europe/Vienna", 1.0),
];

const YEARS: std::ops::RangeInclusive<i16> = 1900..=2200;
/// Its upper edge is seen this far below the horizon, in degrees, because the air bends its light.
const RISES: f64 = -0.833;

/// What decides where a `Shape::Sun` is, if it isn't turned by hand.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Daylight {
    /// One of `CITIES`, which has the next three. Nothing for another place.
    pub city: Option<String>,
    /// North of the equator and east of Greenwich, in degrees.
    pub latitude: f32,
    pub longitude: f32,
    /// How many hours its clocks are ahead of UTC.
    pub utc_offset: f32,
    pub year: i16,
    pub month: i8,
    pub day: i8,
    /// What the clocks there show: 15.5 is half past three in the afternoon.
    pub hour: f32,
    /// Where north is in the scene, in degrees clockwise from -z as seen from above.
    pub north: f32,
}

impl Default for Daylight {
    fn default() -> Self {
        Self {
            city: Some("Berlin".into()),
            latitude: 52.52,
            longitude: 13.4,
            utc_offset: 1.0,
            year: 2027,
            month: 6,
            day: 21,
            hour: 15.0,
            north: 0.0,
        }
    }
}

impl Daylight {
    pub fn check(&self) -> Result<(), String> {
        let known = self.city.as_ref().is_none_or(|name| city(name).is_some());
        let numbers = [
            (self.latitude, 90.0),
            (self.longitude, 180.0),
            (self.utc_offset, 14.0),
            (self.north, 360.0),
        ];
        let in_range = numbers
            .iter()
            .all(|(number, most)| number.is_finite() && number.abs() <= *most);
        let is_time = YEARS.contains(&self.year)
            && Date::new(self.year, self.month, self.day).is_ok()
            && (0.0..=24.0).contains(&self.hour);
        match known && in_range && is_time {
            true => Ok(()),
            false => Err("has a sun at an impossible place or time".into()),
        }
    }

    fn date(&self) -> Date {
        Date::new(self.year, self.month, self.day).unwrap_or(date(2027, 6, 21))
    }

    /// The day of the year, from 1.
    pub fn day_of_year(&self) -> i16 {
        self.date().day_of_year()
    }

    pub fn set_day_of_year(&mut self, day: i16) {
        let first = date(self.year, 1, 1);
        let day = day.clamp(1, first.days_in_year());
        let found = first.checked_add(jiff::Span::new().days(day - 1));
        let found = found.unwrap_or(first);
        (self.month, self.day) = (found.month(), found.day());
    }

    /// Like `21 June`.
    pub fn day_name(&self) -> String {
        self.date().strftime("%-d %B").to_string()
    }

    /// Takes over where a city is. Its clocks are looked up for each time.
    pub fn go_to(&mut self, name: &str) {
        if let Some((name, latitude, longitude, ..)) = city(name) {
            self.city = Some((*name).into());
            (self.latitude, self.longitude) = (*latitude, *longitude);
            self.utc_offset = self.offset();
        }
    }

    /// Keeps the place, so that it can be changed.
    pub fn leave_city(&mut self) {
        self.utc_offset = self.offset();
        self.city = None;
    }

    /// How many hours the clocks are ahead of UTC then, with summer time.
    pub fn offset(&self) -> f32 {
        let Some((.., zone, usual)) = self.city.as_deref().and_then(city) else {
            return self.utc_offset;
        };
        let found = TimeZone::get(zone).ok().and_then(|zone| {
            let hour = self.hour.clamp(0.0, 23.0) as i8;
            let time = self.date().at(hour, 0, 0, 0);
            let zoned = time.to_zoned_datetime(zone).ok()?;
            Some(zoned.offset().seconds() as f32 / 3600.0)
        });
        found.unwrap_or(*usual)
    }

    /// How high the sun is at an hour, and where around the horizon: 0 is north and 90 is east. In
    /// degrees.
    fn sun_at(&self, hour: f32, offset: f32) -> (f64, f64) {
        let days = f64::from(self.date().duration_since(date(2000, 1, 1)).as_hours() as i32) / 24.0;
        // Since noon of the first day of 2000, in Greenwich.
        let days = days - 0.5 + (f64::from(hour) - f64::from(offset)) / 24.0;
        sun(days, self.latitude.into(), self.longitude.into())
    }

    /// The same for the time that is set, as `Object::set_sun` takes it.
    pub fn sun(&self) -> (f32, f32) {
        let (height, compass) = self.sun_at(self.hour, self.offset());
        // `set_sun` counts from +z, the other way around than a compass.
        let around = 180.0 - compass - f64::from(self.north);
        (height as f32, around.rem_euclid(360.0) as f32)
    }

    /// When the sun rises and sets that day, in hours. Nothing where it stays up or down.
    pub fn rise_and_set(&self) -> Option<[f32; 2]> {
        let offset = self.offset();
        let is_up = |minute: i32| self.sun_at(minute as f32 / 60.0, offset).0 > RISES;
        let minutes = 1..24 * 60;
        let rise = minutes.clone().find(|&m| is_up(m) && !is_up(m - 1))?;
        let set = minutes.clone().find(|&m| !is_up(m) && is_up(m - 1))?;
        Some([rise, set].map(|minute| minute as f32 / 60.0))
    }
}

pub fn city(name: &str) -> Option<&'static City> {
    CITIES.iter().find(|(known, ..)| *known == name)
}

/// Like `15:30`.
pub fn clock(hour: f32) -> String {
    let minutes = (hour * 60.0).round() as i32;
    format!("{:02}:{:02}", minutes / 60, minutes % 60)
}

/// The low-precision formulas of the Astronomical Almanac, which are right to about a hundredth of a
/// degree until 2050. `days` is since noon of 1 January 2000 in Greenwich. Without what the air bends.
fn sun(days: f64, latitude: f64, longitude: f64) -> (f64, f64) {
    let mean = 280.460 + 0.985_647_4 * days;
    let anomaly = (357.528 + 0.985_600_3 * days).to_radians();
    let along = (mean + 1.915 * anomaly.sin() + 0.020 * (2.0 * anomaly).sin()).to_radians();
    let tilt = (23.439 - 0.000_000_4 * days).to_radians();
    let right = (tilt.cos() * along.sin()).atan2(along.cos());
    let up = (tilt.sin() * along.sin()).asin();
    // How far the earth has turned.
    let turn = (280.460_618_37 + 360.985_647_366_29 * days + longitude).to_radians();
    let (hour, latitude) = (turn - right, latitude.to_radians());
    let height = (latitude.sin() * up.sin() + latitude.cos() * up.cos() * hour.cos()).asin();
    let east = -up.cos() * hour.sin();
    let north = up.sin() * latitude.cos() - up.cos() * latitude.sin() * hour.cos();
    (
        height.to_degrees(),
        east.atan2(north).to_degrees().rem_euclid(360.0),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(name: &str, (month, day): (i8, i8), hour: f32) -> Daylight {
        let mut found = Daylight {
            month,
            day,
            hour,
            ..Daylight::default()
        };
        found.go_to(name);
        found.check().unwrap();
        found
    }

    /// Worked out by the Python package astral 3.2, which follows NOAA's solar calculator.
    #[test]
    fn the_sun_is_where_it_really_is() {
        for (name, day, hour, height, compass, rise, set) in [
            ("Berlin", (6, 21), 15.0, 53.977, 226.996, "04:43", "21:32"),
            ("New York", (12, 21), 9.5, 17.648, 145.522, "07:16", "16:31"),
            ("Sydney", (12, 21), 17.0, 35.605, 263.772, "05:40", "20:05"),
            (
                "Singapore",
                (3, 21),
                13.0,
                86.763,
                111.897,
                "07:08",
                "19:15",
            ),
            ("Tokyo", (10, 3), 7.0, 15.676, 106.579, "05:37", "17:22"),
        ] {
            let daylight = at(name, day, hour);
            let (up, around) = daylight.sun_at(hour, daylight.offset());
            assert!((up - height).abs() < 0.05, "{name}: {up}");
            // Close to straight up, a small error turns it far.
            let close = 0.05 / height.to_radians().cos();
            assert!((around - compass).abs() < close, "{name}: {around}");
            let found = daylight.rise_and_set().unwrap();
            for (found, real) in found.into_iter().zip([rise, set]) {
                let (hours, minutes) = real.split_once(':').unwrap();
                let real = hours.parse::<f32>().unwrap() + minutes.parse::<f32>().unwrap() / 60.0;
                assert!(
                    (found - real).abs() < 2.1 / 60.0,
                    "{name}: {}",
                    clock(found)
                );
            }
        }
    }

    #[test]
    fn clocks_know_summer_time() {
        assert_eq!(at("Berlin", (1, 10), 12.0).offset(), 1.0);
        assert_eq!(at("Berlin", (7, 10), 12.0).offset(), 2.0);
        let mut elsewhere = at("Berlin", (7, 10), 12.0);
        let before = elsewhere.sun();
        elsewhere.leave_city();
        assert_eq!(elsewhere.utc_offset, 2.0);
        assert_eq!(elsewhere.sun(), before);
    }

    #[test]
    fn north_turns_the_scene() {
        // At noon, the sun is in the south, which is +z if nothing is turned.
        let mut daylight = at("London", (3, 21), 12.1);
        let (_, around) = daylight.sun();
        assert!(!(4.0..=356.0).contains(&around), "{around}");
        // With north at +x, south is at -x.
        daylight.north = 90.0;
        assert!((daylight.sun().1 - 270.0).abs() < 4.0);
        // The morning sun is in the east, which is +x.
        let morning = at("London", (3, 21), 7.0);
        assert!((morning.sun().1 - 90.0).abs() < 15.0);
    }

    #[test]
    fn days_are_counted_through_the_year() {
        let mut daylight = Daylight::default();
        assert_eq!(daylight.day_of_year(), 172);
        assert_eq!(daylight.day_name(), "21 June");
        daylight.set_day_of_year(365);
        assert_eq!((daylight.month, daylight.day), (12, 31));
        daylight.set_day_of_year(1);
        assert_eq!(daylight.day_name(), "1 January");
        daylight.month = 2;
        daylight.day = 30;
        assert!(daylight.check().is_err());
    }

    #[test]
    fn the_sun_stays_up_in_the_far_north() {
        let mut daylight = at("Oslo", (6, 21), 0.5);
        daylight.leave_city();
        daylight.latitude = 75.0;
        assert_eq!(daylight.rise_and_set(), None);
        assert!(daylight.sun().0 > 0.0);
    }
}
