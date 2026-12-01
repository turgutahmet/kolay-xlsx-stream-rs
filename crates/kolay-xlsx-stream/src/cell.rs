//! Cell values and the conversions that feed them.

use std::borrow::Cow;

/// Seconds between the Excel epoch (1899-12-30 00:00:00) and the Unix epoch.
pub(crate) const EXCEL_EPOCH_OFFSET_SECS: i64 = 2_209_161_600;

/// One cell value.
///
/// Every common Rust scalar converts into a `Cell` with `Into`, so rows are
/// usually written as arrays, vectors or with the [`row!`](crate::row) macro:
///
/// ```
/// use kolay_xlsx_stream::{Cell, row};
/// let r: Vec<Cell> = row![1, "Ada", 12.5, true, None::<i32>];
/// assert_eq!(r[4], Cell::Empty);
/// ```
#[derive(Debug, Clone, PartialEq)]
pub enum Cell {
    /// An empty cell (still occupies its column position).
    Empty,
    /// Text. Written as an inline string (or a shared string when the writer
    /// has shared strings enabled).
    String(String),
    /// A whole number.
    Int(i64),
    /// A floating point number. Non-finite values (NaN, ±∞) are written as
    /// empty cells because SpreadsheetML has no representation for them.
    Float(f64),
    /// A native Excel boolean.
    Bool(bool),
    /// A date/time, stored as an Excel serial number and styled with a
    /// date format (the column format if one is set, else `yyyy-mm-dd hh:mm:ss`).
    DateTime(ExcelDateTime),
}

/// An Excel date/time serial number (days since 1899-12-30, fractional part = time of day).
///
/// Construct it from a calendar date, a Unix timestamp, or (with the `chrono`
/// feature) from `chrono` types.
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd)]
pub struct ExcelDateTime {
    pub(crate) serial: f64,
    /// Whole seconds since the Excel epoch when known exactly; lets the
    /// writer render integral serials as integers, the way the PHP package does.
    pub(crate) secs: Option<i64>,
}

impl ExcelDateTime {
    /// From seconds since the Unix epoch, interpreted as UTC wall-clock time.
    pub fn from_unix(secs: i64) -> Self {
        let s = secs + EXCEL_EPOCH_OFFSET_SECS;
        Self {
            serial: s as f64 / 86_400.0,
            secs: Some(s),
        }
    }

    /// From a proleptic Gregorian calendar date and time of day (no time zone).
    ///
    /// Returns `None` for an impossible date or time.
    pub fn from_ymd_hms(
        year: i32,
        month: u32,
        day: u32,
        hour: u32,
        minute: u32,
        second: u32,
    ) -> Option<Self> {
        if !(1..=12).contains(&month)
            || day == 0
            || day > days_in_month(year, month)
            || hour > 23
            || minute > 59
            || second > 59
        {
            return None;
        }
        let days = days_from_civil(year as i64, month as i64, day as i64);
        let secs = days * 86_400 + (hour as i64) * 3600 + (minute as i64) * 60 + second as i64;
        Some(Self::from_unix(secs))
    }

    /// From a calendar date at midnight.
    pub fn from_ymd(year: i32, month: u32, day: u32) -> Option<Self> {
        Self::from_ymd_hms(year, month, day, 0, 0, 0)
    }

    /// From a raw Excel serial number.
    pub fn from_serial(serial: f64) -> Self {
        Self { serial, secs: None }
    }

    /// The Excel serial number.
    pub fn serial(&self) -> f64 {
        self.serial
    }
}

fn is_leap(y: i32) -> bool {
    (y % 4 == 0 && y % 100 != 0) || y % 400 == 0
}

fn days_in_month(y: i32, m: u32) -> u32 {
    match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        _ if is_leap(y) => 29,
        _ => 28,
    }
}

/// Days since 1970-01-01 for a proleptic Gregorian date (H. Hinnant's algorithm).
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

impl From<ExcelDateTime> for Cell {
    fn from(v: ExcelDateTime) -> Self {
        Cell::DateTime(v)
    }
}

