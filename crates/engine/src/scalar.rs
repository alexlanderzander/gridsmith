//! Functions that turn single values into a single value. Given ranges, they apply cell by cell.

use crate::date;
use crate::eval::{round_half_up, round_with, Res};
use crate::value::{ErrorKind, Value};

pub const SCALAR_FUNCTIONS: &[&str] = &[
    "ABS", "ACOS", "ASIN", "ATAN", "ATAN2", "CEILING", "CEILING.MATH", "CHAR", "CLEAN", "CODE", "CONCATENATE", "COS",
    "DATE", "DATEDIF", "DATEVALUE", "DAY", "DAYS", "DEGREES", "EDATE", "EOMONTH", "EVEN", "EXACT", "EXP", "FACT",
    "FIND", "FIXED", "FLOOR", "FLOOR.MATH", "FV", "GCD", "HOUR", "INT", "ISBLANK", "ISERR", "ISERROR", "ISEVEN",
    "ISLOGICAL", "ISNA", "ISNONTEXT", "ISNUMBER", "ISODD", "ISOWEEKNUM", "ISTEXT", "LCM", "LEFT", "LEN", "LN", "LOG",
    "LOG10", "LOWER", "MID", "MINUTE", "MOD", "MONTH", "MROUND", "N", "NOT", "NPER", "ODD", "PMT", "POWER", "PROPER",
    "PV", "QUOTIENT", "RADIANS", "REPLACE", "REPT", "RIGHT", "ROUND", "ROUNDDOWN", "ROUNDUP", "SEARCH", "SECOND",
    "SIGN", "SIN", "SQRT", "SUBSTITUTE", "T", "TAN", "TEXT", "TIME", "TIMEVALUE", "TRIM", "TRUNC", "UNICHAR",
    "UNICODE", "UPPER", "VALUE", "WEEKDAY", "WEEKNUM", "YEAR",
];

fn n(v: &[Value], i: usize) -> Res<f64> {
    v.get(i).ok_or(ErrorKind::Value)?.as_num()
}
fn n_or(v: &[Value], i: usize, default: f64) -> Res<f64> {
    v.get(i).map_or(Ok(default), |x| x.as_num())
}
fn t(v: &[Value], i: usize) -> Res<String> {
    v.get(i).ok_or(ErrorKind::Value)?.as_text()
}
fn text(s: impl Into<String>) -> Res<Value> {
    let s = s.into();
    // Excel's limit for text in one cell.
    if s.chars().count() > 32767 {
        return Err(ErrorKind::Value);
    }
    Ok(Value::Text(s))
}
fn num(x: f64) -> Res<Value> {
    Ok(Value::num(x))
}
fn yes(b: bool) -> Res<Value> {
    Ok(Value::Bool(b))
}
/// A character count or position argument.
fn count(x: f64, min: f64) -> Res<usize> {
    if x < min {
        return Err(ErrorKind::Value);
    }
    Ok(x.min(1e9) as usize)
}
fn ymd(x: f64) -> Res<(i64, u32, u32)> {
    date::ymd(x).ok_or(ErrorKind::Num)
}
/// Seconds into the day, rounded so 12:00 stored as 0.49999999 still reads as 12:00.
fn seconds(x: f64) -> Res<u32> {
    if x < 0.0 {
        return Err(ErrorKind::Num);
    }
    Ok(((x - x.floor()) * 86400.0).round() as u32 % 86400)
}
fn gcd(mut a: f64, mut b: f64) -> f64 {
    while b != 0.0 {
        (a, b) = (b, a % b);
    }
    a
}
fn add_months(d: f64, months: f64, end: bool) -> Res<Value> {
    let (y, m, day) = ymd(d)?;
    let total = y as f64 * 12.0 + m as f64 - 1.0 + months.trunc();
    if !(22800.0..120000.0).contains(&total) {
        return Err(ErrorKind::Num);
    }
    let (y, m) = (total as i64 / 12, (total as i64 % 12) as u32 + 1);
    let last = date::days_in_month(y, m);
    let day = if end { last } else { day.min(last) };
    num(date::serial(y, m as i64, day as i64).ok_or(ErrorKind::Num)?)
}

