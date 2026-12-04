use std::io::{self, Write};
use std::path::{Path, PathBuf};

use tempfile::{NamedTempFile, TempPath};

use super::editor::Editor;
use super::{
    Cancellation, Color, Command, Destination, Error, Feature, Frozen, Image, Observation,
    Preferences, Selection, Store, System, WindowSharing, order_text,
};

/// A job token. A result with an old token cannot publish after a switch is turned off.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Job(u64);

/// Successful feedback the island can present.
#[derive(Clone, Debug, PartialEq)]
pub enum Notice {
    /// Replace the OCR progress notice with the first line.
    Text(String),
    /// Show the copied text alongside its swatch.
    Color {
        /// Text using the currently selected format.
        text: String,
        /// sRGB swatch.
        color: Color,
    },
    /// The edited PNG was copied.
    Copied,
    /// The edited PNG was saved in this directory.
    Saved(PathBuf),
}

/// The next step after starting a command.
#[derive(Debug)]
pub enum Start {
    /// A conflicting job or editor is already active.
    Busy,
    /// Capture one display on a worker and feed it to `finish_screen`.
    Screen(Job, WindowSharing, Cancellation),
    /// Freeze displays on a worker and feed them to `accept_frozen`.
    Freeze(Job, WindowSharing, Cancellation),
    /// Open the editor, keeping its token for export and dismissal.
    Edit(Job, Box<Editor>),
    /// Run the asynchronous system sampler and feed its result to `finish_color`.
    Sample(Job),
}

/// The result of completing or cancelling a capture step.
#[derive(Debug)]
pub enum Output {
    /// Encode the selected still on a worker and feed it to `finish_still`.
    Encode(Job, Image),
    /// Open the editor for a new still before any output.
    Edit(Job, Box<Editor>),
    /// The operation completed without a notice.
    Silent,
    /// Show this notice in the island.
    Notice(Notice),
    /// Show “Recognizing text…” and run Vision on the supplied image.
    Recognize(Job, Image, Cancellation),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Stage {
    Screen,
    Freezing(Command),
    Selecting(Command),
    Recognizing,
    Encoding,
    Editing,
}

/// Runtime state for one running app, with independent screenshot and eyedropper jobs.
#[derive(Debug)]
pub struct Capture {
    store: Store,
    preferences: Preferences,
    serial: u64,
    still: Option<(Job, Stage)>,
    worker: Option<Cancellation>,
    sampler: Option<Job>,
    /// The last screenshot, kept on disk rather than in memory, and its scale.
    original: Option<(TempPath, f64)>,
}

impl Capture {
    /// Load persistent settings into a new session with no original or pending jobs.
    ///
    /// # Errors
    /// Returns an error if preferences cannot be read.
    pub fn new(store: Store) -> Result<Self, Error> {
        let preferences = store.preferences()?;
        Ok(Self {
            store,
            preferences,
            serial: 0,
            still: None,
            worker: None,
            sampler: None,
            original: None,
        })
    }

    /// Access command settings, launcher matches and recent colors.
    pub fn store(&self) -> &Store {
        &self.store
    }

    /// The private file holding the last screenshot for Edit Last Screenshot.
    pub fn last_screenshot(&self) -> Option<&Path> {
        self.original.as_ref().map(|(path, _)| path.as_ref())
    }

    /// Access the running preferences.
    pub fn preferences(&self) -> &Preferences {
        &self.preferences
    }

    /// Save settings and invalidate work for features that were switched off.
    ///
    /// # Errors
    /// Returns an error if preferences cannot be written.
    pub fn update_preferences(&mut self, preferences: Preferences) -> Result<(), Error> {
        self.store.save_preferences(&preferences)?;
        if !preferences.screenshots {
            self.clear_still();
            self.original = None;
        }
        if !preferences.color_picker {
            self.sampler = None;
        }
        self.preferences = preferences;
        Ok(())
    }

    fn next_job(&mut self) -> Job {
        self.serial = self.serial.wrapping_add(1);
        Job(self.serial)
    }

