// Number formatting helpers shared by every module.
// Every number rendered in the UI must pass through this module.

/// Writes ASCII digits into `buf` and returns them without any separators.
fn unsigned_digits(mut value: u64, buf: &mut [u8; 20]) -> &str {
    let mut index = buf.len();
    loop {
        index -= 1;
        buf[index] = b'0' + (value % 10) as u8;
        value /= 10;
        if value == 0 {
            break;
        }
    }
    // The buffer only holds ASCII digits, so UTF-8 decoding always succeeds.
    std::str::from_utf8(&buf[index..]).unwrap_or("0")
}

/// Appends digits with a single space every three digits from the right.
fn push_grouped(out: &mut String, digits: &str) {
    let len = digits.len();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (len - index).is_multiple_of(3) {
            out.push(' ');
        }
        out.push(digit);
    }
}

/// Formats an unsigned integer with a space every three digits.
pub fn fmt_num(value: u64) -> String {
    let mut buffer = [0u8; 20];
    let digits = unsigned_digits(value, &mut buffer);
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    push_grouped(&mut out, digits);
    out
}

/// Formats a byte count with grouped digits and a binary unit suffix.
pub fn fmt_bytes(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];

    let mut value = bytes;
    let mut unit = 0;
    while value >= 1024 && unit + 1 < UNITS.len() {
        value = (value + 512) / 1024;
        unit += 1;
    }

    format!("{} {}", fmt_num(value), UNITS[unit])
}

/// Converts a fractional value into a rounded, grouped percentage integer.
fn percent_value(fraction: f32) -> u64 {
    if !fraction.is_finite() {
        return 0;
    }
    let scaled = (fraction as f64 * 100.0).round();
    if scaled <= 0.0 {
        0
    } else if scaled >= u64::MAX as f64 {
        u64::MAX
    } else {
        scaled as u64
    }
}

/// Formats a zoom factor as a grouped percentage.
pub fn fmt_zoom(zoom: f32) -> String {
    let zoom = if zoom.is_finite() { zoom.max(0.0) } else { 0.0 };
    format!("{} %", fmt_num(percent_value(zoom)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groups_digits() {
        assert_eq!(fmt_num(0), "0");
        assert_eq!(fmt_num(7), "7");
        assert_eq!(fmt_num(999), "999");
        assert_eq!(fmt_num(1_000), "1 000");
        assert_eq!(fmt_num(12_322), "12 322");
        assert_eq!(fmt_num(1_048_576), "1 048 576");
        assert_eq!(fmt_num(u64::MAX), "18 446 744 073 709 551 615");
    }

    #[test]
    fn formats_bytes() {
        assert_eq!(fmt_bytes(0), "0 B");
        assert_eq!(fmt_bytes(984), "984 B");
        assert_eq!(fmt_bytes(1_023), "1 023 B");
        assert_eq!(fmt_bytes(1_024), "1 KB");
        assert_eq!(fmt_bytes(1_536), "2 KB");
        assert_eq!(fmt_bytes(12_000), "12 KB");
        assert_eq!(fmt_bytes(1_048_576), "1 MB");
        assert_eq!(fmt_bytes(3 * 1_024 * 1_024), "3 MB");
        assert_eq!(fmt_bytes(1_024 * 1_024 * 1_024), "1 GB");
        assert_eq!(fmt_bytes(1_024u64.pow(4)), "1 TB");
    }

    #[test]
    fn formats_zoom_and_percent() {
        assert_eq!(fmt_zoom(1.28), "128 %");
        assert_eq!(fmt_zoom(1.0), "100 %");
        assert_eq!(fmt_zoom(0.356), "36 %");
    }
}