impl From<String> for Cell {
    fn from(v: String) -> Self {
        Cell::String(v)
    }
}
impl From<&String> for Cell {
    fn from(v: &String) -> Self {
        Cell::String(v.clone())
    }
}
impl From<&str> for Cell {
    fn from(v: &str) -> Self {
        Cell::String(v.to_owned())
    }
}
impl From<Cow<'_, str>> for Cell {
    fn from(v: Cow<'_, str>) -> Self {
        Cell::String(v.into_owned())
    }
}
impl From<char> for Cell {
    fn from(v: char) -> Self {
        Cell::String(v.to_string())
    }
}
impl From<bool> for Cell {
    fn from(v: bool) -> Self {
        Cell::Bool(v)
    }
}
impl From<f64> for Cell {
    fn from(v: f64) -> Self {
        Cell::Float(v)
    }
}
impl From<f32> for Cell {
    fn from(v: f32) -> Self {
        // Go through the shortest decimal form so 0.1f32 becomes 0.1, not 0.10000000149011612.
        Cell::Float(v.to_string().parse().unwrap_or(v as f64))
    }
}
impl From<()> for Cell {
    fn from(_: ()) -> Self {
        Cell::Empty
    }
}
impl<T: Into<Cell>> From<Option<T>> for Cell {
    fn from(v: Option<T>) -> Self {
        v.map_or(Cell::Empty, Into::into)
    }
}

macro_rules! int_cells {
    ($($t:ty),*) => {$(
        impl From<$t> for Cell {
            fn from(v: $t) -> Self { Cell::Int(v as i64) }
        }
    )*};
}
int_cells!(i8, i16, i32, i64, u8, u16, u32);

macro_rules! wide_int_cells {
    ($($t:ty),*) => {$(
        impl From<$t> for Cell {
            fn from(v: $t) -> Self {
                match i64::try_from(v) {
                    Ok(i) => Cell::Int(i),
                    Err(_) => Cell::Float(v as f64),
                }
            }
        }
    )*};
}
wide_int_cells!(u64, usize, isize, i128, u128);

#[cfg(feature = "chrono")]
mod chrono_impls {
    use super::{Cell, ExcelDateTime};
    use chrono::{Datelike, NaiveDate, NaiveDateTime, NaiveTime, Timelike};

    impl From<NaiveDateTime> for ExcelDateTime {
        fn from(v: NaiveDateTime) -> Self {
            let secs = v.and_utc().timestamp();
            if v.nanosecond() == 0 {
                ExcelDateTime::from_unix(secs)
            } else {
                let base = ExcelDateTime::from_unix(secs);
                ExcelDateTime::from_serial(base.serial + v.nanosecond() as f64 / 86_400e9)
            }
        }
    }
    impl From<NaiveDate> for ExcelDateTime {
        fn from(v: NaiveDate) -> Self {
            ExcelDateTime::from_ymd(v.year(), v.month(), v.day()).expect("valid chrono date")
        }
    }
    impl From<NaiveTime> for ExcelDateTime {
        fn from(v: NaiveTime) -> Self {
            ExcelDateTime::from_serial(
                (v.num_seconds_from_midnight() as f64 + v.nanosecond() as f64 / 1e9) / 86_400.0,
            )
        }
    }
    /// Zoned date-times are written as their **local wall-clock** time, which
    /// is what a person reading the spreadsheet expects to see.
    impl<Tz: chrono::TimeZone> From<chrono::DateTime<Tz>> for ExcelDateTime {
        fn from(v: chrono::DateTime<Tz>) -> Self {
            v.naive_local().into()
        }
    }
    impl From<NaiveDateTime> for Cell {
        fn from(v: NaiveDateTime) -> Self {
            Cell::DateTime(v.into())
        }
    }
    impl From<NaiveDate> for Cell {
        fn from(v: NaiveDate) -> Self {
            Cell::DateTime(v.into())
        }
    }
    impl From<NaiveTime> for Cell {
        fn from(v: NaiveTime) -> Self {
            Cell::DateTime(v.into())
        }
    }
    impl<Tz: chrono::TimeZone> From<chrono::DateTime<Tz>> for Cell {
        fn from(v: chrono::DateTime<Tz>) -> Self {
            Cell::DateTime(v.into())
        }
    }
}

#[cfg(feature = "jiff")]
mod jiff_impls {
    use super::{Cell, ExcelDateTime};
    use jiff::civil::{Date, DateTime, Time};
    use jiff::{Timestamp, ZonedDateTime};

    fn from_parts(date: Date, h: i8, m: i8, s: i8, nanos: i32) -> ExcelDateTime {
        let base = ExcelDateTime::from_ymd_hms(
            date.year() as i32,
            date.month() as u32,
            date.day() as u32,
            h as u32,
            m as u32,
            s as u32,
        )
        .expect("jiff values are valid calendar dates");
        if nanos == 0 {
            base
        } else {
            ExcelDateTime::from_serial(base.serial + nanos as f64 / 86_400e9)
        }
    }

