// Ported from Tinycast ea30b309809b1337a7716c4239a28a119d831fc5 (AGPL-3.0-or-later).
// Tinycast/Features/Clipboard/UI/ClipboardView.swift and Tinycast/Palette/PaletteMode.swift.

use std::path::Path;

use islandcast_core::clipboard::Calendar;
use objc2_app_kit::NSRunningApplication;
use objc2_foundation::{
    NSCalendar, NSCalendarOptions, NSCalendarUnit, NSDate, NSDateFormatter, NSDateFormatterStyle,
    NSString,
};
use objc2_uniform_type_identifiers::UTType;

fn date(unix_millis: i64) -> objc2::rc::Retained<NSDate> {
    NSDate::dateWithTimeIntervalSince1970(unix_millis as f64 / 1_000.)
}

fn millis(date: &NSDate) -> i64 {
    (date.timeIntervalSince1970() * 1_000.).round() as i64
}

/// Returns the user's local day, week and month boundaries around a Unix time in milliseconds.
pub fn calendar(now: i64) -> Calendar {
    let calendar = NSCalendar::currentCalendar();
    let today = calendar.startOfDayForDate(&date(now));
    let back = |days: isize| {
        calendar
            .dateByAddingUnit_value_toDate_options(
                NSCalendarUnit::Day,
                -days,
                &today,
                NSCalendarOptions::empty(),
            )
            .map_or_else(|| millis(&today), |date| millis(&date))
    };
    let weekday = calendar.component_fromDate(NSCalendarUnit::Weekday, &today);
    let first = calendar.firstWeekday() as isize;
    let day = calendar.component_fromDate(NSCalendarUnit::Day, &today);
    Calendar {
        today: millis(&today),
        yesterday: back(1),
        this_week: back((weekday - first).rem_euclid(7)),
        this_month: back(day - 1),
    }
}

/// Writes when an entry was copied: a relative day and the exact time.
pub fn copied_label(unix_millis: i64) -> String {
    let formatter = NSDateFormatter::new();
    formatter.setDateStyle(NSDateFormatterStyle::MediumStyle);
    formatter.setTimeStyle(NSDateFormatterStyle::MediumStyle);
    formatter.setDoesRelativeDateFormatting(true);
    formatter.stringFromDate(&date(unix_millis)).to_string()
}

/// Returns the system's name for a file's type, resolved from its extension.
pub fn file_type_name(path: &Path) -> Option<String> {
    let extension = path.extension()?.to_str()?;
    let kind = UTType::typeWithFilenameExtension(&NSString::from_str(extension))?;
    Some(kind.localizedDescription()?.to_string())
}

/// Returns a running application's name, for the title of a paste into it.
pub fn application_name(pid: i32) -> Option<String> {
    let application = NSRunningApplication::runningApplicationWithProcessIdentifier(pid)?;
    Some(application.localizedName()?.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY: i64 = 86_400_000;

    #[test]
    fn the_boundaries_step_back_from_now_and_never_pass_it() {
        let now = 1_700_000_000_000;
        let calendar = calendar(now);
        assert!(calendar.today <= now && now - calendar.today < DAY + 3_600_000);
        assert!(calendar.yesterday < calendar.today);
        assert!(calendar.this_week <= calendar.today);
        assert!(calendar.today - calendar.this_week < 7 * DAY + 3_600_000);
        assert!(calendar.this_month <= calendar.today);
        assert!(calendar.today - calendar.this_month < 31 * DAY + 3_600_000);
    }

    #[test]
    fn a_file_type_is_named_from_its_extension() {
        assert!(file_type_name(Path::new("/tmp/report.pdf")).is_some());
        assert_eq!(file_type_name(Path::new("/tmp/folder")), None);
        assert!(!copied_label(1_700_000_000_000).is_empty());
    }
}