pub fn scalar_fn(name: &str, v: &[Value]) -> Res<Value> {
    // These inspect errors instead of passing them on.
    let first = v.first();
    match name {
        "ISBLANK" => return yes(first == Some(&Value::Empty)),
        "ISERROR" => return yes(matches!(first, Some(Value::Error(_)))),
        "ISNA" => return yes(first == Some(&Value::Error(ErrorKind::Na))),
        "ISERR" => return yes(matches!(first, Some(Value::Error(e)) if *e != ErrorKind::Na)),
        "ISNUMBER" => return yes(matches!(first, Some(Value::Number(_)))),
        "ISTEXT" => return yes(matches!(first, Some(Value::Text(_)))),
        "ISNONTEXT" => return yes(!matches!(first, Some(Value::Text(_)))),
        "ISLOGICAL" => return yes(matches!(first, Some(Value::Bool(_)))),
        _ => {}
    }
    if let Some(Value::Error(e)) = v.iter().find(|x| x.is_error()) {
        return Err(*e);
    }
    match name {
        // --- numbers ---
        "ABS" => num(n(v, 0)?.abs()),
        "SIGN" => {
            let x = n(v, 0)?;
            num(if x == 0.0 { 0.0 } else { x.signum() })
        }
        "INT" => num(n(v, 0)?.floor()),
        "ROUND" => num(round_half_up(n(v, 0)?, n(v, 1)? as i32)),
        "ROUNDUP" => num(round_with(n(v, 0)?, n(v, 1)? as i32, |x| (x * (1.0 - 1e-15)).ceil())),
        "ROUNDDOWN" => num(round_with(n(v, 0)?, n(v, 1)? as i32, |x| (x * (1.0 + 1e-15)).floor())),
        "TRUNC" => num(round_with(n(v, 0)?, n_or(v, 1, 0.0)? as i32, |x| (x * (1.0 + 1e-15)).floor())),
        "MOD" => {
            let (a, b) = (n(v, 0)?, n(v, 1)?);
            if b == 0.0 {
                return Err(ErrorKind::Div0);
            }
            num(a - b * (a / b).floor())
        }
        "QUOTIENT" => {
            let (a, b) = (n(v, 0)?, n(v, 1)?);
            if b == 0.0 {
                return Err(ErrorKind::Div0);
            }
            num((a / b).trunc())
        }
        "SQRT" => num(n(v, 0)?.sqrt()),
        "POWER" => {
            let (a, b) = (n(v, 0)?, n(v, 1)?);
            if a == 0.0 && b <= 0.0 {
                return Err(if b == 0.0 { ErrorKind::Num } else { ErrorKind::Div0 });
            }
            num(a.powf(b))
        }
        "EXP" => num(n(v, 0)?.exp()),
        "LN" => num(n(v, 0)?.ln()),
        "LOG10" => num(n(v, 0)?.log10()),
        "LOG" => {
            let (x, base) = (n(v, 0)?, n_or(v, 1, 10.0)?);
            num(if base == 10.0 { x.log10() } else { x.ln() / base.ln() })
        }
        "SIN" => num(n(v, 0)?.sin()),
        "COS" => num(n(v, 0)?.cos()),
        "TAN" => num(n(v, 0)?.tan()),
        "ASIN" => num(n(v, 0)?.asin()),
        "ACOS" => num(n(v, 0)?.acos()),
        "ATAN" => num(n(v, 0)?.atan()),
        "ATAN2" => {
            let (x, y) = (n(v, 0)?, n(v, 1)?);
            if x == 0.0 && y == 0.0 {
                return Err(ErrorKind::Div0);
            }
            num(y.atan2(x))
        }
        "DEGREES" => num(n(v, 0)?.to_degrees()),
        "RADIANS" => num(n(v, 0)?.to_radians()),
        "CEILING" | "FLOOR" | "CEILING.MATH" | "FLOOR.MATH" => {
            let (x, mut s) = (n(v, 0)?, n_or(v, 1, 1.0)?);
            if s == 0.0 {
                return num(0.0);
            }
            if name.ends_with(".MATH") {
                s = s.abs();
            } else if x > 0.0 && s < 0.0 {
                return Err(ErrorKind::Num);
            }
            // Clean up quotients like 0.3/0.1 = 2.9999999999999996.
            let q = round_half_up(x / s, 12);
            num(if name.starts_with('C') { q.ceil() } else { q.floor() } * s)
        }
        "MROUND" => {
            let (x, m) = (n(v, 0)?, n(v, 1)?);
            if x * m < 0.0 {
                return Err(ErrorKind::Num);
            }
            num(if m == 0.0 { 0.0 } else { round_half_up(x / m, 0) * m })
        }
        "EVEN" | "ODD" => {
            let x = n(v, 0)?;
            let a = x.abs().ceil();
            let want = (name == "ODD") as u8 as f64;
            let a = if a % 2.0 == want { a } else { a + 1.0 };
            num(if x < 0.0 { -a } else { a })
        }
        "ISEVEN" => yes(n(v, 0)?.trunc() % 2.0 == 0.0),
        "ISODD" => yes(n(v, 0)?.trunc() % 2.0 != 0.0),
        "FACT" => {
            let x = n(v, 0)?.floor();
            if !(0.0..=170.0).contains(&x) {
                return Err(ErrorKind::Num);
            }
            num((1..=x as u32).map(|i| i as f64).product())
        }
        "GCD" | "LCM" => {
            let mut acc = if name == "GCD" { 0.0 } else { 1.0 };
            for i in 0..v.len() {
                let x = n(v, i)?.trunc();
                if !(0.0..9e15).contains(&x) {
                    return Err(ErrorKind::Num);
                }
                acc = if name == "GCD" {
                    gcd(acc, x)
                } else if x == 0.0 {
                    0.0
                } else {
                    acc / gcd(acc, x) * x
                };
            }
            num(acc)
        }
        "NOT" => yes(!first.ok_or(ErrorKind::Value)?.as_bool()?),
        "N" => num(match first {
            Some(Value::Number(x)) => *x,
            Some(Value::Bool(true)) => 1.0,
            _ => 0.0,
        }),
        "T" => text(if let Some(Value::Text(s)) = first { s.clone() } else { String::new() }),

        // --- text ---
        "LEN" => num(t(v, 0)?.chars().count() as f64),
        "UPPER" => text(t(v, 0)?.to_uppercase()),
        "LOWER" => text(t(v, 0)?.to_lowercase()),
        "PROPER" => {
            let mut start = true;
            let mut out = String::new();
            for c in t(v, 0)?.chars() {
                if start {
                    out.extend(c.to_uppercase());
                } else {
                    out.extend(c.to_lowercase());
                }
                start = !c.is_alphabetic();
            }
            text(out)
        }
        "TRIM" => text(t(v, 0)?.split(' ').filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ")),
        "CLEAN" => text(t(v, 0)?.chars().filter(|c| *c >= ' ').collect::<String>()),
        "LEFT" | "RIGHT" => {
            let s: Vec<char> = t(v, 0)?.chars().collect();
            let k = count(n_or(v, 1, 1.0)?, 0.0)?.min(s.len());
            let part = if name == "LEFT" { &s[..k] } else { &s[s.len() - k..] };
            text(part.iter().collect::<String>())
        }
        "MID" => {
            let (start, len) = (count(n(v, 1)?, 1.0)?, count(n(v, 2)?, 0.0)?);
            text(t(v, 0)?.chars().skip(start - 1).take(len).collect::<String>())
        }
        "CONCATENATE" => {
            let parts = v.iter().map(|x| x.as_text()).collect::<Res<Vec<_>>>()?;
            text(parts.concat())
        }
        "EXACT" => yes(t(v, 0)? == t(v, 1)?),
        "REPT" => {
            let (s, k) = (t(v, 0)?, count(n(v, 1)?, 0.0)?);
            if s.len().saturating_mul(k) > 32767 * 4 {
                return Err(ErrorKind::Value);
            }
            text(s.repeat(k))
        }
        "SUBSTITUTE" => {
            let (s, old, new) = (t(v, 0)?, t(v, 1)?, t(v, 2)?);
            if old.is_empty() {
                return text(s);
            }
            if v.len() < 4 {
                return text(s.replace(&old, &new));
            }
            let k = count(n(v, 3)?, 1.0)?;
            let found = s.match_indices(&old).nth(k - 1).map(|(i, _)| i);
            text(match found {
                Some(i) => format!("{}{}{}", &s[..i], new, &s[i + old.len()..]),
                None => s,
            })
        }
        "REPLACE" => {
            let s: Vec<char> = t(v, 0)?.chars().collect();
            let a = (count(n(v, 1)?, 1.0)? - 1).min(s.len());
            let b = (a + count(n(v, 2)?, 0.0)?).min(s.len());
            text(s[..a].iter().collect::<String>() + &t(v, 3)? + &s[b..].iter().collect::<String>())
        }
        "FIND" | "SEARCH" => {
            let (mut what, mut within) = (t(v, 0)?, t(v, 1)?);
            let start = count(n_or(v, 2, 1.0)?, 1.0)?;
            if name == "SEARCH" {
                what = what.to_lowercase();
                within = within.to_lowercase();
            }
            let hay: Vec<char> = within.chars().collect();
            if start > hay.len() + 1 {
                return Err(ErrorKind::Value);
            }
            let wild = name == "SEARCH" && what.contains(['*', '?', '~']);
            let needle: Vec<char> = what.chars().collect();
            let prefix = wild.then(|| crate::criteria::Criteria::text(&format!("{what}*")));
            let hit = (start - 1..=hay.len()).find(|i| match &prefix {
                Some(p) => p.matches(&Value::Text(hay[*i..].iter().collect())),
                None => hay[*i..].starts_with(&needle),
            });
            num(hit.ok_or(ErrorKind::Value)? as f64 + 1.0)
        }
        "CHAR" | "UNICHAR" => {
            let c = n(v, 0)?;
            if c < 1.0 || (name == "CHAR" && c > 255.0) {
                return Err(ErrorKind::Value);
            }
            text(char::from_u32(c as u32).ok_or(ErrorKind::Value)?.to_string())
        }
        "CODE" | "UNICODE" => num(t(v, 0)?.chars().next().ok_or(ErrorKind::Value)? as u32 as f64),
        "VALUE" => num(n(v, 0)?),
        "TEXT" => {
            let fmt = crate::region::neutral_format(&t(v, 1)?);
            let x = match first {
                Some(Value::Text(s)) => crate::region::parse(s).map(Value::Number),
                Some(Value::Empty) => Some(Value::Number(0.0)),
                _ => None,
            };
            text(crate::format::display(x.as_ref().unwrap_or(&v[0]), &fmt).text)
        }
        "FIXED" => {
            let d = n_or(v, 1, 2.0)?.clamp(-15.0, 30.0) as i32;
            let plain = v.get(2).map_or(Ok(false), |x| x.as_bool())?;
            let zeros = "0".repeat(d.max(0) as usize);
            let fmt = format!("{}{}{}", if plain { "0" } else { "#,##0" }, if d > 0 { "." } else { "" }, zeros);
            text(crate::format::display(&Value::num(round_half_up(n(v, 0)?, d)), &fmt).text)
        }

        // --- dates ---
        "DATE" => {
            let (mut y, m, d) = (n(v, 0)?.trunc(), n(v, 1)?.trunc(), n(v, 2)?.trunc());
            if (0.0..1900.0).contains(&y) {
                y += 1900.0;
            }
            if !(0.0..10000.0).contains(&y) || m.abs() > 1e6 || d.abs() > 4e6 {
                return Err(ErrorKind::Num);
            }
            num(date::serial(y as i64, m as i64, d as i64).ok_or(ErrorKind::Num)?)
        }
        "TIME" => {
            let s = n(v, 0)?.trunc() * 3600.0 + n(v, 1)?.trunc() * 60.0 + n(v, 2)?.trunc();
            if s < 0.0 {
                return Err(ErrorKind::Num);
            }
            num(s / 86400.0 % 1.0)
        }
        "DATEVALUE" => num(n(v, 0)?.floor()),
        "TIMEVALUE" => num(n(v, 0)?.fract()),
        "YEAR" => num(ymd(n(v, 0)?)?.0 as f64),
        "MONTH" => num(ymd(n(v, 0)?)?.1 as f64),
        "DAY" => num(ymd(n(v, 0)?)?.2 as f64),
        "HOUR" => num((seconds(n(v, 0)?)? / 3600) as f64),
        "MINUTE" => num((seconds(n(v, 0)?)? / 60 % 60) as f64),
        "SECOND" => num((seconds(n(v, 0)?)? % 60) as f64),
        "DAYS" => num(n(v, 0)?.floor() - n(v, 1)?.floor()),
        "WEEKDAY" => {
            let x = n(v, 0)?;
            ymd(x)?;
            let d = date::weekday(x) as i32; // 0 = Sunday
            let first_day = match n_or(v, 1, 1.0)? as i32 {
                1 | 17 => 0,
                2 | 11 => 1,
                3 => return num(((d + 6) % 7) as f64),
                k @ 12..=16 => k - 10,
                _ => return Err(ErrorKind::Num),
            };
            num(((d - first_day).rem_euclid(7) + 1) as f64)
        }
        "WEEKNUM" | "ISOWEEKNUM" => {
            let x = n(v, 0)?.floor();
            let (y, ..) = ymd(x)?;
            let mode = if name == "ISOWEEKNUM" { 21 } else { n_or(v, 1, 1.0)? as i32 };
            if mode == 21 {
                // An ISO week belongs to the year that contains its Thursday.
                let thursday = x - ((date::weekday(x) + 6) % 7) as f64 + 3.0;
                let jan1 = date::serial(ymd(thursday)?.0, 1, 1).ok_or(ErrorKind::Num)?;
                return num(((thursday - jan1) / 7.0).floor() + 1.0);
            }
            let first_day = match mode {
                1 | 17 => 0,
                2 | 11 => 1,
                k @ 12..=16 => k - 10,
                _ => return Err(ErrorKind::Num),
            };
            let jan1 = date::serial(y, 1, 1).ok_or(ErrorKind::Num)?;
            let lead = (date::weekday(jan1) as i32 - first_day).rem_euclid(7) as f64;
            num(((x - jan1 + lead) / 7.0).floor() + 1.0)
        }
        "EDATE" => add_months(n(v, 0)?, n(v, 1)?, false),
        "EOMONTH" => add_months(n(v, 0)?, n(v, 1)?, true),
        "DATEDIF" => {
            let (a, b) = (n(v, 0)?.floor(), n(v, 1)?.floor());
            if a > b {
                return Err(ErrorKind::Num);
            }
            let ((y0, m0, d0), (y1, m1, d1)) = (ymd(a)?, ymd(b)?);
            let months = (y1 - y0) * 12 + m1 as i64 - m0 as i64 - (d1 < d0) as i64;
            num(match t(v, 2)?.to_uppercase().as_str() {
                "D" => b - a,
                "M" => months as f64,
                "Y" => (months / 12) as f64,
                "YM" => (months % 12) as f64,
                _ => return Err(ErrorKind::Num),
            })
        }

        // --- loans and savings ---
        "PMT" => {
            let (r, k, pv, fv, due) = (n(v, 0)?, n(v, 1)?, n(v, 2)?, n_or(v, 3, 0.0)?, n_or(v, 4, 0.0)?);
            if k == 0.0 {
                return Err(ErrorKind::Num);
            }
            if r == 0.0 {
                return num(-(pv + fv) / k);
            }
            let g = (1.0 + r).powf(k);
            num(-(pv * g + fv) * r / ((g - 1.0) * (1.0 + r * due)))
        }
        "FV" | "PV" => {
            let (r, k, pmt, x, due) = (n(v, 0)?, n(v, 1)?, n(v, 2)?, n_or(v, 3, 0.0)?, n_or(v, 4, 0.0)?);
            if r == 0.0 {
                return num(-(x + pmt * k));
            }
            let g = (1.0 + r).powf(k);
            let annuity = pmt * (1.0 + r * due) * (g - 1.0) / r;
            num(if name == "FV" { -(x * g + annuity) } else { -(x + annuity) / g })
        }
        "NPER" => {
            let (r, pmt, pv, fv, due) = (n(v, 0)?, n(v, 1)?, n(v, 2)?, n_or(v, 3, 0.0)?, n_or(v, 4, 0.0)?);
            if r == 0.0 {
                return if pmt == 0.0 { Err(ErrorKind::Num) } else { num(-(pv + fv) / pmt) };
            }
            let p = pmt * (1.0 + r * due);
            num(((p - fv * r) / (p + pv * r)).ln() / (1.0 + r).ln())
        }
        _ => Err(ErrorKind::Name),
    }
}