    /// Start a command from a shortcut or launcher and return the next operation.
    ///
    /// # Errors
    /// Returns an error if the switch is off, capture is denied or no original can be edited.
    pub fn run(&mut self, command: Command, system: &impl System) -> Result<Start, Error> {
        if !self.preferences.enabled(command.feature()) {
            return Err(Error::Off(command));
        }
        if command.feature() == Feature::ColorPicker {
            if self.sampler.is_some() {
                return Ok(Start::Busy);
            }
            let job = self.next_job();
            self.sampler = Some(job);
            return Ok(Start::Sample(job));
        }
        if self.still.is_some() {
            return Ok(Start::Busy);
        }
        if matches!(command, Command::Area | Command::Screen | Command::Text)
            && !system.request_screen_access()
        {
            if command == Command::Text {
                system.open_screen_privacy();
            }
            return Err(Error::Permission);
        }

        let job = self.next_job();
        let sharing = WindowSharing::from(&self.preferences);
        let cancellation = Cancellation::default();
        let (stage, start) = match command {
            Command::Area | Command::Text => (
                Stage::Freezing(command),
                Start::Freeze(job, sharing, cancellation.clone()),
            ),
            Command::Screen => (
                Stage::Screen,
                Start::Screen(job, sharing, cancellation.clone()),
            ),
            Command::Edit => {
                let (path, scale) = self.original.as_ref().ok_or(Error::NoOriginal)?;
                let png = std::fs::read(path).map_err(|_| Error::NoOriginal)?;
                let mut editor = Editor::new(Image::from_original(&png, *scale)?);
                editor.set_blur_seed(system.editor_seed()?);
                (Stage::Editing, Start::Edit(job, Box::new(editor)))
            }
            Command::PickColor
            | Command::RecordArea
            | Command::RecordWindow
            | Command::RecordScreen => return Err(Error::Inactive),
        };
        self.still = Some((job, stage));
        self.worker = Some(cancellation);
        Ok(start)
    }

    /// Whether a screenshot job or editor is still live.
    pub fn is_active(&self, job: Job) -> bool {
        self.still.is_some_and(|(active, _)| active == job) || self.sampler == Some(job)
    }

    /// Dismiss a live selector or editor without writing output.
    pub fn cancel(&mut self, job: Job) {
        if self.still.is_some_and(|(active, _)| active == job) {
            self.clear_still();
        }
    }

    /// Accept frozen pixels and advance to the selector.
    ///
    /// # Errors
    /// Returns the capture failure or rejects a stale result.
    pub fn accept_frozen(
        &mut self,
        job: Job,
        result: Result<Frozen, Error>,
        system: &impl System,
    ) -> Result<Frozen, Error> {
        let Some((active, Stage::Freezing(command))) = self.still else {
            return Err(Error::Inactive);
        };
        if active != job {
            return Err(Error::Inactive);
        }
        match result {
            Ok(frozen) => {
                self.still = Some((job, Stage::Selecting(command)));
                Ok(frozen)
            }
            Err(error) => {
                self.clear_still();
                if command == Command::Text && matches!(error, Error::Permission) {
                    system.open_screen_privacy();
                }
                Err(error)
            }
        }
    }

    /// Resolve a selector input and publish the still or request an OCR job.
    ///
    /// # Errors
    /// Returns an error for stale work or an unavailable target.
    pub fn select(
        &mut self,
        job: Job,
        frozen: &Frozen,
        selection: Selection,
    ) -> Result<Output, Error> {
        let Some((active, Stage::Selecting(command))) = self.still else {
            return Err(Error::Inactive);
        };
        if active != job {
            return Err(Error::Inactive);
        }
        let selected = frozen.select(selection);
        if matches!(selected, Err(Error::WindowUnavailable)) {
            return Err(Error::WindowUnavailable);
        }
        if command == Command::Text
            && let Ok(Some(image)) = selected
        {
            let cancellation = self.worker.clone().ok_or(Error::Inactive)?;
            self.still = Some((job, Stage::Recognizing));
            return Ok(Output::Recognize(job, image, cancellation));
        }
        match selected {
            Ok(Some(image)) => Ok(self.encode_still(job, image)),
            other => {
                self.clear_still();
                other.map(|_| Output::Silent)
            }
        }
    }

