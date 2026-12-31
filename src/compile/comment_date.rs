#[cfg(target_os = "macos")]
pub(super) fn today_short() -> String {
    use objc2_foundation::{NSDate, NSDateFormatter, NSDateFormatterStyle};

    objc2::rc::autoreleasepool(|_| {
        NSDateFormatter::localizedStringFromDate_dateStyle_timeStyle(
            &NSDate::date(),
            NSDateFormatterStyle::ShortStyle,
            NSDateFormatterStyle::NoStyle,
        )
        .to_string()
    })
}

#[cfg(not(target_os = "macos"))]
pub(super) fn today_short() -> String {
    std::process::Command::new("/bin/date")
        .arg("+%x")
        .output()
        .ok()
        .filter(|output| output.status.success())
        .and_then(|output| String::from_utf8(output.stdout).ok())
        .map_or_else(String::new, |date| date.trim().to_owned())
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;

    #[test]
    fn today_short_returns_a_localized_nonempty_date() {
        let date = today_short();
        assert!(!date.trim().is_empty());
        assert_eq!(date.lines().count(), 1);
    }
}
