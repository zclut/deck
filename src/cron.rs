//! When scheduled tasks run: a small 5-field cron (minute hour day month
//! weekday) over local wall-clock time, plus "every N minutes".
//!
//! The search works on naive local date-times (`Civil`), so it is pure and
//! testable; `next_after` converts from and to Unix time with the system's
//! time zone (`localtime_r` / `mktime`).

use crate::i18n::tr;
use serde::{Deserialize, Serialize};

/// A parsed cron expression: one bit per allowed value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cron {
    minutes: u64,
    hours: u32,
    days: u32,
    months: u16,
    weekdays: u8,
    /// Day of month restricted (not `*`).
    days_set: bool,
    /// Day of week restricted (not `*`).
    weekdays_set: bool,
}

const MONTHS: &[&str] = &["jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"];
const DAYS: &[&str] = &["sun", "mon", "tue", "wed", "thu", "fri", "sat"];

/// One field → (bit set, restricted?).
fn field(text: &str, min: u32, max: u32, names: &[&str], name_base: u32) -> Result<(u64, bool), String> {
    let value = |s: &str| -> Result<u32, String> {
        let l = s.to_ascii_lowercase();
        if let Some(i) = names.iter().position(|n| *n == l) {
            return Ok(i as u32 + name_base);
        }
        let n: u32 = s.parse().map_err(|_| trf!("invalid value “{s}”", "valor inválido «{s}»"))?;
        if n < min || n > max {
            return Err(trf!("“{n}” out of range ({min}-{max})", "«{n}» fuera de rango ({min}-{max})"));
        }
        Ok(n)
    };
    let mut bits = 0u64;
    for part in text.split(',') {
        if part.is_empty() {
            return Err(tr("list with an empty item", "lista con un elemento vacío").into());
        }
        let (range, step) = match part.split_once('/') {
            Some((r, s)) => {
                let s: u32 = s.parse().map_err(|_| trf!("invalid step “{s}”", "paso inválido «{s}»"))?;
                if s == 0 {
                    return Err(tr("the step can't be 0", "el paso no puede ser 0").into());
                }
                (r, s)
            }
            None => (part, 1),
        };
        let (lo, hi) = if range == "*" {
            (min, max)
        } else if let Some((a, b)) = range.split_once('-') {
            let (a, b) = (value(a)?, value(b)?);
            if a > b {
                return Err(trf!("backwards range “{range}”", "rango al revés «{range}»"));
            }
            (a, b)
        } else {
            let a = value(range)?;
            // "5/15" means from 5 to the end, every 15.
            (a, if part.contains('/') { max } else { a })
        };
        let mut v = lo;
        while v <= hi {
            bits |= 1 << v;
            v += step;
        }
    }
    Ok((bits, text != "*" && !text.starts_with("*/")))
}

impl Cron {
    pub fn parse(expr: &str) -> Result<Cron, String> {
        let f: Vec<&str> = expr.split_whitespace().collect();
        if f.len() != 5 {
            return Err(trf!("expected 5 fields (min hour day month weekday), got {}", "se esperan 5 campos (min hora día mes díasemana), hay {}", f.len()));
        }
        let (minutes, _) = field(f[0], 0, 59, &[], 0)?;
        let (hours, _) = field(f[1], 0, 23, &[], 0)?;
        let (days, days_set) = field(f[2], 1, 31, &[], 0)?;
        let (months, _) = field(f[3], 1, 12, MONTHS, 1)?;
        let (mut weekdays, weekdays_set) = field(f[4], 0, 7, DAYS, 0)?;
        // 7 is Sunday too.
        if weekdays & (1 << 7) != 0 {
            weekdays = (weekdays | 1) & 0x7f;
        }
        Ok(Cron {
            minutes,
            hours: hours as u32,
            days: days as u32,
            months: months as u16,
            weekdays: weekdays as u8,
            days_set,
            weekdays_set,
        })
    }

