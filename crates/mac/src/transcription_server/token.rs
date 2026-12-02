// Ported from the Tinycast fork, Tinycast/Features/DictationSharing/Service/DictationServer.swift
// and Settings/DictationSharingSection.swift, commit fa0347111a49e004c6fe2ea2f0491eb41c5d1b1b,
// AGPL-3.0-or-later.

use std::fmt::Write;

use objc2::runtime::ProtocolObject;
use objc2_app_kit::{
    NSPasteboard, NSPasteboardContentsOptions, NSPasteboardItem, NSPasteboardTypeString,
};
use objc2_foundation::{NSArray, NSData, NSString, ns_string};
use security_framework::passwords::{get_generic_password, set_generic_password};

const SERVICE: &str = "tools.kaczor.islandcast.transcription-server";
const ACCOUNT: &str = "Bearer token";
const ITEM_NOT_FOUND: i32 = -25300;

pub(super) fn load() -> Result<String, super::StartError> {
    match get_generic_password(SERVICE, ACCOUNT) {
        Ok(bytes) if bytes.len() == 64 && bytes.iter().all(u8::is_ascii_hexdigit) => {
            String::from_utf8(bytes).map_err(|_| super::StartError::Token)
        }
        Err(error) if error.code() == ITEM_NOT_FOUND => generate(),
        _ => Err(super::StartError::Token),
    }
}

pub(super) fn generate() -> Result<String, super::StartError> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|_| super::StartError::Token)?;
    let mut token = String::with_capacity(64);
    for byte in bytes {
        write!(token, "{byte:02x}").expect("writing to a String cannot fail");
    }
    set_generic_password(SERVICE, ACCOUNT, token.as_bytes())
        .map_err(|_| super::StartError::Token)?;
    Ok(token)
}

pub(super) fn copy(token: &str) -> bool {
    let item = NSPasteboardItem::new();
    // SAFETY: the system pasteboard type names a plain string.
    let plain = unsafe { NSPasteboardTypeString };
    if !item.setData_forType(&NSData::new(), ns_string!("org.nspasteboard.ConcealedType"))
        || !item.setString_forType(&NSString::from_str(token), plain)
    {
        return false;
    }
    let board = NSPasteboard::generalPasteboard();
    board.prepareForNewContentsWithOptions(NSPasteboardContentsOptions::CurrentHostOnly);
    board.writeObjects(&NSArray::from_slice(&[ProtocolObject::from_ref(&*item)]))
}
