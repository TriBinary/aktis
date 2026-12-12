//! The sun's position from a place, a date and a time (M12 task 7): Meeus's low-accuracy
//! formulas (*Astronomical Algorithms*, 2nd ed., chapters 7, 25 and 28): the sun's apparent
//! longitude, declination and the equation of time, good to about 0.01°, far below what a
//! render shows. Implemented from the book's formulas. Also the moon phase from the mean
//! lunar month (M12 task 10).

/// Julian day of `year-month-day` at `hours` UT (Meeus 7.1, Gregorian calendar).
pub fn julian_day(year: i32, month: u32, day: u32, hours: f64) -> f64 {
    let (y, m) = if month <= 2 {
        (f64::from(year - 1), f64::from(month + 12))
    } else {
        (f64::from(year), f64::from(month))
    };
    let a = (y / 100.0).floor();
    let b = 2.0 - a + (a / 4.0).floor();
    (365.25 * (y + 4716.0)).floor() + (30.6001 * (m + 1.0)).floor() + f64::from(day) + b - 1524.5
        + hours / 24.0
}

/// The sun's apparent declination (degrees) and the equation of time (minutes, apparent
/// minus mean solar time) at Julian day `jd`.
pub fn declination_and_equation_of_time(jd: f64) -> (f64, f64) {
    let t = (jd - 2_451_545.0) / 36_525.0;
    let l0 = (280.466_46 + t * (36_000.769_83 + t * 0.000_303_2)).rem_euclid(360.0);
    let m = 357.529_11 + t * (35_999.050_29 - t * 0.000_153_7);
    let e = 0.016_708_634 - t * (0.000_042_037 + t * 0.000_000_126_7);
    let mr = m.to_radians();
    let c = (1.914_602 - t * (0.004_817 + t * 0.000_014)) * mr.sin()
        + (0.019_993 - t * 0.000_101) * (2.0 * mr).sin()
        + 0.000_289 * (3.0 * mr).sin();
    let omega = (125.04 - 1934.136 * t).to_radians();
    let lambda = (l0 + c - 0.005_69 - 0.004_78 * omega.sin()).to_radians();
    let eps0 =
        23.0 + (26.0 + (21.448 - t * (46.815 + t * (0.000_59 - t * 0.001_813))) / 60.0) / 60.0;
    let eps = (eps0 + 0.002_56 * omega.cos()).to_radians();
    let declination = (eps.sin() * lambda.sin()).asin().to_degrees();
    // Equation of time (Meeus 28.3), with the mean obliquity as the book does.
    let y = (eps0.to_radians() / 2.0).tan().powi(2);
    let l0r = l0.to_radians();
    let eq = y * (2.0 * l0r).sin() - 2.0 * e * mr.sin()
        + 4.0 * e * y * mr.sin() * (2.0 * l0r).cos()
        - 0.5 * y * y * (4.0 * l0r).sin()
        - 1.25 * e * e * (2.0 * mr).sin();
    (declination, eq.to_degrees() * 4.0)
}

/// The UTC offset (hours) of a place's time: its longitude's 15° zone, rounded.
pub fn zone_offset(longitude: f64) -> f64 {
    (longitude / 15.0).round()
}

/// `(azimuth, altitude)` in degrees of the sun seen from `latitude`, `longitude` (degrees,
/// north and east positive) on `year-month-day` at `hours` of the longitude's zone time
/// ([`zone_offset`]). Azimuth is a compass bearing (0 north, 90 east); refraction isn't
/// added.
pub fn position(
    latitude: f64,
    longitude: f64,
    (year, month, day): (i32, u32, u32),
    hours: f64,
) -> (f64, f64) {
    let ut = hours - zone_offset(longitude);
    let jd = julian_day(year, month, day, ut);
    let (dec, eq) = declination_and_equation_of_time(jd);
    // True solar time in minutes, then the hour angle (0 at noon, positive in the afternoon).
    let solar_minutes = ut * 60.0 + eq + 4.0 * longitude;
    let h = (solar_minutes / 4.0 - 180.0).to_radians();
    let (phi, d) = (latitude.to_radians(), dec.to_radians());
    let altitude = (phi.sin() * d.sin() + phi.cos() * d.cos() * h.cos())
        .clamp(-1.0, 1.0)
        .asin();
    // Measured from south towards west, then turned into a bearing from north.
    let from_south = h.sin().atan2(h.cos() * phi.sin() - d.tan() * phi.cos());
    let azimuth = (from_south.to_degrees() + 180.0).rem_euclid(360.0);
    (azimuth, altitude.to_degrees())
}

/// Mean length of the lunar month (new moon to new moon), in days.
pub const SYNODIC_MONTH: f64 = 29.530_588_853;

/// Julian day of a mean new moon: 2000 January 6, 18:14 UT (Meeus, chapter 49).
const NEW_MOON_JD: f64 = 2_451_550.1;

/// Days since the last mean new moon at Julian day `jd` (0 up to [`SYNODIC_MONTH`]).
pub fn moon_age(jd: f64) -> f64 {
    (jd - NEW_MOON_JD).rem_euclid(SYNODIC_MONTH)
}

/// Minecraft's moon phase (0 full, 1 waning gibbous, 2 last quarter, 3 waning crescent,
/// 4 new, 5 waxing crescent, 6 first quarter, 7 waxing gibbous) at a clock time `hours`
/// on a date, in the time zone of `longitude` (as [`position`]): the mean lunar month cut
/// into eight phases centred on the named ones (good to about half a day).
pub fn moon_phase(longitude: f64, (year, month, day): (i32, u32, u32), hours: f64) -> u8 {
    let jd = julian_day(year, month, day, hours - zone_offset(longitude));
    let eighths = (moon_age(jd) / SYNODIC_MONTH * 8.0).round() as u8;
    (eighths + 4) % 8
}