    fn day_matches(&self, c: &Civil) -> bool {
        let dom = self.days & (1 << c.day) != 0;
        let dow = self.weekdays & (1 << c.weekday()) != 0;
        // Like Vixie cron: with both restricted, either one is enough.
        if self.days_set && self.weekdays_set { dom || dow } else { dom && dow }
    }

    /// First minute strictly after `from` that matches (within 5 years).
    pub fn next_civil(&self, from: Civil) -> Option<Civil> {
        let mut c = from.plus_minutes(1);
        let limit = from.year + 5;
        while c.year <= limit {
            if self.months & (1 << c.month) == 0 {
                c = Civil { year: c.year + (c.month == 12) as i32, month: c.month % 12 + 1, day: 1, hour: 0, minute: 0 };
                continue;
            }
            if !self.day_matches(&c) {
                c = c.next_day();
                continue;
            }
            if self.hours & (1 << c.hour) == 0 {
                c = Civil { minute: 0, ..c }.plus_minutes(60);
                continue;
            }
            if self.minutes & (1 << c.minute) == 0 {
                c = c.plus_minutes(1);
                continue;
            }
            return Some(c);
        }
        None
    }
}

/// A naive local date-time, to the minute.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Civil {
    pub year: i32,
    pub month: u32,
    pub day: u32,
    pub hour: u32,
    pub minute: u32,
}

/// Days since 1970-01-01 (Howard Hinnant's algorithm).
fn days_from_civil(y: i32, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y } as i64;
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let m = m as i64;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

fn civil_from_days(z: i64) -> (i32, u32, u32) {
    let z = z + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    ((if m <= 2 { y + 1 } else { y }) as i32, m, d)
}

impl Civil {
    #[cfg(test)]
    pub fn new(year: i32, month: u32, day: u32, hour: u32, minute: u32) -> Civil {
        Civil { year, month, day, hour, minute }
    }

    /// 0 = Sunday.
    pub fn weekday(&self) -> u32 {
        (days_from_civil(self.year, self.month, self.day) + 4).rem_euclid(7) as u32
    }

    fn minutes(&self) -> i64 {
        days_from_civil(self.year, self.month, self.day) * 1440 + (self.hour * 60 + self.minute) as i64
    }

    fn from_minutes(m: i64) -> Civil {
        let (year, month, day) = civil_from_days(m.div_euclid(1440));
        let rest = m.rem_euclid(1440) as u32;
        Civil { year, month, day, hour: rest / 60, minute: rest % 60 }
    }

    pub fn plus_minutes(&self, n: i64) -> Civil {
        Civil::from_minutes(self.minutes() + n)
    }

    fn next_day(&self) -> Civil {
        Civil { hour: 0, minute: 0, ..*self }.plus_minutes(1440)
    }
}

// ── local time ───────────────────────────────────────────────────────────

pub fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Unix seconds as local wall-clock time.
pub fn local(t: i64) -> Civil {
    to_local(t)
}

fn to_local(t: i64) -> Civil {
    // SAFETY: localtime_r only writes the tm we pass.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    let tt = t as libc::time_t;
    unsafe { libc::localtime_r(&tt, &mut tm) };
    Civil { year: tm.tm_year + 1900, month: tm.tm_mon as u32 + 1, day: tm.tm_mday as u32, hour: tm.tm_hour as u32, minute: tm.tm_min as u32 }
}

fn from_local(c: Civil) -> i64 {
    // SAFETY: mktime only reads and normalizes the tm we pass.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    tm.tm_year = c.year - 1900;
    tm.tm_mon = c.month as i32 - 1;
    tm.tm_mday = c.day as i32;
    tm.tm_hour = c.hour as i32;
    tm.tm_min = c.minute as i32;
    tm.tm_isdst = -1;
    unsafe { libc::mktime(&mut tm) as i64 }
}

// ── schedules ────────────────────────────────────────────────────────────

/// When a task runs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum When {
    /// Every N minutes (hours are stored as minutes).
    Every { minutes: u32 },
    /// Every day at HH:MM.
    Daily { at: String },
    /// Monday to Friday at HH:MM.
    Weekdays { at: String },
    Cron { expr: String },
}