    /// Hand the directly captured still to the PNG encoder.
    ///
    /// # Errors
    /// Returns the capture failure or rejects a stale result.
    pub fn finish_screen(
        &mut self,
        job: Job,
        result: Result<Image, Error>,
    ) -> Result<Output, Error> {
        self.check(job, Stage::Screen)?;
        match result {
            Ok(image) => Ok(self.encode_still(job, image)),
            Err(error) => {
                self.clear_still();
                Err(error)
            }
        }
    }

    fn encode_still(&mut self, job: Job, image: Image) -> Output {
        self.still = Some((job, Stage::Encoding));
        Output::Encode(job, image)
    }

    /// Publish the encoded PNG and retain it as the last screenshot.
    ///
    /// # Errors
    /// Returns an encoding or output failure, or rejects a stale result.
    pub fn finish_still(
        &mut self,
        job: Job,
        result: Result<(Image, Vec<u8>), Error>,
        system: &impl System,
    ) -> Result<Output, Error> {
        self.end(job, Stage::Encoding)?;
        let (image, png) = result?;
        self.publish(job, image, png, system)
    }

    /// Publish locally recognized text and return its first line for the progress notice.
    ///
    /// # Errors
    /// Returns an error for stale work, failed or empty OCR, or a clipboard failure.
    pub fn finish_text(
        &mut self,
        job: Job,
        result: Result<Vec<Observation>, Error>,
        system: &impl System,
    ) -> Result<Output, Error> {
        self.end(job, Stage::Recognizing)?;
        let text = order_text(result?);
        let first = text.lines().next().ok_or(Error::NoText)?;
        system.copy_text(&text)?;
        Ok(Output::Notice(Notice::Text(first.to_string())))
    }

    /// Publish a sampled color, or end a cancelled sample without changing history.
    ///
    /// # Errors
    /// Returns an error for stale work, sampler failure, clipboard failure or a history write error.
    pub fn finish_color(
        &mut self,
        job: Job,
        result: Result<Option<Color>, Error>,
        system: &impl System,
    ) -> Result<Output, Error> {
        if self.sampler != Some(job) {
            return Err(Error::Inactive);
        }
        self.sampler = None;
        let Some(color) = result? else {
            return Ok(Output::Silent);
        };
        let notice = self.copy_color(color, system)?;
        self.store.record_color(color)?;
        Ok(Output::Notice(notice))
    }

    /// Copy a recent sRGB color in the current format without modifying recency.
    ///
    /// # Errors
    /// Returns an error if the picker is disabled or the clipboard write fails.
    pub fn copy_recent(&self, color: Color, system: &impl System) -> Result<Notice, Error> {
        if !self.preferences.color_picker {
            return Err(Error::Off(Command::PickColor));
        }
        self.copy_color(color, system)
    }

    fn copy_color(&self, color: Color, system: &impl System) -> Result<Notice, Error> {
        let text = color.format(self.preferences.color_format);
        system.copy_text(&text)?;
        Ok(Notice::Color { text, color })
    }

    /// Copy an edited image and close the editor after the write succeeds.
    ///
    /// # Errors
    /// Returns an error if the editor is stale, encoding fails or the clipboard refuses the PNG.
    pub fn copy_edit(
        &mut self,
        job: Job,
        image: &Image,
        system: &impl System,
    ) -> Result<Notice, Error> {
        self.check(job, Stage::Editing)?;
        system.copy_png(&image.png()?)?;
        self.clear_still();
        Ok(Notice::Copied)
    }