/// Parses `YYYY-MM-DD` (a real calendar date), `None` otherwise.
pub fn parse_date(text: &str) -> Option<(i32, u32, u32)> {
    let mut parts = text.trim().splitn(3, '-');
    let year: i32 = parts.next()?.parse().ok()?;
    let month: u32 = parts.next()?.parse().ok()?;
    let day: u32 = parts.next()?.parse().ok()?;
    (1..=12)
        .contains(&month)
        .then(|| days_in_month(year, month))
        .filter(|&n| (1..=n).contains(&day))
        .map(|_| (year, month, day))
}

/// Days in `month` of `year` (Gregorian).
pub fn days_in_month(year: i32, month: u32) -> u32 {
    match month {
        2 if (year % 4 == 0 && year % 100 != 0) || year % 400 == 0 => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moon_phases_match_published_dates() {
        // January 2024 (UT): new moon on the 11th 11:57, first quarter on the 18th 03:53,
        // full moon on the 25th 17:54, last quarter on February 2nd 23:18.
        assert_eq!(moon_phase(0.0, (2024, 1, 11), 12.0), 4);
        assert_eq!(moon_phase(0.0, (2024, 1, 18), 4.0), 6);
        assert_eq!(moon_phase(0.0, (2024, 1, 25), 18.0), 0);
        assert_eq!(moon_phase(0.0, (2024, 2, 2), 23.0), 2);
        // In between: waxing crescent, waxing gibbous, waning gibbous, waning crescent.
        assert_eq!(moon_phase(0.0, (2024, 1, 14), 20.0), 5);
        assert_eq!(moon_phase(0.0, (2024, 1, 21), 23.0), 7);
        assert_eq!(moon_phase(0.0, (2024, 1, 29), 20.0), 1);
        assert_eq!(moon_phase(0.0, (2024, 2, 6), 12.0), 3);
        // Clock time is in the longitude's zone: 03:00 at 150° E is 17:00 UT the day before.
        assert_eq!(moon_phase(150.0, (2024, 1, 26), 3.0), 0);
        assert!((moon_age(2_451_550.1)).abs() < 1e-9);
    }

    #[test]
    fn julian_days_match_meeus() {
        // Meeus examples 7.a and 7.b.
        assert_eq!(julian_day(1957, 10, 4, 0.81 * 24.0), 2_436_116.31);
        assert_eq!(julian_day(2000, 1, 1, 12.0), 2_451_545.0);
        assert_eq!(julian_day(1987, 1, 27, 0.0), 2_446_822.5);
        assert_eq!(julian_day(1988, 6, 19, 12.0), 2_447_332.0);
    }

    #[test]
    fn declination_and_equation_of_time_match_meeus() {
        // Example 25.a: 1992 October 13.0 TD, δ = −7.78507° (high accuracy; the low
        // accuracy method gives −7°47′); example 28.b: E = 13m 42.6s.
        let jd = julian_day(1992, 10, 13, 0.0);
        assert_eq!(jd, 2_448_908.5);
        let (dec, eq) = declination_and_equation_of_time(jd);
        assert!((dec - -7.785_07).abs() < 0.005, "δ = {dec}");
        assert!((eq - (13.0 + 42.6 / 60.0)).abs() < 0.05, "E = {eq} min");
    }

    #[test]
    fn noon_sunrise_and_hemispheres() {
        // Greenwich at the June solstice, 12:00 GMT: south, 90 − 51.48 + 23.44 up.
        let (az, alt) = position(51.48, 0.0, (2026, 6, 21), 12.0);
        assert!((alt - 61.96).abs() < 0.2, "{alt}");
        assert!((az - 180.0).abs() < 2.0, "{az}");
        // The equator at the March equinox: rises in the east around 06:07, overhead at
        // noon, sets in the west.
        let (az, alt) = position(0.0, 0.0, (2026, 3, 20), 6.12);
        assert!(alt.abs() < 1.0 && (az - 90.0).abs() < 1.0, "{az} {alt}");
        let (_, alt) = position(0.0, 0.0, (2026, 3, 20), 12.12);
        assert!(alt > 89.0, "{alt}");
        let (az, _) = position(0.0, 0.0, (2026, 3, 20), 17.0);
        assert!((az - 270.0).abs() < 2.0, "{az}");
        // Sydney in December: the noon sun stands in the north; midnight is below.
        let (az, alt) = position(-33.87, 151.21, (2026, 12, 21), 12.0);
        assert!((az < 30.0 || az > 330.0) && alt > 70.0, "{az} {alt}");
        assert!(position(-33.87, 151.21, (2026, 12, 21), 0.0).1 < -20.0);
        // The zone follows the longitude: 15° east, the same local clock time is noon.
        let (a1, _) = position(10.0, 15.0, (2026, 9, 1), 12.0);
        let (a2, _) = position(10.0, 0.0, (2026, 9, 1), 12.0);
        assert!((a1 - a2).abs() < 1.0);
    }

    #[test]
    fn dates_parse_only_real_days() {
        assert_eq!(parse_date("2026-06-21"), Some((2026, 6, 21)));
        assert_eq!(parse_date(" 2024-02-29 "), Some((2024, 2, 29)));
        assert_eq!(parse_date("2026-02-29"), None);
        assert_eq!(parse_date("2026-13-01"), None);
        assert_eq!(parse_date("21/06/2026"), None);
        assert_eq!(parse_date(""), None);
    }
}
