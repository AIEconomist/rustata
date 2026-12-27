//! `clock(s, mask [, topyear])` parsing (milliseconds since `01jan1960 00:00:00.000`).

/// Milliseconds since `01jan1960` for `s` read through the `clock()` mask (`None` = missing).
#[must_use]
pub fn parse_clock(s: &[u8], mask: &[u8], topyear: Option<f64>) -> Option<i64> {
    rustata_mata::MataReal::parse_clock(s, mask, topyear)
}

#[cfg(test)]
mod tests {
    use super::parse_clock;

    #[test]
    fn clock_masks_follow_stata() {
        let c = |s: &str, m: &str| parse_clock(s.as_bytes(), m.as_bytes(), None);
        assert_eq!(c("2020-01-02 03:04:05", "YMDhms"), Some(1_893_553_445_000));
        assert_eq!(c("20200102 030405", "YMDhms"), Some(1_893_553_445_000));
        assert_eq!(c("2020-01-02 0304", "YMDhm"), Some(1_893_553_440_000));
        assert_eq!(c("2020/1/2 12:04:05 am", "YMDhms"), Some(1_893_542_645_000));
        assert_eq!(c("2020-01-02 3 P.M.", "YMDh"), Some(1_893_596_400_000));
        assert_eq!(
            c("2020-01-02 03:04:05.5", "YMDhms"),
            Some(1_893_553_445_500)
        );
        assert_eq!(c("2020-01-02 03:04:05.", "YMDhms"), Some(1_893_553_445_000));
        assert_eq!(c("2020-01-02 03:04:05.123456", "YMDhms"), None);
        assert_eq!(c("2020-01-02 03:04.5", "YMDhm"), None);
        assert_eq!(c("1959-12-31 23:59:59.999", "YMDhms"), Some(-1));
        assert_eq!(c("2020-01-02 03:04:05", "YMD###"), Some(1_893_542_400_000));
        assert_eq!(c("2020-01-02 03:04:05", "ymdhms"), None);
        assert_eq!(c("2020-01-02T03:04:05", "YMDhms"), None);
        assert_eq!(c("2020-01-02 24:00", "YMDhm"), None);
        assert_eq!(c("Jan 2, 2020 3:04:05", "MDYhms"), Some(1_893_553_445_000));
        assert_eq!(
            parse_clock(b"1/2/20 3:04:05.25", b"MDYhms", Some(2040.0)),
            Some(1_893_553_445_250)
        );
    }
}
