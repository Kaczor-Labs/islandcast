// Ported from Tinycast, Tinycast/Features/Dictation/Model/DictationModel.swift,
// commit 63f29fd06813e8ddf4d32b14ad200accec1f543d, and
// Tinycast/Features/Dictation/Service/DictationModelDownloader.swift,
// commit da2c4e44238b166f774bd3d63e37d12b0616af94, AGPL-3.0-or-later.

//! Parakeet Ultra's pinned model, manifest checks and download progress.

use std::collections::BTreeSet;

use serde::Deserialize;

const REPOSITORY: &str = "FluidInference/parakeet-ultra-coreml";
const REVISION: &str = "95eaa59a39d4394f047a4dc5cce480388a60d1b6";
pub const DIRECTORY: &str = "parakeet-ultra";
pub const COMPONENTS: &[&str] = &[
    "Preprocessor.mlmodelc",
    "Encoder.mlmodelc",
    "Decoder.mlmodelc",
    "JointDecisionv3.mlmodelc",
    "parakeet_vocab.json",
];

/// The transfer of a single pinned, manifest-listed model file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModelFile {
    pub path: String,
    pub size: u64,
    pub sha256: Option<String>,
}

impl ModelFile {
    /// Returns the pinned HTTPS download location for this manifest entry.
    pub fn url(&self) -> String {
        let path = self
            .path
            .split('/')
            .map(|segment| {
                percent_encoding::utf8_percent_encode(segment, percent_encoding::NON_ALPHANUMERIC)
                    .to_string()
            })
            .collect::<Vec<_>>()
            .join("/");
        format!("https://huggingface.co/{REPOSITORY}/resolve/{REVISION}/{path}")
    }
}

/// Files needed for one complete Parakeet Ultra installation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Manifest {
    pub files: Vec<ModelFile>,
    pub total: u64,
}

/// A missing or invalid entry in the model repository's file list.
#[derive(Debug, thiserror::Error)]
pub enum ManifestError {
    #[error("invalid model tree")]
    Json(#[from] serde_json::Error),
    #[error("model tree does not contain every required component")]
    MissingComponent,
    #[error("unsafe or malformed model file entry {0:?}")]
    InvalidFile(String),
    #[error("model transfer size exceeds supported range")]
    Size,
}

impl Manifest {
    /// Returns the tree location for the pinned model revision.
    pub fn url() -> String {
        format!("https://huggingface.co/api/models/{REPOSITORY}/tree/{REVISION}?recursive=true")
    }

    /// Validates relative paths, required components and transfer sizes before writing files.
    pub fn parse(json: &[u8]) -> Result<Self, ManifestError> {
        #[derive(Deserialize)]
        struct Entry {
            path: String,
            #[serde(rename = "type")]
            kind: String,
            size: Option<i64>,
            lfs: Option<Lfs>,
        }

        #[derive(Deserialize)]
        struct Lfs {
            oid: String,
        }

        let entries = serde_json::from_slice::<Vec<Entry>>(json)?;
        let mut files = Vec::new();
        let mut paths = BTreeSet::new();
        let mut components = BTreeSet::new();
        let mut total = 0u64;
        for entry in entries.into_iter().filter(|entry| entry.kind == "file") {
            let mut segments = entry.path.split('/');
            let Some(first) = segments.next() else {
                continue;
            };
            if !COMPONENTS.contains(&first) {
                continue;
            }
            let size = entry.size.and_then(|size| u64::try_from(size).ok());
            let sha256 = entry.lfs.map(|lfs| lfs.oid);
            let invalid_path = |segment: &str| {
                segment.is_empty()
                    || matches!(segment, "." | "..")
                    || segment.bytes().any(|byte| matches!(byte, 0 | b'\\'))
            };
            let malformed_hash = sha256.as_ref().is_some_and(|hash| {
                hash.len() != 64 || !hash.bytes().all(|byte| byte.is_ascii_hexdigit())
            });
            if segments.any(invalid_path) || malformed_hash || !paths.insert(entry.path.clone()) {
                return Err(ManifestError::InvalidFile(entry.path));
            }
            let Some(size) = size else {
                return Err(ManifestError::InvalidFile(entry.path));
            };
            total = total.checked_add(size).ok_or(ManifestError::Size)?;
            components.insert(first.to_owned());
            files.push(ModelFile {
                path: entry.path,
                size,
                sha256,
            });
        }
        if components.len() != COMPONENTS.len() {
            return Err(ManifestError::MissingComponent);
        }
        for path in &paths {
            if path
                .match_indices('/')
                .any(|(index, _)| paths.contains(&path[..index]))
            {
                return Err(ManifestError::InvalidFile(path.clone()));
            }
        }
        Ok(Self { files, total })
    }
}

/// Bytes transferred across the selected model's required components.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ModelProgress {
    pub received: u64,
    pub total: u64,
}

impl ModelProgress {
    pub fn fraction(self) -> Option<f64> {
        (self.total > 0).then(|| self.received.min(self.total) as f64 / self.total as f64)
    }
}
