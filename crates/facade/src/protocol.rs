use std::{collections::VecDeque, path::Path, str};

use core_rules::storage::{self, StoreHealth};
use serde::{Deserialize, Serialize};

use crate::{
    INTERNAL, INVALID_ENVELOPE, INVALID_UTF8, IcBuf, QUEUE_FULL, Status, UNSUPPORTED_VERSION,
};

const ENVELOPE_VERSION: u32 = 1;

pub(super) const MAX_EFFECTS: usize = 32;

#[derive(Debug, Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Kind {
    StoreHealth,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Request {
    #[serde(rename = "version")]
    _version: u32,
    request_id: u64,
    generation_id: u64,
    kind: Kind,
}

#[derive(Deserialize)]
struct Version {
    version: u32,
}

/// Returns UTF-8 text that starts as a JSON object, so serde never reads an array as a struct.
pub(crate) fn object_text(bytes: &[u8]) -> Result<&str, Status> {
    let text = str::from_utf8(bytes).map_err(|_| INVALID_UTF8)?;
    if !text.trim_start().starts_with('{') {
        return Err(INVALID_ENVELOPE);
    }
    Ok(text)
}

pub(super) fn decode(bytes: &[u8]) -> Result<Request, Status> {
    let text = object_text(bytes)?;
    let version: Version = serde_json::from_str(text).map_err(|_| INVALID_ENVELOPE)?;
    if version.version != ENVELOPE_VERSION {
        return Err(UNSUPPORTED_VERSION);
    }
    serde_json::from_str(text).map_err(|_| INVALID_ENVELOPE)
}

#[derive(Debug, Serialize)]
struct Effect {
    revision: u64,
    request_id: u64,
    generation_id: u64,
    kind: Kind,
    storage: StoreHealth,
}

#[derive(Serialize)]
struct Effects<'queue> {
    version: u32,
    effects: &'queue VecDeque<Effect>,
}

#[derive(Default)]
pub(super) struct Palette {
    revision: u64,
    effects: VecDeque<Effect>,
}

impl Palette {
    pub(super) fn call(&mut self, request: Request, data: Option<&Path>) -> Result<bool, Status> {
        if self.effects.len() == MAX_EFFECTS {
            return Err(QUEUE_FULL);
        }
        let revision = self.revision.checked_add(1).ok_or(INTERNAL)?;
        let storage = match request.kind {
            Kind::StoreHealth => storage::health(data),
        };
        let wake = self.effects.is_empty();
        self.effects.push_back(Effect {
            revision,
            request_id: request.request_id,
            generation_id: request.generation_id,
            kind: request.kind,
            storage,
        });
        self.revision = revision;
        Ok(wake)
    }

    pub(super) fn drain(&mut self) -> Result<IcBuf, Status> {
        if self.effects.is_empty() {
            return Ok(IcBuf::default());
        }
        let bytes = serde_json::to_vec(&Effects {
            version: ENVELOPE_VERSION,
            effects: &self.effects,
        })
        .map_err(|_| INTERNAL)?;
        let out = IcBuf::from_bytes(bytes)?;
        self.effects.clear();
        Ok(out)
    }
}