    /// An instant is written as its **UTC** wall-clock time (the PHP package
    /// does the same with `DateTimeInterface::getTimestamp()`). Convert to a
    /// [`ZonedDateTime`] first to write local time.
    impl From<Timestamp> for ExcelDateTime {
        fn from(v: Timestamp) -> Self {
            if v.subsec_nanosecond() == 0 {
                ExcelDateTime::from_unix(v.as_second())
            } else {
                let base = ExcelDateTime::from_unix(v.as_second());
                ExcelDateTime::from_serial(base.serial + v.subsec_nanosecond() as f64 / 86_400e9)
            }
        }
    }
    /// Written as its local wall-clock time.
    impl From<ZonedDateTime> for ExcelDateTime {
        fn from(v: ZonedDateTime) -> Self {
            v.datetime().into()
        }
    }
    impl From<&ZonedDateTime> for ExcelDateTime {
        fn from(v: &ZonedDateTime) -> Self {
            v.datetime().into()
        }
    }
    impl From<DateTime> for ExcelDateTime {
        fn from(v: DateTime) -> Self {
            from_parts(
                v.date(),
                v.hour(),
                v.minute(),
                v.second(),
                v.subsec_nanosecond(),
            )
        }
    }
    impl From<Date> for ExcelDateTime {
        fn from(v: Date) -> Self {
            from_parts(v, 0, 0, 0, 0)
        }
    }
    impl From<Time> for ExcelDateTime {
        fn from(v: Time) -> Self {
            let secs = v.hour() as f64 * 3600.0 + v.minute() as f64 * 60.0 + v.second() as f64;
            ExcelDateTime::from_serial((secs + v.subsec_nanosecond() as f64 / 1e9) / 86_400.0)
        }
    }
    macro_rules! cells {
        ($($t:ty),*) => {$(
            impl From<$t> for Cell {
                fn from(v: $t) -> Self { Cell::DateTime(v.into()) }
            }
        )*};
    }
    cells!(
        Timestamp,
        ZonedDateTime,
        &ZonedDateTime,
        DateTime,
        Date,
        Time
    );
}

/// Build a `Vec<Cell>` from heterogeneous values.
///
/// ```
/// use kolay_xlsx_stream::row;
/// let r = row![42, "text", 3.5, false];
/// assert_eq!(r.len(), 4);
/// ```
#[macro_export]
macro_rules! row {
    () => { ::std::vec::Vec::<$crate::Cell>::new() };
    ($($v:expr),+ $(,)?) => { ::std::vec![$($crate::Cell::from($v)),+] };
}

// ─── Number rendering ─────────────────────────────────────────────────────

/// Append an f64 in the layout PHP uses for `(string) $float` (`%.14G`:
/// scientific below 1e-4 and from 1e14 up, `1.0E+25` style), but with the
/// shortest round-trip digits instead of PHP's 14-digit rounding. Values with
/// at most 14 significant digits therefore render byte-identically to the PHP
/// package; longer ones keep their full precision.
pub(crate) fn push_float(out: &mut String, v: f64) {
    // Fast paths (no allocation): integers, and the plain-notation range
    // where `Display` already prints the shortest digits in PHP's layout.
    let a = v.abs();
    if v.fract() == 0.0 && a < 1e14 && v != 0.0 {
        out.push_str(itoa::Buffer::new().format(v as i64));
        return;
    }
    if (1e-4..1e14).contains(&a) {
        use std::fmt::Write;
        let _ = write!(out, "{v}");
        return;
    }
    push_float_digits(out, v, format!("{v:e}"));
}

/// Exactly PHP's `(string) $float` (`precision` = 14): used for date serials,
/// where 14 significant digits (~0.1 ms) is far below a second and matching
/// the PHP package byte for byte is worth more than the noise digits.
pub(crate) fn push_float_php14(out: &mut String, v: f64) {
    if v.fract() == 0.0 && v.abs() < 1e14 && v != 0.0 {
        out.push_str(itoa::Buffer::new().format(v as i64));
        return;
    }
    let sci = format!("{v:.13e}");
    let (mant, exp) = sci.split_once('e').expect("{:e} always has an exponent");
    let mant = mant.trim_end_matches('0').trim_end_matches('.');
    push_float_digits(out, v, format!("{mant}e{exp}"));
}

