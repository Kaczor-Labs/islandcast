pub(super) mod alarm;
pub(super) mod commands;
pub(super) mod day;
pub(super) mod monitor;
pub(super) mod music;
pub(super) mod notice;
pub(super) mod timer;
pub(super) mod usage;

fn save(path: &std::path::Path, text: &str) -> std::io::Result<()> {
    use std::io::Write;
    let parent = path.parent().ok_or(std::io::ErrorKind::InvalidInput)?;
    std::fs::create_dir_all(parent)?;
    let mut temporary = tempfile::NamedTempFile::new_in(parent)?;
    temporary.write_all(text.as_bytes())?;
    temporary.persist(path)?;
    Ok(())
}
