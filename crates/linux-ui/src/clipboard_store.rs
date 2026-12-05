use std::collections::hash_map::DefaultHasher;
use std::fs;
use std::hash::{Hash, Hasher};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use islandcast_core::clipboard::{
    Content as CoreContent, Entry as CoreEntry, EntryId, MAX_TEXT_LENGTH, TypeFilter,
};
use islandcast_linux::data_control::Clip;
use serde_json::{Value, json};

use crate::settings_store::atomic_write_private;

pub const MAX_IMAGE_BLOB_BYTES: usize = 4 * 1024 * 1024;
pub const MAX_IMAGE_BLOBS: usize = 64;
pub const MAX_HISTORY_FILE_BYTES: u64 = 8 * 1024 * 1024;
/// Serialized JSON budget strictly under `MAX_HISTORY_FILE_BYTES` so `save()` never writes a
/// history file that `load()` would reject on restart.
pub const MAX_HISTORY_SAVE_BYTES: usize = 6 * 1024 * 1024;

fn unix_now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ClipKind {
    Text(String),
    Image {
        mime: String,
        blob_file: String,
        size_bytes: usize,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClipItem {
    pub id: u64,
    pub kind: ClipKind,
    pub fingerprint: String,
    pub copied_at: i64,
    pub pinned: bool,
}

impl ClipItem {
    pub fn core_entry(&self, blobs_dir: &Path) -> CoreEntry {
        let content = match &self.kind {
            ClipKind::Text(text) => CoreContent::Text(text.clone()),
            ClipKind::Image { blob_file, .. } => CoreContent::Image(blobs_dir.join(blob_file)),
        };
        let copied_ms = self.copied_at.saturating_mul(1000);
        CoreEntry {
            id: EntryId::detached(self.id as i64),
            content,
            copied_at: copied_ms,
            source: None,
            pinned_at: self.pinned.then_some(copied_ms),
        }
    }

    pub fn type_filter(&self, blobs_dir: &Path) -> TypeFilter {
        self.core_entry(blobs_dir).kind()
    }

    pub fn excerpt(&self, blobs_dir: &Path) -> String {
        match &self.kind {
            ClipKind::Text(_) => self.core_entry(blobs_dir).excerpt(),
            ClipKind::Image {
                mime, size_bytes, ..
            } => format!("Image ({mime}, {})", format_bytes(*size_bytes)),
        }
    }

    pub fn color_rgba(&self, blobs_dir: &Path) -> Option<[f32; 4]> {
        self.core_entry(blobs_dir).color()
    }

    pub fn mime(&self) -> &str {
        match &self.kind {
            ClipKind::Text(_) => "text/plain;charset=utf-8",
            ClipKind::Image { mime, .. } => mime.as_str(),
        }
    }

    pub fn size_bytes(&self) -> usize {
        match &self.kind {
            ClipKind::Text(t) => t.len(),
            ClipKind::Image { size_bytes, .. } => *size_bytes,
        }
    }
}

pub fn format_bytes(bytes: usize) -> String {
    if bytes >= 1024 * 1024 {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    } else if bytes >= 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else {
        format!("{bytes} B")
    }
}

fn fingerprint_bytes(tag: &str, bytes: &[u8]) -> String {
    let mut h1 = DefaultHasher::new();
    tag.hash(&mut h1);
    bytes.len().hash(&mut h1);
    bytes.hash(&mut h1);
    let mut h2 = DefaultHasher::new();
    bytes.iter().rev().take(256).for_each(|b| b.hash(&mut h2));
    tag.len().hash(&mut h2);
    format!("{:016x}{:016x}", h1.finish(), h2.finish())
}

fn ext_for_mime(mime: &str) -> &'static str {
    match mime.to_ascii_lowercase().as_str() {
        "image/png" => "png",
        "image/jpeg" => "jpg",
        "image/webp" => "webp",
        "image/gif" => "gif",
        "image/bmp" => "bmp",
        _ => "bin",
    }
}

#[derive(Clone, Debug)]
pub struct ClipboardStore {
    root: Option<PathBuf>,
    items: Vec<ClipItem>,
    next_id: u64,
    max_items: usize,
    retention_days: u32,
    max_save_bytes: usize,
}

impl ClipboardStore {
    pub fn open(root: PathBuf, max_items: usize, retention_days: u32) -> Self {
        Self::open_optional_at(Some(root), max_items, retention_days, unix_now_secs())
    }

    pub fn open_at(root: PathBuf, max_items: usize, retention_days: u32, now_unix: i64) -> Self {
        Self::open_optional_at(Some(root), max_items, retention_days, now_unix)
    }

    pub fn open_optional(root: Option<PathBuf>, max_items: usize, retention_days: u32) -> Self {
        Self::open_optional_at(root, max_items, retention_days, unix_now_secs())
    }

    pub fn open_optional_at(
        root: Option<PathBuf>,
        max_items: usize,
        retention_days: u32,
        now_unix: i64,
    ) -> Self {
        let mut store = Self {
            root,
            items: Vec::new(),
            next_id: 1,
            max_items: max_items.clamp(20, 2000),
            retention_days,
            max_save_bytes: MAX_HISTORY_SAVE_BYTES,
        };
        store.load();
        let before = store.items.len();
        store.prune(now_unix);
        if store.items.len() != before {
            let _ = store.save();
        }
        store
    }

    #[cfg(test)]
    fn set_save_budget_for_test(&mut self, max_save_bytes: usize) {
        self.max_save_bytes = max_save_bytes;
    }

    pub fn set_limits(&mut self, max_items: usize, retention_days: u32, now_unix: i64) {
        self.max_items = max_items.clamp(20, 2000);
        self.retention_days = retention_days;
        self.prune(now_unix);
        let _ = self.save();
    }

    pub fn blobs_dir(&self) -> PathBuf {
        self.root
            .as_ref()
            .map(|r| r.join("blobs"))
            .unwrap_or_default()
    }

    fn history_path(&self) -> Option<PathBuf> {
        self.root.as_ref().map(|r| r.join("history.json"))
    }

    pub fn items(&self) -> &[ClipItem] {
        &self.items
    }

    pub fn push_clip(&mut self, clip: Clip, now_unix: i64) -> bool {
        let (kind, fp) = match clip {
            Clip::Text(text) => {
                if text.trim().is_empty() || text.chars().count() > MAX_TEXT_LENGTH {
                    return false;
                }
                let fp = fingerprint_bytes("text", text.as_bytes());
                (ClipKind::Text(text), fp)
            }
            Clip::Image { mime, bytes } => {
                if bytes.is_empty() || bytes.len() > MAX_IMAGE_BLOB_BYTES {
                    return false;
                }
                let Some(root) = &self.root else {
                    return false;
                };
                let fp = fingerprint_bytes(&mime, &bytes);
                if let Some(pos) = self.items.iter().position(|it| it.fingerprint == fp) {
                    let mut existing = self.items.remove(pos);
                    existing.copied_at = now_unix;
                    self.items.insert(0, existing);
                    self.sort_pinned_first();
                    let _ = self.save();
                    return true;
                }
                let id = self.next_id;
                let file_name = format!("{id}.{}", ext_for_mime(&mime));
                let blob_path = root.join("blobs").join(&file_name);
                if atomic_write_private(&blob_path, &bytes).is_err() {
                    return false;
                }
                (
                    ClipKind::Image {
                        mime,
                        blob_file: file_name,
                        size_bytes: bytes.len(),
                    },
                    fp,
                )
            }
        };

        if let Some(pos) = self.items.iter().position(|it| it.fingerprint == fp) {
            let mut existing = self.items.remove(pos);
            existing.copied_at = now_unix;
            self.items.insert(0, existing);
        } else {
            let id = self.next_id;
            self.next_id = self.next_id.saturating_add(1);
            self.items.insert(
                0,
                ClipItem {
                    id,
                    kind,
                    fingerprint: fp,
                    copied_at: now_unix,
                    pinned: false,
                },
            );
        }
        self.sort_pinned_first();
        self.prune(now_unix);
        let _ = self.save();
        true
    }

    pub fn toggle_pin(&mut self, id: u64) -> bool {
        let Some(item) = self.items.iter_mut().find(|it| it.id == id) else {
            return false;
        };
        item.pinned = !item.pinned;
        self.sort_pinned_first();
        let _ = self.save();
        true
    }

    pub fn delete(&mut self, id: u64) -> bool {
        let Some(pos) = self.items.iter().position(|it| it.id == id) else {
            return false;
        };
        let removed = self.items.remove(pos);
        self.remove_blob(&removed);
        let _ = self.save();
        true
    }

    pub fn clear_unpinned(&mut self) {
        let mut kept = Vec::with_capacity(self.items.len());
        let mut removed = Vec::new();
        for item in self.items.drain(..) {
            if item.pinned {
                kept.push(item);
            } else {
                removed.push(item);
            }
        }
        self.items = kept;
        for item in removed {
            self.remove_blob(&item);
        }
        let _ = self.save();
    }

    pub fn clear_all(&mut self) {
        let removed = std::mem::take(&mut self.items);
        for item in removed {
            self.remove_blob(&item);
        }
        let _ = self.save();
    }

    pub fn filter(&self, query: &str, kind_filter: TypeFilter) -> Vec<&ClipItem> {
        let q = query.trim().to_ascii_lowercase();
        let blobs = self.blobs_dir();
        self.items
            .iter()
            .filter(|item| {
                if kind_filter != TypeFilter::All && item.type_filter(&blobs) != kind_filter {
                    return false;
                }
                if q.is_empty() {
                    return true;
                }
                match &item.kind {
                    ClipKind::Text(t) => t.to_ascii_lowercase().contains(&q),
                    ClipKind::Image { mime, .. } => {
                        "image".contains(&q) || mime.to_ascii_lowercase().contains(&q)
                    }
                }
            })
            .collect()
    }

    pub fn load_blob(&self, item: &ClipItem) -> Option<Vec<u8>> {
        let ClipKind::Image { blob_file, .. } = &item.kind else {
            return None;
        };
        let root = self.root.as_ref()?;
        if blob_file.contains('/') || blob_file.contains("..") {
            return None;
        }
        let file = fs::File::open(root.join("blobs").join(blob_file)).ok()?;
        let meta = file.metadata().ok()?;
        if !meta.is_file() || meta.len() as usize > MAX_IMAGE_BLOB_BYTES {
            return None;
        }
        let mut buf = Vec::with_capacity(meta.len().min(MAX_IMAGE_BLOB_BYTES as u64) as usize);
        file.take(MAX_IMAGE_BLOB_BYTES as u64 + 1)
            .read_to_end(&mut buf)
            .ok()?;
        (buf.len() <= MAX_IMAGE_BLOB_BYTES).then_some(buf)
    }

    fn sort_pinned_first(&mut self) {
        self.items.sort_by(|a, b| {
            b.pinned
                .cmp(&a.pinned)
                .then_with(|| b.copied_at.cmp(&a.copied_at))
                .then_with(|| b.id.cmp(&a.id))
        });
    }

    fn prune(&mut self, now_unix: i64) {
        let cutoff = if self.retention_days > 0 {
            Some(now_unix.saturating_sub(i64::from(self.retention_days) * 86_400))
        } else {
            None
        };
        let mut kept = Vec::with_capacity(self.items.len());
        let mut removed = Vec::new();
        let mut image_count = 0_usize;
        for item in self.items.drain(..) {
            let expired = !item.pinned && cutoff.is_some_and(|c| item.copied_at < c);
            let is_image = matches!(item.kind, ClipKind::Image { .. });
            let over_images = !item.pinned && is_image && image_count >= MAX_IMAGE_BLOBS;
            let over_total = !item.pinned && kept.len() >= self.max_items;
            if expired || over_images || over_total {
                removed.push(item);
            } else {
                if is_image {
                    image_count += 1;
                }
                kept.push(item);
            }
        }
        self.items = kept;
        for item in removed {
            self.remove_blob(&item);
        }
        self.prune_to_save_budget();
    }

    /// Evicts oldest unpinned entries first (and oldest pinned entries only if pins alone exceed
    /// `self.max_save_bytes`) so serialized `history.json` always stays below `MAX_HISTORY_FILE_BYTES`.
    fn prune_to_save_budget(&mut self) {
        let budget = self.max_save_bytes;
        let worst_case: usize = self
            .items
            .iter()
            .map(|it| match &it.kind {
                ClipKind::Text(t) => 256 + t.len().saturating_mul(6),
                ClipKind::Image { .. } => 384,
            })
            .sum::<usize>()
            .saturating_add(64);
        if worst_case <= budget {
            return;
        }
        while !self.items.is_empty() {
            let Ok(encoded) = serialize_history_items(&self.items) else {
                break;
            };
            if encoded.len() <= budget {
                break;
            }
            // Items are sorted pinned-first, newest-first; evict the oldest unpinned entry first,
            // falling back to the oldest pinned entry only if pinned entries alone exceed budget.
            let evict_idx = self
                .items
                .iter()
                .rposition(|it| !it.pinned)
                .unwrap_or(self.items.len() - 1);
            let removed = self.items.remove(evict_idx);
            self.remove_blob(&removed);
        }
    }

    fn remove_blob(&self, item: &ClipItem) {
        if let Some(root) = &self.root
            && let ClipKind::Image { blob_file, .. } = &item.kind
            && !blob_file.contains('/')
            && !blob_file.contains("..")
        {
            let _ = fs::remove_file(root.join("blobs").join(blob_file));
        }
    }

    fn load(&mut self) {
        let Some(history_path) = self.history_path() else {
            return;
        };
        let Ok(file) = fs::File::open(&history_path) else {
            return;
        };
        let Ok(meta) = file.metadata() else {
            return;
        };
        if !meta.is_file() || meta.len() > MAX_HISTORY_FILE_BYTES {
            return;
        }
        let mut bytes = Vec::with_capacity(meta.len().min(MAX_HISTORY_FILE_BYTES) as usize);
        if file
            .take(MAX_HISTORY_FILE_BYTES + 1)
            .read_to_end(&mut bytes)
            .is_err()
            || bytes.len() as u64 > MAX_HISTORY_FILE_BYTES
        {
            return;
        }
        let Ok(text) = String::from_utf8(bytes) else {
            return;
        };
        let Ok(value) = serde_json::from_str::<Value>(&text) else {
            return;
        };
        let Some(arr) = value.get("items").and_then(Value::as_array) else {
            return;
        };
        let mut max_id = 0_u64;
        for entry in arr {
            let Some(obj) = entry.as_object() else {
                continue;
            };
            let Some(id) = obj.get("id").and_then(Value::as_u64) else {
                continue;
            };
            let copied_at = obj.get("copied_at").and_then(Value::as_i64).unwrap_or(0);
            let pinned = obj.get("pinned").and_then(Value::as_bool).unwrap_or(false);
            let fp = obj
                .get("fingerprint")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned();
            let kind = match obj.get("kind").and_then(Value::as_str) {
                Some("text") => {
                    let Some(t) = obj.get("text").and_then(Value::as_str) else {
                        continue;
                    };
                    if t.trim().is_empty() || t.chars().count() > MAX_TEXT_LENGTH {
                        continue;
                    }
                    ClipKind::Text(t.to_owned())
                }
                Some("image") => {
                    let Some(mime) = obj.get("mime").and_then(Value::as_str) else {
                        continue;
                    };
                    let Some(blob_file) = obj.get("blob_file").and_then(Value::as_str) else {
                        continue;
                    };
                    let size_bytes =
                        obj.get("size_bytes").and_then(Value::as_u64).unwrap_or(0) as usize;
                    if blob_file.contains('/') || blob_file.contains("..") {
                        continue;
                    }
                    if !self.blobs_dir().join(blob_file).is_file() {
                        continue;
                    }
                    ClipKind::Image {
                        mime: mime.to_owned(),
                        blob_file: blob_file.to_owned(),
                        size_bytes,
                    }
                }
                _ => continue,
            };
            max_id = max_id.max(id);
            self.items.push(ClipItem {
                id,
                kind,
                fingerprint: fp,
                copied_at,
                pinned,
            });
        }
        self.next_id = max_id.saturating_add(1);
        self.sort_pinned_first();
    }

    pub fn save(&self) -> io::Result<()> {
        let Some(history_path) = self.history_path() else {
            return Ok(());
        };
        let body = serialize_history_items(&self.items)?;
        atomic_write_private(&history_path, &body)
    }
}

fn serialize_history_items(items: &[ClipItem]) -> io::Result<Vec<u8>> {
    let encoded: Vec<Value> = items
        .iter()
        .map(|item| match &item.kind {
            ClipKind::Text(text) => json!({
                "id": item.id,
                "kind": "text",
                "text": text,
                "fingerprint": item.fingerprint,
                "copied_at": item.copied_at,
                "pinned": item.pinned,
            }),
            ClipKind::Image {
                mime,
                blob_file,
                size_bytes,
            } => json!({
                "id": item.id,
                "kind": "image",
                "mime": mime,
                "blob_file": blob_file,
                "size_bytes": size_bytes,
                "fingerprint": item.fingerprint,
                "copied_at": item.copied_at,
                "pinned": item.pinned,
            }),
        })
        .collect();
    serde_json::to_vec_pretty(&json!({ "version": 1, "items": encoded }))
        .map_err(|err| io::Error::other(err.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clipboard_store_persists_dedupes_pins_filters_and_prunes_blobs() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = ClipboardStore::open_at(dir.path().to_path_buf(), 50, 30, 500);

        assert!(store.push_clip(Clip::Text("first item".into()), 100));
        assert!(store.push_clip(Clip::Text("https://example.com".into()), 200));
        assert!(store.push_clip(
            Clip::Image {
                mime: "image/png".into(),
                bytes: vec![0x89, b'P', b'N', b'G', 1, 2, 3],
            },
            300
        ));
        // Duplicate text promotes to top without creating a 4th item.
        assert!(store.push_clip(Clip::Text("first item".into()), 400));
        assert_eq!(store.items().len(), 3);
        assert_eq!(store.items()[0].excerpt(&store.blobs_dir()), "first item");

        // Pin the second item (index 1, the image) and verify pin ordering + mutation on item #2.
        let img_id = store.items()[1].id;
        assert!(store.toggle_pin(img_id));
        assert_eq!(store.items()[0].id, img_id);
        assert!(store.items()[0].pinned);

        // Filter 3 ways: all, mix, none.
        assert_eq!(store.filter("", TypeFilter::All).len(), 3);
        assert_eq!(store.filter("example", TypeFilter::Link).len(), 1);
        assert_eq!(store.filter("no-such-match", TypeFilter::All).len(), 0);

        // Reload from disk in fresh instance.
        let reloaded = ClipboardStore::open_at(dir.path().to_path_buf(), 50, 30, 500);
        assert_eq!(reloaded.items().len(), 3);
        assert_eq!(reloaded.items()[0].id, img_id);
        assert_eq!(
            reloaded.load_blob(&reloaded.items()[0]).unwrap(),
            vec![0x89, b'P', b'N', b'G', 1, 2, 3]
        );

        // Delete unpinned and clear unpinned keeps pinned image.
        let mut store = reloaded;
        store.clear_unpinned();
        assert_eq!(store.items().len(), 1);
        assert!(store.items()[0].pinned);

        // Delete pinned image removes its blob file too.
        let blob_path = match &store.items()[0].kind {
            ClipKind::Image { blob_file, .. } => store.blobs_dir().join(blob_file),
            _ => unreachable!(),
        };
        assert!(blob_path.exists());
        assert!(store.delete(img_id));
        assert!(!blob_path.exists());
    }

    #[test]
    fn clipboard_store_enforces_max_text_length_and_saturates_timestamps() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = ClipboardStore::open(dir.path().to_path_buf(), 20, 7);
        let huge = "a".repeat(islandcast_core::clipboard::MAX_TEXT_LENGTH + 1);
        assert!(
            !store.push_clip(Clip::Text(huge), 1_000),
            "text longer than MAX_TEXT_LENGTH must be rejected"
        );
        assert!(store.push_clip(Clip::Text("ok".into()), i64::MAX));
        // Must not overflow when converting copied_at to ms inside core_entry.
        let _ = store.items()[0].core_entry(&store.blobs_dir());
    }

    #[test]
    fn clipboard_store_prunes_expired_and_enforces_max_items_on_open() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = ClipboardStore::open_at(dir.path().to_path_buf(), 50, 30, 1_000_000);
        assert!(store.push_clip(Clip::Text("old unpinned".into()), 100));
        assert!(store.push_clip(Clip::Text("old pinned".into()), 100));
        let pinned_id = store.items()[0].id;
        assert!(store.toggle_pin(pinned_id));
        assert!(store.push_clip(Clip::Text("fresh".into()), 1_000_000));

        // Reopen with 7-day retention at t = 1_000_000: old unpinned is pruned, pinned & fresh survive.
        let reloaded = ClipboardStore::open_at(dir.path().to_path_buf(), 50, 7, 1_000_000);
        assert_eq!(reloaded.items().len(), 2);
        assert!(reloaded.items().iter().any(|i| i.pinned));
        assert!(reloaded.items().iter().any(|i| i.copied_at == 1_000_000));
    }

    #[test]
    fn clipboard_store_save_budget_prevents_oversized_history_wipe_and_preserves_pins() {
        const { assert!(MAX_HISTORY_SAVE_BYTES < MAX_HISTORY_FILE_BYTES as usize) };
        let dir = tempfile::tempdir().unwrap();
        let mut store = ClipboardStore::open_at(dir.path().to_path_buf(), 500, 30, 10_000);
        store.set_save_budget_for_test(32 * 1024);

        assert!(store.push_clip(Clip::Text("keep-me-pinned".into()), 1_000));
        let pin_id = store.items()[0].id;
        assert!(store.toggle_pin(pin_id));

        // Add an older unpinned image blob so we also verify evicted blobs are cleaned from disk.
        assert!(store.push_clip(
            Clip::Image {
                mime: "image/png".into(),
                bytes: vec![0x89, b'P', b'N', b'G', 9, 9, 9],
            },
            1_500
        ));
        let evicted_blob = match &store.items()[1].kind {
            ClipKind::Image { blob_file, .. } => store.blobs_dir().join(blob_file),
            _ => unreachable!(),
        };
        assert!(evicted_blob.exists());

        // Push 10 unique ~8 KiB text items (~80 KiB > 32 KiB budget).
        let pad = "x".repeat(8_000);
        for idx in 0..10_u32 {
            let payload = format!("{idx:04}-{pad}");
            assert!(store.push_clip(Clip::Text(payload), 2_000 + i64::from(idx)));
        }

        let file_len = fs::metadata(dir.path().join("history.json")).unwrap().len();
        assert!(
            file_len <= 32 * 1024,
            "history.json ({file_len} B) must stay within configured save budget"
        );
        assert!(
            !evicted_blob.exists(),
            "evicted image blob must be removed from disk"
        );

        let reloaded = ClipboardStore::open_at(dir.path().to_path_buf(), 500, 30, 10_000);
        assert!(
            !reloaded.items().is_empty(),
            "reopening history.json must not wipe clipboard history"
        );
        assert!(
            reloaded.items().iter().any(|i| i.pinned),
            "pinned item must survive save-budget pruning"
        );
    }
}
