//! Clock in the status bar, with time left until the end of an exam (`[editor] exam_end`).

/// Local hour and minute now (the system's time zone).
pub fn local_hm() -> Option<(u32, u32)> {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).ok()?.as_secs();
    // The type comes from localtime_r: naming `time_t` warns on musl (its width changes there).
    let t = now.try_into().ok()?;
    // SAFETY: `tm` is plain data, zeroed is a valid value; localtime_r writes only into it.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    // SAFETY: both pointers are valid for the call; localtime_r is thread-safe.
    let ok = unsafe { !libc::localtime_r(&t, &mut tm).is_null() };
    ok.then(|| (u32::try_from(tm.tm_hour).unwrap_or(0), u32::try_from(tm.tm_min).unwrap_or(0)))
}

/// `11:30` or `9:05` → (11, 30); anything else `None`.
pub fn parse_hm(s: &str) -> Option<(u32, u32)> {
    let (h, m) = s.trim().split_once(':')?;
    // Plain digits only: `parse` also takes a sign (`11:+05`) and any number of zeros (`11:005`).
    // One minute digit (`11:5`) was always taken as 11:05 and stays so.
    let digits =
        |t: &str, n: std::ops::RangeInclusive<usize>| n.contains(&t.len()) && t.bytes().all(|b| b.is_ascii_digit());
    if !digits(h, 1..=2) || !digits(m, 1..=2) {
        return None;
    }
    let (h, m) = (h.parse::<u32>().ok()?, m.parse::<u32>().ok()?);
    (h < 24 && m < 60).then_some((h, m))
}

/// The status-bar text and whether it warns (under 15 minutes left, or over): `14:05`,
/// `14:05 · noch 1:25`, `14:05 · noch 12 min`, `14:05 · Zeit um`. An end more than 12 hours ahead
/// counts as passed (it was earlier today).
pub fn status(now: (u32, u32), end: Option<(u32, u32)>) -> (String, bool) {
    let clock = format!("{:02}:{:02}", now.0, now.1);
    let Some(end) = end else { return (clock, false) };
    let (n, e) = (now.0 * 60 + now.1, end.0 * 60 + end.1);
    let left = (e + 24 * 60 - n) % (24 * 60);
    if left == 0 || left > 12 * 60 {
        return (format!("{clock} · Zeit um"), true);
    }
    let rest = if left >= 60 { format!("{}:{:02}", left / 60, left % 60) } else { format!("{left} min") };
    (format!("{clock} · noch {rest}"), left < 15)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn countdown_to_the_end() {
        assert_eq!(status((9, 5), None), ("09:05".into(), false));
        assert_eq!(status((10, 5), Some((11, 30))), ("10:05 · noch 1:25".into(), false));
        assert_eq!(status((11, 18), Some((11, 30))), ("11:18 · noch 12 min".into(), true));
        assert_eq!(status((11, 30), Some((11, 30))), ("11:30 · Zeit um".into(), true));
        assert_eq!(status((11, 45), Some((11, 30))), ("11:45 · Zeit um".into(), true));
        assert_eq!(status((23, 50), Some((0, 20))), ("23:50 · noch 30 min".into(), false), "over midnight");
        assert_eq!(parse_hm(" 11:30 "), Some((11, 30)));
        assert_eq!(parse_hm("9:05"), Some((9, 5)));
        assert_eq!(parse_hm("09:05"), Some((9, 5)));
        assert_eq!(parse_hm("0:00"), Some((0, 0)));
        assert_eq!(parse_hm("11:5"), Some((11, 5)));
        for bad in ["", "24:00", "11:60", "11", "a:b", "11:300", "11:+05", "11:005", "+9:05", "011:30", "11: 05"] {
            assert_eq!(parse_hm(bad), None, "{bad}");
        }
        let (h, m) = local_hm().unwrap();
        assert!(h < 24 && m < 60);
    }
}