    /// Save an edited image to the screenshot folder or an explicit Save As path.
    ///
    /// # Errors
    /// Returns an error if the editor is stale, encoding fails or the file cannot be saved.
    pub fn save_edit(
        &mut self,
        job: Job,
        image: &Image,
        save_as: Option<&Path>,
        system: &impl System,
    ) -> Result<Notice, Error> {
        self.check(job, Stage::Editing)?;
        let png = image.png()?;
        let path = match save_as {
            Some(path) => {
                let file = write_temporary(path.parent().unwrap_or_else(|| Path::new(".")), &png)?;
                file.persist(path)
                    .map_err(|error| Error::Save(error.error))?;
                path.to_owned()
            }
            None => self.save(&png, system)?,
        };
        self.clear_still();
        Ok(Notice::Saved(
            path.parent().unwrap_or_else(|| Path::new(".")).to_owned(),
        ))
    }

    fn clear_still(&mut self) {
        if let Some(worker) = self.worker.take() {
            worker.cancel();
        }
        self.still = None;
    }

    fn check(&self, job: Job, stage: Stage) -> Result<(), Error> {
        if self.still == Some((job, stage)) {
            Ok(())
        } else {
            Err(Error::Inactive)
        }
    }

    fn end(&mut self, job: Job, stage: Stage) -> Result<(), Error> {
        self.check(job, stage)?;
        self.clear_still();
        Ok(())
    }

    fn publish(
        &mut self,
        job: Job,
        image: Image,
        png: Vec<u8>,
        system: &impl System,
    ) -> Result<Output, Error> {
        if self.preferences.edit_after_capture {
            self.original = keep_original(&png, image.scale());
            let mut editor = Editor::new(image);
            editor.set_blur_seed(system.editor_seed()?);
            self.still = Some((job, Stage::Editing));
            return Ok(Output::Edit(job, Box::new(editor)));
        }
        let result = match self.preferences.destination {
            Destination::Clipboard => system.copy_png(&png),
            Destination::File => self.save(&png, system).map(|_| ()),
            Destination::Both => self.save(&png, system).map(|_| {
                let _ = system.copy_png(&png);
            }),
        };
        self.original = keep_original(&png, image.scale());
        result.map(|()| Output::Silent)
    }

    fn save(&self, png: &[u8], system: &impl System) -> Result<PathBuf, Error> {
        let folder = self
            .preferences
            .screenshot_folder
            .clone()
            .or_else(|| system.downloads())
            .ok_or_else(|| Error::Save(io::Error::from(io::ErrorKind::NotFound)))?;
        write_unique(&folder, &system.screenshot_stem(), png)
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        self.clear_still();
    }
}

/// Writes the last screenshot to a private temporary file, deleted when the session lets go.
/// Without one, Edit Last Screenshot has nothing to open, as before any capture.
fn keep_original(png: &[u8], scale: f64) -> Option<(TempPath, f64)> {
    let mut file = NamedTempFile::new().ok()?;
    file.write_all(png).ok()?;
    Some((file.into_temp_path(), scale))
}

pub(super) fn write_unique(folder: &Path, stem: &str, png: &[u8]) -> Result<PathBuf, Error> {
    if stem.is_empty() || stem.contains(['/', '\0']) {
        return Err(Error::Save(io::Error::from(io::ErrorKind::InvalidInput)));
    }
    let mut temporary = write_temporary(folder, png)?;
    for index in 0.. {
        let name = if index == 0 {
            format!("{stem}.png")
        } else {
            format!("{stem} ({index}).png")
        };
        let path = folder.join(name);
        match temporary.persist_noclobber(&path) {
            Ok(_) => return Ok(path),
            Err(error) if error.error.kind() == io::ErrorKind::AlreadyExists => {
                temporary = error.file
            }
            Err(error) => return Err(Error::Save(error.error)),
        }
    }
    Err(Error::Save(io::Error::from(io::ErrorKind::AlreadyExists)))
}

fn write_temporary(folder: &Path, png: &[u8]) -> Result<NamedTempFile, Error> {
    let mut temporary = NamedTempFile::new_in(folder).map_err(Error::Save)?;
    temporary.write_all(png).map_err(Error::Save)?;
    Ok(temporary)
}