fn push_float_digits(out: &mut String, v: f64, sci: String) {
    if v == 0.0 {
        out.push_str(if v.is_sign_negative() { "-0" } else { "0" });
        return;
    }
    let (mant, exp) = sci.split_once('e').expect("{:e} always has an exponent");
    let exp: i32 = exp.parse().expect("exponent is an integer");
    let (neg, mant) = match mant.strip_prefix('-') {
        Some(m) => (true, m),
        None => (false, mant),
    };
    let digits: String = mant.chars().filter(|c| *c != '.').collect();
    if neg {
        out.push('-');
    }
    if !(-4..14).contains(&exp) {
        out.push_str(&digits[..1]);
        out.push('.');
        out.push_str(if digits.len() > 1 { &digits[1..] } else { "0" });
        out.push('E');
        out.push(if exp < 0 { '-' } else { '+' });
        out.push_str(itoa::Buffer::new().format(exp.unsigned_abs()));
        return;
    }
    if exp < 0 {
        out.push_str("0.");
        for _ in 0..(-exp - 1) {
            out.push('0');
        }
        out.push_str(&digits);
    } else {
        let int_len = exp as usize + 1;
        if digits.len() <= int_len {
            out.push_str(&digits);
            for _ in digits.len()..int_len {
                out.push('0');
            }
        } else {
            out.push_str(&digits[..int_len]);
            out.push('.');
            out.push_str(&digits[int_len..]);
        }
    }
}

/// The number a PHP-style numeric string evaluates to (`0 + $value`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum PhpNumber {
    Int(i64),
    Float(f64),
}

impl PhpNumber {
    pub(crate) fn as_f64(self) -> f64 {
        match self {
            PhpNumber::Int(i) => i as f64,
            PhpNumber::Float(f) => f,
        }
    }
}

fn is_php_ws(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\n' | b'\r' | 0x0B | 0x0C)
}

/// PHP 8 `is_numeric()` + `0 + $value`: returns the value when `s` is a
/// numeric string (optional surrounding whitespace, sign, decimal digits,
/// optional fraction and exponent; no hex, no underscores).
pub(crate) fn php_numeric(s: &str) -> Option<PhpNumber> {
    let b = s.as_bytes();
    let mut start = 0;
    while start < b.len() && is_php_ws(b[start]) {
        start += 1;
    }
    let mut end = b.len();
    while end > start && is_php_ws(b[end - 1]) {
        end -= 1;
    }
    let t = &b[start..end];
    let mut i = 0;
    if i < t.len() && (t[i] == b'+' || t[i] == b'-') {
        i += 1;
    }
    let int_start = i;
    while i < t.len() && t[i].is_ascii_digit() {
        i += 1;
    }
    let int_digits = i - int_start;
    let mut is_int = true;
    let mut frac_digits = 0;
    if i < t.len() && t[i] == b'.' {
        is_int = false;
        i += 1;
        let fs = i;
        while i < t.len() && t[i].is_ascii_digit() {
            i += 1;
        }
        frac_digits = i - fs;
    }
    if int_digits == 0 && frac_digits == 0 {
        return None;
    }
    if i < t.len() && (t[i] == b'e' || t[i] == b'E') {
        let mut j = i + 1;
        if j < t.len() && (t[j] == b'+' || t[j] == b'-') {
            j += 1;
        }
        let es = j;
        while j < t.len() && t[j].is_ascii_digit() {
            j += 1;
        }
        if j == es {
            return None;
        }
        is_int = false;
        i = j;
    }
    if i != t.len() {
        return None;
    }
    let text = std::str::from_utf8(t).ok()?;
    if is_int {
        if let Ok(v) = text.parse::<i64>() {
            return Some(PhpNumber::Int(v));
        }
    }
    let normalized: Cow<'_, str> =
        if text.ends_with('.') || text.contains(".e") || text.contains(".E") {
            Cow::Owned(text.replacen('.', ".0", 1))
        } else {
            Cow::Borrowed(text)
        };
    normalized.parse::<f64>().ok().map(PhpNumber::Float)
}

