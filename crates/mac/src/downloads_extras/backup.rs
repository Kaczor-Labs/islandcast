//! macOS typed preference access for the backup journal.

use islandcast_core::downloads_extras::backup::{Preference, PreferenceError, System};
use objc2_core_foundation::{
    CFBoolean, CFNumber, CFPreferencesCopyValue, CFPreferencesSetValue, CFPreferencesSynchronize,
    CFPropertyList, CFString, kCFPreferencesAnyHost, kCFPreferencesCurrentUser,
};

const DOMAIN: &str = "com.apple.AMPDevicesClient";
const KEY: &str = "AutomaticDeviceBackupsDisabled";

/// The exact current-user, any-host preferences layer consulted for Finder sync.
#[derive(Clone, Copy, Debug, Default)]
pub struct FinderPreferences;

impl System for FinderPreferences {
    fn read(&mut self) -> Result<Preference, PreferenceError> {
        // SAFETY: these exported constants remain valid for the process lifetime.
        let (user, host) = unsafe { (kCFPreferencesCurrentUser, kCFPreferencesAnyHost) };
        let Some(value) = CFPreferencesCopyValue(
            &CFString::from_str(KEY),
            &CFString::from_str(DOMAIN),
            user,
            host,
        ) else {
            return Ok(Preference::Absent);
        };
        if let Some(boolean) = value.downcast_ref::<CFBoolean>() {
            return Ok(Preference::Boolean(boolean.as_bool()));
        }
        if let Some(number) = value.downcast_ref::<CFNumber>() {
            return if number.is_float_type() {
                number
                    .as_f64()
                    .map(Preference::real)
                    .ok_or(PreferenceError::Unsupported)
            } else {
                number
                    .as_i64()
                    .map(Preference::Integer)
                    .ok_or(PreferenceError::Unsupported)
            };
        }
        value
            .downcast_ref::<CFString>()
            .map(|value| Preference::Text(value.to_string()))
            .ok_or(PreferenceError::Unsupported)
    }

    fn write(&mut self, value: &Preference) -> Result<(), PreferenceError> {
        match value {
            Preference::Absent => synchronize(None),
            Preference::Boolean(value) => synchronize(Some(CFBoolean::new(*value).as_ref())),
            Preference::Integer(value) => synchronize(Some(CFNumber::new_i64(*value).as_ref())),
            Preference::Real(value) => {
                synchronize(Some(CFNumber::new_f64(f64::from_bits(*value)).as_ref()))
            }
            Preference::Text(value) => synchronize(Some(CFString::from_str(value).as_ref())),
        }
    }
}

fn synchronize(value: Option<&CFPropertyList>) -> Result<(), PreferenceError> {
    let key = CFString::from_str(KEY);
    let domain = CFString::from_str(DOMAIN);
    // SAFETY: all values are property-list scalars and the preference constants are valid.
    let (user, host) = unsafe {
        let user = kCFPreferencesCurrentUser;
        let host = kCFPreferencesAnyHost;
        CFPreferencesSetValue(&key, value, &domain, user, host);
        (user, host)
    };
    if CFPreferencesSynchronize(&domain, user, host) {
        Ok(())
    } else {
        Err(PreferenceError::Synchronize)
    }
}
