// Ported from Tinycast, Tinycast/Features/Quicklinks/Model/QuicklinkArchive.swift,
// ea30b309809b1337a7716c4239a28a119d831fc5, AGPL-3.0-or-later.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

use super::{Bindings, Draft, Error, Id, Quicklink, Ranking};

const VERSION: u64 = 1;
const NANOS_PER_MILLISECOND: i128 = 1_000_000;

/// The result of a committed import, with duplicates separate from malformed rows.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ImportReport {
    /// Rows added with fresh identities.
    pub imported: usize,
    /// Rows whose folded name or trimmed destination was already present.
    pub duplicates: usize,
    /// Invalid rows described by their original positions.
    pub invalid: Vec<ImportRowError>,
}

impl ImportReport {
    /// Count all rows that were not added.
    pub fn skipped(&self) -> usize {
        self.duplicates + self.invalid.len()
    }
}

/// A rejected row and its validation reason.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ImportRowError {
    /// Zero-based row position in the input array.
    pub index: usize,
    /// Explanation suitable for a transfer report.
    pub reason: String,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ArchiveRow {
    #[serde(skip_serializing_if = "Option::is_none")]
    id: Option<String>,
    name: String,
    link: String,
    #[serde(rename = "openWithBundleID", skip_serializing_if = "Option::is_none")]
    bundle_id: Option<String>,
    #[serde(rename = "iconSymbol", skip_serializing_if = "Option::is_none")]
    icon: Option<String>,
    // Tinycast/Features/Quicklinks/Model/Quicklink.swift:79-81 treats null like a missing flag.
    #[serde(rename = "isEnabled", default)]
    enabled: Option<bool>,
    #[serde(rename = "showsInRootSearch", default)]
    show_in_root: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pinned_at: Option<String>,
    created_at: Option<String>,
}

impl ArchiveRow {
    fn from_row(row: &Quicklink) -> Result<Self, Error> {
        Ok(Self {
            id: Some(row.id.as_str().to_owned()),
            name: row.draft.name.clone(),
            link: row.draft.link.clone(),
            bundle_id: row.draft.bundle_id.clone(),
            icon: row.draft.icon.clone(),
            enabled: Some(row.enabled),
            show_in_root: Some(row.draft.show_in_root),
            pinned_at: row.pinned_at.map(date_string).transpose()?,
            created_at: Some(date_string(row.created_at)?),
        })
    }

    fn into_row(self, now: i64) -> Result<Quicklink, Error> {
        let pinned_at = self.pinned_at.as_deref().map(parse_date).transpose()?;
        let created_at = self
            .created_at
            .as_deref()
            .map(parse_date)
            .transpose()?
            .unwrap_or(now);
        let draft = Draft {
            name: self.name,
            link: self.link,
            bundle_id: self.bundle_id,
            icon: self.icon,
            show_in_root: self.show_in_root.unwrap_or(true),
            pinned: pinned_at.is_some(),
        }
        .validated()?;
        Ok(Quicklink {
            id: Id::new(),
            draft,
            enabled: self.enabled.unwrap_or(true),
            created_at,
            pinned_at,
            bindings: Bindings::default(),
            ranking: Ranking::default(),
        })
    }
}

fn date_string(millis: i64) -> Result<String, Error> {
    OffsetDateTime::from_unix_timestamp_nanos(i128::from(millis) * NANOS_PER_MILLISECOND)
        .map_err(|_| Error::InvalidDate)?
        .format(&Rfc3339)
        .map_err(|_| Error::InvalidDate)
}

fn parse_date(value: &str) -> Result<i64, Error> {
    let date = OffsetDateTime::parse(value, &Rfc3339).map_err(|_| Error::InvalidDate)?;
    i64::try_from(
        date.unix_timestamp_nanos()
            .div_euclid(NANOS_PER_MILLISECOND),
    )
    .map_err(|_| Error::InvalidDate)
}

#[derive(Serialize)]
struct Archive {
    version: u64,
    quicklinks: Vec<ArchiveRow>,
}

pub(super) fn encode(rows: &[Quicklink]) -> Result<Vec<u8>, Error> {
    if rows.is_empty() {
        return Err(Error::EmptyArchive);
    }
    let archive = Archive {
        version: VERSION,
        quicklinks: rows
            .iter()
            .map(ArchiveRow::from_row)
            .collect::<Result<_, _>>()?,
    };
    serde_json::to_vec_pretty(&archive).map_err(invalid_archive)
}

pub(super) fn decode(
    json: &[u8],
    now: i64,
) -> Result<(Vec<Quicklink>, Vec<ImportRowError>), Error> {
    let input: Value = serde_json::from_slice(json).map_err(invalid_archive)?;
    let rows = match input {
        Value::Array(rows) => rows,
        Value::Object(mut object)
            if object.get("version").and_then(Value::as_u64) == Some(VERSION) =>
        {
            match object.remove("quicklinks") {
                Some(Value::Array(rows)) => rows,
                _ => return Err(Error::InvalidArchive(None)),
            }
        }
        _ => return Err(Error::InvalidArchive(None)),
    };
    if rows.is_empty() {
        return Err(Error::EmptyArchive);
    }

    let mut valid = Vec::new();
    let mut invalid = Vec::new();
    for (index, row) in rows.into_iter().enumerate() {
        let row: Result<ArchiveRow, _> = serde_json::from_value(row);
        let result = row
            .map_err(|error| error.to_string())
            .and_then(|row| row.into_row(now).map_err(|error| error.to_string()));
        match result {
            Ok(row) => valid.push(row),
            Err(reason) => invalid.push(ImportRowError { index, reason }),
        }
    }
    Ok((valid, invalid))
}

fn invalid_archive(error: serde_json::Error) -> Error {
    Error::InvalidArchive(Some(Box::new(error)))
}
