//! Pure formatting helpers: human sizes, local timestamps, sorting keys.

use chrono::{Datelike as _, Timelike as _};
use mw_common::DateTime;

/// Bytes → human readable ("1.2MB", "864KB", "12B").
///
/// Binary-ish rounding (1024 base) with one decimal, trailing `.0` removed,
/// matching the "1.2MB · 2048×1536" meta-line pattern in the spec.
pub fn human_size(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    let b = bytes as f64;
    if b >= GB {
        trim_zero(format!("{:.1}GB", b / GB))
    } else if b >= MB {
        trim_zero(format!("{:.1}MB", b / MB))
    } else if b >= KB {
        trim_zero(format!("{:.1}KB", b / KB))
    } else {
        format!("{bytes}B")
    }
}

fn trim_zero(s: String) -> String {
    if let Some(dot) = s.find('.') {
        // "1.0MB" → "1MB"; leave "1.2MB" alone.
        let (num, unit) = s.split_at(dot + 2);
        let (int_part, frac) = num.split_once('.').unwrap_or((num, ""));
        if frac == "0" {
            return format!("{int_part}{unit}");
        }
    }
    s
}

/// Local "YYYY-MM-DD HH:mm" for a UTC timestamp.
pub fn local_datetime(dt: &DateTime) -> String {
    let local = dt.inner().with_timezone(&chrono::Local);
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}",
        local.year(),
        local.month(),
        local.day(),
        local.hour(),
        local.minute()
    )
}

/// Sort key: newest first.
pub fn cmp_time_desc(a: &DateTime, b: &DateTime) -> std::cmp::Ordering {
    b.timestamp().cmp(&a.timestamp())
}

/// Sort key: oldest first.
pub fn cmp_time_asc(a: &DateTime, b: &DateTime) -> std::cmp::Ordering {
    a.timestamp().cmp(&b.timestamp())
}

#[cfg(test)]
mod tests {
    use super::*;
    use mw_common::Id;

    fn ts(secs: i64) -> DateTime {
        DateTime::from_timestamp(secs)
    }

    #[test]
    fn sizes_are_human() {
        assert_eq!(human_size(0), "0B");
        assert_eq!(human_size(12), "12B");
        assert_eq!(human_size(863), "863B");
        assert_eq!(human_size(1024), "1KB");
        assert_eq!(human_size(1536), "1.5KB");
        assert_eq!(human_size(1_258_291), "1.2MB");
        assert_eq!(human_size(2 * 1024 * 1024), "2MB");
    }

    #[test]
    fn datetime_formats_locally() {
        // 2026-01-02 03:04 UTC.
        let dt = ts(1_767_326_240);
        let s = local_datetime(&dt);
        // Length and shape are stable regardless of the machine timezone.
        assert_eq!(s.len(), 16);
        assert_eq!(s.as_bytes()[4], b'-');
        assert_eq!(s.as_bytes()[7], b'-');
        assert_eq!(s.as_bytes()[10], b' ');
        assert_eq!(s.as_bytes()[13], b':');
        let _ = Id::new();
    }

    #[test]
    fn time_orderings_are_stable() {
        let a = ts(100);
        let b = ts(200);
        assert_eq!(cmp_time_desc(&a, &b), std::cmp::Ordering::Greater);
        assert_eq!(cmp_time_asc(&a, &b), std::cmp::Ordering::Less);
    }
}
