// Ported from Tinycast, Tinycast/Features/Snippets/Model/SnippetTemplateEngine.swift,
// ea30b309809b1337a7716c4239a28a119d831fc5, AGPL-3.0-or-later.

use islandcast_core::text_items::placeholders::{DateField, DatePart, DateRequest, DynamicValues};
use objc2::rc::Retained;
use objc2_foundation::{
    NSCalendar, NSCalendarOptions, NSCalendarUnit, NSDate, NSDateFormatter, NSDateFormatterStyle,
    NSLocale, NSString, NSTimeZone, ns_string,
};

/// An immutable snapshot of the local clock, zone, calendar and locale for one run.
#[derive(Clone, Debug)]
pub struct Clock {
    date: Retained<NSDate>,
    calendar: Retained<NSCalendar>,
    zone: Retained<NSTimeZone>,
    locale: Retained<NSLocale>,
}

impl Clock {
    /// Capture the system clock once before prompting for any inputs.
    pub fn capture() -> Self {
        Self::at(NSDate::now())
    }

    /// Capture local settings for an explicitly supplied Unix timestamp.
    pub fn at_unix_seconds(seconds: f64) -> Self {
        Self::at(NSDate::dateWithTimeIntervalSince1970(seconds))
    }

    fn at(date: Retained<NSDate>) -> Self {
        let calendar = NSCalendar::currentCalendar();
        let zone = calendar.timeZone();
        let locale = NSLocale::currentLocale();
        Self {
            date,
            calendar,
            zone,
            locale,
        }
    }
}

impl DynamicValues for Clock {
    fn format_date(&self, request: &DateRequest) -> String {
        let mut date = self.date.clone();
        for offset in &request.offsets {
            let unit = match offset.field {
                DateField::Minute => NSCalendarUnit::Minute,
                DateField::Hour => NSCalendarUnit::Hour,
                DateField::Day => NSCalendarUnit::Day,
                DateField::Month => NSCalendarUnit::Month,
                DateField::Year => NSCalendarUnit::Year,
            };
            if let Some(adjusted) = self.calendar.dateByAddingUnit_value_toDate_options(
                unit,
                offset.amount as isize,
                &date,
                NSCalendarOptions::empty(),
            ) {
                date = adjusted;
            }
        }
        let formatter = NSDateFormatter::new();
        let locale = request
            .locale
            .as_ref()
            .map(|locale| NSLocale::localeWithLocaleIdentifier(&NSString::from_str(locale)));
        formatter.setLocale(Some(locale.as_deref().unwrap_or(&self.locale)));
        formatter.setCalendar(Some(&self.calendar));
        formatter.setTimeZone(Some(&self.zone));

        if let Some(format) = &request.format {
            formatter.setDateFormat(Some(&NSString::from_str(format)));
        } else {
            match request.part {
                DatePart::Date => formatter.setDateStyle(NSDateFormatterStyle::MediumStyle),
                DatePart::Time => formatter.setTimeStyle(NSDateFormatterStyle::ShortStyle),
                DatePart::DateTime => {
                    formatter.setDateStyle(NSDateFormatterStyle::MediumStyle);
                    formatter.setTimeStyle(NSDateFormatterStyle::ShortStyle);
                }
                DatePart::Weekday => formatter.setDateFormat(Some(ns_string!("EEEE"))),
            }
        }
        formatter.stringFromDate(&date).to_string()
    }

    fn uuid(&self) -> String {
        uuid::Uuid::new_v4().to_string().to_ascii_uppercase()
    }
}

#[cfg(test)]
mod tests {
    use objc2::AnyThread;

    use super::*;
    use islandcast_core::text_items::placeholders::DateOffset;

    #[test]
    fn formats_fixed_calendar_and_applies_offsets_in_order() {
        let calendar =
            NSCalendar::initWithCalendarIdentifier(NSCalendar::alloc(), ns_string!("gregorian"))
                .unwrap();
        let zone = NSTimeZone::timeZoneWithName(ns_string!("UTC")).unwrap();
        calendar.setTimeZone(&zone);
        let locale = NSLocale::localeWithLocaleIdentifier(ns_string!("en_US_POSIX"));
        let clock = Clock {
            date: NSDate::dateWithTimeIntervalSince1970(1_706_702_400.0),
            calendar,
            zone,
            locale,
        };
        let request = DateRequest {
            part: DatePart::Date,
            format: Some("yyyy-MM-dd HH:mm".into()),
            locale: None,
            offsets: vec![
                DateOffset {
                    amount: 1,
                    field: DateField::Month,
                },
                DateOffset {
                    amount: 1,
                    field: DateField::Day,
                },
                DateOffset {
                    amount: -30,
                    field: DateField::Minute,
                },
            ],
        };
        assert_eq!(clock.format_date(&request), "2024-03-01 11:30");
        assert_eq!(
            clock.format_date(&DateRequest {
                part: DatePart::Weekday,
                format: None,
                locale: Some("fr_FR".into()),
                offsets: Vec::new(),
            }),
            "mercredi"
        );
    }
}