fn hhmm(at: &str) -> Result<(u32, u32), String> {
    let (h, m) = at.trim().split_once(':').ok_or_else(|| trf!("invalid time “{at}” (HH:MM)", "hora inválida «{at}» (HH:MM)"))?;
    let (h, m): (u32, u32) = (h.parse().map_err(|_| tr("invalid hour", "hora inválida"))?, m.parse().map_err(|_| tr("invalid minute", "minuto inválido"))?);
    if h > 23 || m > 59 {
        return Err(trf!("invalid time “{at}”", "hora inválida «{at}»"));
    }
    Ok((h, m))
}

impl When {
    /// The cron equivalent (None for `Every`).
    pub fn cron(&self) -> Result<Option<Cron>, String> {
        match self {
            When::Every { minutes } if *minutes == 0 => Err(tr("the interval must be at least 1 minute", "el intervalo debe ser al menos 1 minuto").into()),
            When::Every { .. } => Ok(None),
            When::Daily { at } => {
                let (h, m) = hhmm(at)?;
                Cron::parse(&format!("{m} {h} * * *")).map(Some)
            }
            When::Weekdays { at } => {
                let (h, m) = hhmm(at)?;
                Cron::parse(&format!("{m} {h} * * 1-5")).map(Some)
            }
            When::Cron { expr } => Cron::parse(expr).map(Some),
        }
    }

    pub fn validate(&self) -> Result<(), String> {
        self.cron().map(|_| ())
    }

    /// Next run after `t` (Unix seconds, local time zone).
    pub fn next_after(&self, t: i64) -> Option<i64> {
        match self.cron().ok()? {
            None => match self {
                When::Every { minutes } => Some(t + *minutes as i64 * 60),
                _ => None,
            },
            Some(cron) => {
                let mut from = to_local(t);
                // A wall-clock time that a DST jump skips: keep looking.
                for _ in 0..4 {
                    let c = cron.next_civil(from)?;
                    let at = from_local(c);
                    if at > t {
                        return Some(at);
                    }
                    from = c;
                }
                None
            }
        }
    }

