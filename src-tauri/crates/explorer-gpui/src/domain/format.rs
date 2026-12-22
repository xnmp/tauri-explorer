//! Display formatting shared by every view. Ports of `src/lib/domain/file.ts`
//! (`formatSize`) and `relative-time.ts` (`compactRelativeTime`).

/// Windows 11 style size: whole numbers without a decimal ("1 KB"), one
/// decimal otherwise ("1.5 KB"); sizes at or above 1 PB stay in TB.
/// A count with thousands separators (`toLocaleString` in en-US).
pub fn grouped(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

pub fn format_size(bytes: u64) -> String {
    if bytes == 0 {
        return "0 bytes".into();
    }
    const UNITS: [&str; 5] = ["bytes", "KB", "MB", "GB", "TB"];
    let exponent = ((bytes as f64).ln() / 1024f64.ln()).floor() as usize;
    let i = exponent.min(UNITS.len() - 1);
    if i == 0 {
        return format!("{bytes} {}", if bytes == 1 { "byte" } else { "bytes" });
    }
    let value = bytes as f64 / 1024f64.powi(i as i32);
    if value.fract() == 0.0 {
        format!("{value:.0} {}", UNITS[i])
    } else {
        format!("{} {}", to_fixed_1(value), UNITS[i])
    }
}

/// JavaScript `Number.prototype.toFixed(1)`: round half away from zero on the
/// decimal representation.
fn to_fixed_1(value: f64) -> String {
    format!("{:.1}", (value * 10.0).round() / 10.0)
}

/// Compact relative label ("now", "5m", "3h", "2d", "4w", "6mo", "1y").
pub fn compact_relative_time(elapsed_ms: i64) -> String {
    let seconds = elapsed_ms.max(0) / 1000;
    if seconds < 60 {
        return "now".into();
    }
    let minutes = seconds / 60;
    if minutes < 60 {
        return format!("{minutes}m");
    }
    let hours = minutes / 60;
    if hours < 24 {
        return format!("{hours}h");
    }
    let days = hours / 24;
    if days < 7 {
        return format!("{days}d");
    }
    let weeks = days / 7;
    if weeks < 8 {
        return format!("{weeks}w");
    }
    let years = days / 365;
    if years < 1 {
        return format!("{}mo", days / 30);
    }
    format!("{years}y")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_group_thousands() {
        assert_eq!(grouped(0), "0");
        assert_eq!(grouped(999), "999");
        assert_eq!(grouped(1000), "1,000");
        assert_eq!(grouped(1_234_567), "1,234,567");
        assert_eq!(
            grouped(usize::MAX).matches(',').count(),
            (usize::MAX.to_string().len() - 1) / 3
        );
    }

    #[test]
    fn sizes_match_the_webview_formatter() {
        assert_eq!(format_size(0), "0 bytes");
        assert_eq!(format_size(1), "1 byte");
        assert_eq!(format_size(1023), "1023 bytes");
        assert_eq!(format_size(1024), "1 KB");
        assert_eq!(format_size(1536), "1.5 KB");
        assert_eq!(format_size(1024 * 1024), "1 MB");
        assert_eq!(format_size(5 * 1024 * 1024 * 1024 + 1), "5.0 GB");
        assert_eq!(format_size(3 * 1024u64.pow(5)), "3072 TB");
        assert_eq!(format_size(u64::MAX), "16777216 TB");
    }

    #[test]
    fn relative_time_buckets() {
        assert_eq!(compact_relative_time(-5_000), "now");
        assert_eq!(compact_relative_time(59_999), "now");
        assert_eq!(compact_relative_time(60_000), "1m");
        assert_eq!(compact_relative_time(3_600_000), "1h");
        assert_eq!(compact_relative_time(86_400_000), "1d");
        assert_eq!(compact_relative_time(7 * 86_400_000), "1w");
        assert_eq!(compact_relative_time(56 * 86_400_000), "1mo");
        assert_eq!(compact_relative_time(365 * 86_400_000), "1y");
    }
}