/// Whether a numeric string must stay text to keep its exact spelling:
/// leading zero ("0123"), leading plus ("+90..."), or an integer longer than
/// 15 digits (beyond float precision).
pub(crate) fn preserve_numeric_string(v: &str) -> bool {
    let b = v.as_bytes();
    if b.len() < 2 {
        return false;
    }
    if b[0] == b'0' && b[1] != b'.' {
        return true;
    }
    if b[0] == b'+' {
        return true;
    }
    let check = if b[0] == b'-' { &b[1..] } else { b };
    check.len() > 15 && check.iter().all(u8::is_ascii_digit)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn f(v: f64) -> String {
        let mut s = String::new();
        push_float(&mut s, v);
        s
    }

    #[test]
    fn floats_match_php_layout() {
        // Pinned against `php -r 'echo $v;'` (precision=14).
        assert_eq!(f(1e15), "1.0E+15");
        assert_eq!(f(1e14), "1.0E+14");
        assert_eq!(f(99_999_999_999_999.0), "99999999999999");
        assert_eq!(f(0.0001), "0.0001");
        assert_eq!(f(0.00001), "1.0E-5");
        assert_eq!(f(-1.5e-7), "-1.5E-7");
        assert_eq!(f(45000.5), "45000.5");
        assert_eq!(f(1.5), "1.5");
        assert_eq!(f(100.0), "100");
        assert_eq!(f(-0.0), "-0");
        assert_eq!(f(1e25), "1.0E+25");
        assert_eq!(f(2.5e-5), "2.5E-5");
        assert_eq!(f(1234.5678), "1234.5678");
        assert_eq!(f(0.1), "0.1");
        // Deliberate divergence: PHP rounds to 14 digits ("0.3"), we keep the exact value.
        assert_eq!(f(0.1 + 0.2), "0.30000000000000004");

        let p = |v: f64| {
            let mut s = String::new();
            push_float_php14(&mut s, v);
            s
        };
        assert_eq!(p(0.1 + 0.2), "0.3");
        assert_eq!(p(1.0 / 3.0), "0.33333333333333");
        assert_eq!(p(123_456_789_012_345.0), "1.2345678901234E+14");
        assert_eq!(p(2f64.powi(63)), "9.2233720368548E+18");
        assert_eq!(p(45351.5), "45351.5");
        assert_eq!(p(100.0), "100");
    }

    #[test]
    fn php_numeric_strings() {
        assert_eq!(php_numeric("1e3"), Some(PhpNumber::Float(1000.0)));
        assert_eq!(php_numeric("0x1A"), None);
        assert_eq!(php_numeric(" 12"), Some(PhpNumber::Int(12)));
        assert_eq!(php_numeric("12 "), Some(PhpNumber::Int(12)));
        assert_eq!(php_numeric("1."), Some(PhpNumber::Float(1.0)));
        assert_eq!(php_numeric("-.5"), Some(PhpNumber::Float(-0.5)));
        assert_eq!(php_numeric("+1"), Some(PhpNumber::Int(1)));
        assert_eq!(php_numeric(".5e1"), Some(PhpNumber::Float(5.0)));
        assert_eq!(php_numeric("1_000"), None);
        assert_eq!(php_numeric("."), None);
        assert_eq!(php_numeric(""), None);
        assert_eq!(php_numeric("abc"), None);
        assert_eq!(
            php_numeric("9223372036854775808"),
            Some(PhpNumber::Float(2f64.powi(63)))
        );
    }

    #[test]
    fn dates() {
        assert_eq!(ExcelDateTime::from_ymd(1899, 12, 30).unwrap().serial(), 0.0);
        assert_eq!(
            ExcelDateTime::from_ymd(1970, 1, 1).unwrap().serial(),
            25569.0
        );
        assert_eq!(
            ExcelDateTime::from_ymd_hms(2024, 2, 29, 12, 0, 0)
                .unwrap()
                .serial(),
            45351.5
        );
        assert!(ExcelDateTime::from_ymd(2023, 2, 29).is_none());
    }

    #[cfg(feature = "jiff")]
    #[test]
    fn jiff_dates() {
        let ts: jiff::Timestamp = "2024-02-29T12:00:00Z".parse().unwrap();
        assert_eq!(ExcelDateTime::from(ts).serial(), 45351.5);
        let d = jiff::civil::date(2024, 2, 29);
        assert_eq!(
            Cell::from(d),
            Cell::DateTime(ExcelDateTime::from_ymd(2024, 2, 29).unwrap())
        );
        let dt = jiff::civil::date(2024, 2, 29).at(18, 0, 0, 0);
        assert_eq!(ExcelDateTime::from(dt).serial(), 45351.75);
    }
}