    /// Next run, computed on naive local time (for tests).
    #[cfg(test)]
    pub fn next_civil(&self, from: Civil) -> Option<Civil> {
        match self.cron().ok()? {
            None => match self {
                When::Every { minutes } => Some(from.plus_minutes(*minutes as i64)),
                _ => None,
            },
            Some(c) => c.next_civil(from),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn c(y: i32, mo: u32, d: u32, h: u32, mi: u32) -> Civil {
        Civil::new(y, mo, d, h, mi)
    }

    fn next(expr: &str, from: Civil) -> Civil {
        Cron::parse(expr).unwrap().next_civil(from).unwrap()
    }

    #[test]
    fn calendar_math() {
        assert_eq!(c(1970, 1, 1, 0, 0).weekday(), 4);
        assert_eq!(c(2026, 12, 22, 0, 0).weekday(), 2); // Tuesday
        assert_eq!(c(2024, 2, 28, 23, 59).plus_minutes(1), c(2024, 2, 29, 0, 0));
        assert_eq!(c(2025, 12, 31, 23, 30).plus_minutes(45), c(2026, 1, 1, 0, 15));
        for z in [-1000, 0, 1, 19_000, 20_812] {
            let (y, m, d) = civil_from_days(z);
            assert_eq!(days_from_civil(y, m, d), z);
        }
    }

    #[test]
    fn parses_fields() {
        let cr = Cron::parse("*/15 9-17 * * mon-fri").unwrap();
        assert_eq!(cr.minutes, (1 << 0) | (1 << 15) | (1 << 30) | (1 << 45));
        assert_eq!(cr.hours, (9..=17).fold(0, |a, h| a | 1 << h));
        assert_eq!(cr.weekdays, 0b0111110);
        assert!(!cr.days_set && cr.weekdays_set);
        assert_eq!(Cron::parse("0 0 * * 7").unwrap().weekdays, 1);
        assert_eq!(Cron::parse("0 0 1 jan,JUL *").unwrap().months, (1 << 1) | (1 << 7));
        assert_eq!(Cron::parse("5/20 * * * *").unwrap().minutes, (1 << 5) | (1 << 25) | (1 << 45));
        assert_eq!(Cron::parse("1,2,10-12/2 * * * *").unwrap().minutes, 0b110 | (1 << 10) | (1 << 12));
    }

    #[test]
    fn rejects_bad_expressions() {
        for bad in ["", "* * * *", "* * * * * *", "60 * * * *", "* 24 * * *", "* * 0 * *", "* * * 13 *", "* * * * 8", "*/0 * * * *", "5-1 * * * *", "a * * * *", "1,,2 * * * *"] {
            assert!(Cron::parse(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn next_run_times() {
        let from = c(2026, 12, 22, 10, 7); // Tuesday
        assert_eq!(next("* * * * *", from), c(2026, 12, 22, 10, 8));
        assert_eq!(next("*/15 * * * *", from), c(2026, 12, 22, 10, 15));
        assert_eq!(next("0 9 * * *", from), c(2026, 12, 23, 9, 0));
        assert_eq!(next("30 10 * * *", from), c(2026, 12, 22, 10, 30));
        // Strictly after: the current minute does not count.
        assert_eq!(next("7 10 * * *", from), c(2026, 12, 23, 10, 7));
        // Friday at 18:00, then Saturday → Monday for weekdays.
        assert_eq!(next("0 18 * * 5", from), c(2026, 12, 25, 18, 0));
        assert_eq!(next("0 9 * * 1-5", c(2026, 12, 26, 12, 0)), c(2026, 12, 28, 9, 0));
        // Month and year rollover; leap day.
        assert_eq!(next("0 0 1 * *", from), c(2027, 1, 1, 0, 0));
        assert_eq!(next("0 12 29 2 *", from), c(2028, 2, 29, 12, 0));
        // Day of month OR day of week when both are set.
        assert_eq!(next("0 0 1 * 0", c(2026, 12, 22, 0, 0)), c(2026, 12, 27, 0, 0));
        // Impossible date: none within the limit.
        assert_eq!(Cron::parse("0 0 31 2 *").unwrap().next_civil(from), None);
    }

    #[test]
    fn schedule_kinds() {
        let from = c(2026, 12, 22, 10, 7);
        assert_eq!(When::Every { minutes: 90 }.next_civil(from), Some(c(2026, 12, 22, 11, 37)));
        assert_eq!(When::Daily { at: "08:30".into() }.next_civil(from), Some(c(2026, 12, 23, 8, 30)));
        assert_eq!(When::Weekdays { at: "09:00".into() }.next_civil(c(2026, 12, 25, 9, 0)), Some(c(2026, 12, 28, 9, 0)));
        assert_eq!(When::Cron { expr: "0 */6 * * *".into() }.next_civil(from), Some(c(2026, 12, 22, 12, 0)));
        assert!(When::Every { minutes: 0 }.validate().is_err());
        assert!(When::Daily { at: "25:00".into() }.validate().is_err());
        assert!(When::Daily { at: "9".into() }.validate().is_err());
    }

    #[test]
    fn next_after_uses_real_time() {
        let t = 1_800_000_000;
        assert_eq!(When::Every { minutes: 5 }.next_after(t), Some(t + 300));
        let n = When::Cron { expr: "* * * * *".into() }.next_after(t).unwrap();
        assert!(n > t && n <= t + 60 && n % 60 == 0);
        let d = When::Daily { at: "03:00".into() }.next_after(t).unwrap();
        assert!(d > t && d <= t + 25 * 3600);
        assert_eq!((to_local(d).hour, to_local(d).minute), (3, 0));
    }

    #[test]
    fn serde_shape() {
        let w: When = serde_json::from_str(r#"{"kind":"weekdays","at":"09:00"}"#).unwrap();
        assert_eq!(w, When::Weekdays { at: "09:00".into() });
        assert_eq!(serde_json::to_string(&When::Every { minutes: 60 }).unwrap(), r#"{"kind":"every","minutes":60}"#);
    }
}
