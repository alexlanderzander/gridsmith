//! Excel date serial numbers (1900 system), including its fictional 29 Feb 1900.

/// Days since 1970-01-01 for a proleptic Gregorian date.
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719468;
    let era = z.div_euclid(146097);
    let doe = z.rem_euclid(146097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = (if mp < 10 { mp + 3 } else { mp - 9 }) as u32;
    (yoe + era * 400 + (m <= 2) as i64, m, d)
}

const EPOCH: i64 = 25569; // serial of 1970-01-01
pub const MAX_SERIAL: f64 = 2958466.0; // first day after 9999-12-31

/// Serial for a date; months and days may overflow, as in DATE(2024,14,1).
pub fn serial(y: i64, m: i64, d: i64) -> Option<f64> {
    let months = y.checked_mul(12)?.checked_add(m - 1)?;
    let (y, m) = (months.div_euclid(12), months.rem_euclid(12) + 1);
    if !(1899..=9999).contains(&y) || d.abs() > 4_000_000 {
        return None;
    }
    let mut s = days_from_civil(y, m, 1) + d - 1 + EPOCH;
    if s < 61 {
        s -= 1;
    }
    (s >= 0 && (s as f64) < MAX_SERIAL).then_some(s as f64)
}

/// (year, month, day) for a serial number.
pub fn ymd(serial: f64) -> Option<(i64, u32, u32)> {
    if !(0.0..MAX_SERIAL).contains(&serial) {
        return None;
    }
    let s = serial.floor() as i64;
    match s {
        0 => Some((1900, 1, 0)),
        60 => Some((1900, 2, 29)),
        s if s < 60 => Some(civil_from_days(s + 1 - EPOCH)),
        s => Some(civil_from_days(s - EPOCH)),
    }
}

/// 0 = Sunday … 6 = Saturday.
pub fn weekday(serial: f64) -> u32 {
    (serial.floor() as i64 - 1).rem_euclid(7) as u32
}

pub fn days_in_month(y: i64, m: u32) -> u32 {
    match m {
        2 if (y % 4 == 0 && y % 100 != 0) || y % 400 == 0 => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// A date only if the day really exists.
pub fn valid(y: i64, m: u32, d: u32) -> Option<f64> {
    if !(1900..=9999).contains(&y) || !(1..=12).contains(&m) || d < 1 || d > days_in_month(y, m) {
        return None;
    }
    serial(y, m as i64, d as i64)
}

/// Current local time as a serial number, given the offset from UTC in minutes.
pub fn now(offset_minutes: i32) -> f64 {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0);
    (secs + offset_minutes as f64 * 60.0) / 86400.0 + EPOCH as f64
}

pub const MONTHS: [&str; 12] = [
    "January", "February", "March", "April", "May", "June", "July", "August", "September", "October",
    "November", "December",
];
pub const DAYS: [&str; 7] =
    ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_serials() {
        assert_eq!(serial(1900, 1, 1), Some(1.0));
        assert_eq!(serial(1900, 2, 28), Some(59.0));
        assert_eq!(serial(1900, 3, 1), Some(61.0));
        assert_eq!(serial(2024, 1, 1), Some(45292.0));
        assert_eq!(serial(2024, 14, 1), serial(2025, 2, 1));
        assert_eq!(ymd(45292.0), Some((2024, 1, 1)));
        assert_eq!(ymd(1.0), Some((1900, 1, 1)));
        assert_eq!(weekday(45292.0), 1); // a Monday
        for s in 61..80000 {
            let (y, m, d) = ymd(s as f64).unwrap();
            assert_eq!(serial(y, m as i64, d as i64), Some(s as f64));
        }
    }
}
