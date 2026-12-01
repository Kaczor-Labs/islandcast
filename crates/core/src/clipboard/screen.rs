// Ported from Tinycast ea30b309809b1337a7716c4239a28a119d831fc5 (AGPL-3.0-or-later).
// Tinycast/Features/Clipboard/UI/{ClipboardScreen,ClipboardView,ClipboardCoordinator}.swift,
// Tinycast/Features/Clipboard/Model/{ClipboardFilter,ClipboardFileKind,ClipboardStore}.swift,
// Tinycast/Palette/{PaletteShortcut,PaletteEscapeAction,PaletteFilterAction}.swift and
// Tinycast/Features/Launcher/Model/CommandID.swift.
// Command and switch texts from Vorssaint Utils 89d2626 (GPL-3.0-or-later).

//! The History screen's rules: its texts, its rows, its menus and what each key does.

use unicode_segmentation::UnicodeSegmentation;

use crate::launcher::menu::SearchQuery;

use super::{
    Calendar, Command, Content, Entry, EntryId, FileKind, Group, OcrSource, PasteAction, Retention,
    ReturnKey, Switch, TypeFilter,
};

impl EntryId {
    /// The store's row number: a stable key for the element a view draws the entry as.
    pub fn number(self) -> i64 {
        self.0
    }

    /// An identity outside any store, for a view shown without one.
    pub fn detached(number: i64) -> Self {
        Self(number)
    }
}

/// The search field's placeholder while the History screen is shown.
pub const PLACEHOLDER: &str = "Type to filter entries…";
/// The filter button's tooltip.
pub const FILTER_HELP: &str = "Filter by type  ⌘P";
/// The list column's width in points.
pub const LIST_WIDTH: f64 = 290.0;
/// The filter menu's width in points.
pub const FILTER_MENU_WIDTH: f64 = 200.0;
/// The longest edge of a preview thumbnail in pixels.
pub const PREVIEW_PIXELS: u32 = 900;
/// The longest edge of a row thumbnail in pixels.
pub const ROW_PIXELS: u32 = 64;
/// A colour preview's fixed swatch, so it never reads as a background.
pub const SWATCH: (f64, f64) = (220.0, 130.0);

impl TypeFilter {
    pub const ALL: [Self; 7] = [
        Self::All,
        Self::Text,
        Self::Image,
        Self::File,
        Self::Color,
        Self::Link,
        Self::Email,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Self::All => "All Types",
            Self::Text => "Text Only",
            Self::Image => "Images Only",
            Self::File => "Files Only",
            Self::Color => "Colors Only",
            Self::Link => "Links Only",
            Self::Email => "Emails Only",
        }
    }

    /// Also the header button's glyph, so it states the active filter without opening the menu.
    pub fn symbol(self) -> &'static str {
        match self {
            Self::All => "list.bullet",
            Self::Text => "textformat",
            Self::Image => "photo",
            Self::File => "doc",
            Self::Color => "eyedropper",
            Self::Link => "link",
            Self::Email => "at",
        }
    }

    /// What an empty list says, so a filter hiding every entry explains itself.
    pub fn empty_message(self) -> &'static str {
        match self {
            Self::All => "Clipboard history is empty",
            Self::Text => "No text in clipboard history",
            Self::Image => "No images in clipboard history",
            Self::File => "No files in clipboard history",
            Self::Color => "No colors in clipboard history",
            Self::Link => "No links in clipboard history",
            Self::Email => "No email addresses in clipboard history",
        }
    }
}

impl Group {
    pub fn title(self) -> &'static str {
        match self {
            Self::Pinned => "Pinned",
            Self::Today => "Today",
            Self::Yesterday => "Yesterday",
            Self::ThisWeek => "This Week",
            Self::ThisMonth => "This Month",
            Self::Earlier => "Earlier",
        }
    }
}

impl Retention {
    pub const ALL: [Self; 7] = [
        Self::Day,
        Self::Week,
        Self::Month,
        Self::ThreeMonths,
        Self::SixMonths,
        Self::Year,
        Self::Forever,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Self::Day => "1 Day",
            Self::Week => "1 Week",
            Self::Month => "1 Month",
            Self::ThreeMonths => "3 Months",
            Self::SixMonths => "6 Months",
            Self::Year => "1 Year",
            Self::Forever => "Forever",
        }
    }
}

impl PasteAction {
    pub const ALL: [Self; 3] = [Self::Paste, Self::Copy, Self::PlainText];

    pub fn title(self) -> &'static str {
        match self {
            Self::Paste => "Paste",
            Self::Copy => "Copy to Clipboard",
            Self::PlainText => "Paste as Plain Text",
        }
    }

    /// The title naming the application a paste lands in, when one is known.
    pub fn title_into(self, target: Option<&str>) -> String {
        match (self, target) {
            (Self::Paste, Some(target)) => format!("Paste to {target}"),
            (Self::PlainText, Some(target)) => format!("Paste as Plain Text to {target}"),
            _ => self.title().to_owned(),
        }
    }

    fn symbol(self) -> &'static str {
        match self {
            Self::Paste => "doc.on.clipboard",
            Self::Copy => "doc.on.doc",
            Self::PlainText => "doc.plaintext",
        }
    }
}

impl ReturnKey {
    /// Chord order puts the default first, beside the ↵ it answers.
    pub const ALL: [Self; 3] = [Self::Default, Self::Command, Self::ControlCommand];

    pub fn label(self) -> &'static str {
        match self {
            Self::Default => "↵",
            Self::Command => "⌘↵",
            Self::ControlCommand => "⌃⌘↵",
        }
    }
}

impl FileKind {
    pub fn title(self) -> &'static str {
        match self {
            Self::Image => "Image",
            Self::Movie => "Movie",
            Self::Audio => "Audio",
            Self::Pdf => "PDF",
            Self::Folder => "Folder",
            Self::Other => "File",
        }
    }

    /// The glyph on the tile a thumbnail has not filled yet.
    pub fn symbol(self) -> &'static str {
        match self {
            Self::Image => "photo",
            Self::Movie => "film",
            Self::Audio => "waveform",
            Self::Pdf => "doc.richtext",
            Self::Folder => "folder",
            Self::Other => "doc",
        }
    }
}

impl Command {
    pub const ALL: [Self; 5] = [
        Self::History,
        Self::PasteSequentially,
        Self::PastePlainText,
        Self::CopyPath,
        Self::RenameInFinder,
    ];

    /// The launcher entry's id.
    pub fn id(self) -> &'static str {
        match self {
            Self::History => "command:clipboard-history",
            Self::PasteSequentially => "command:paste-sequentially",
            Self::PastePlainText => "command:paste-plain-text",
            Self::CopyPath => "command:copy-path",
            Self::RenameInFinder => "command:finder-rename",
        }
    }

    pub fn for_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|command| command.id() == id)
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::History => "Clipboard History",
            Self::PasteSequentially => "Paste Sequentially",
            Self::PastePlainText => "Paste Plain Text",
            Self::CopyPath => "Copy Path",
            Self::RenameInFinder => "Rename in Finder",
        }
    }

    pub fn symbol(self) -> &'static str {
        match self {
            Self::History => "list.clipboard.fill",
            Self::PasteSequentially => "arrow.right.doc.on.clipboard",
            Self::PastePlainText => "doc.plaintext",
            Self::CopyPath => "doc.on.clipboard",
            Self::RenameInFinder => "pencil",
        }
    }

    /// Found by, never ranked by.
    pub fn keywords(self) -> &'static [&'static str] {
        match self {
            Self::History => &[],
            Self::PasteSequentially => &["clipboard", "paste next", "history"],
            Self::PastePlainText => &["unformatted", "clipboard", "rich text"],
            Self::CopyPath => &["finder", "file", "folder", "url", "link", "document"],
            Self::RenameInFinder => &["rename", "file"],
        }
    }
}

impl Switch {
    /// The switches of the Clipboard section, then those of the Finder section.
    pub const CLIPBOARD: [Self; 3] = [Self::PastePlainText, Self::CopyPath, Self::CleanCopiedLinks];
    pub const FINDER: [Self; 3] = [
        Self::FinderCutPaste,
        Self::FinderRename,
        Self::FinderPasteImage,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Self::PastePlainText => "Paste Plain Text",
            Self::CopyPath => "Copy Path",
            Self::CleanCopiedLinks => "Clean Copied Links",
            Self::FinderCutPaste => "Cut and paste in Finder",
            Self::FinderRename => "Quick rename in Finder",
            Self::FinderPasteImage => "Paste images as files in Finder",
        }
    }

    /// The title of the section that holds the switch's options and commands.
    pub fn settings_title(self) -> &'static str {
        match self {
            Self::FinderCutPaste => "Cut and paste",
            Self::FinderRename => "Quick rename",
            _ => self.title(),
        }
    }

    pub fn subtitle(self) -> &'static str {
        match self {
            Self::PastePlainText => {
                "Paste the clipboard's text without formatting; the clipboard stays as it was."
            }
            Self::CopyPath => {
                "Copy the Finder selection, the browser link or the front document's path."
            }
            Self::CleanCopiedLinks => {
                "Remove tracking parameters from links you copy while Clipboard History is on."
            }
            Self::FinderCutPaste => "⌘X then ⌘V moves files instead of copying them.",
            Self::FinderRename => {
                "Rename the selected file or folder from the launcher or with a shortcut you choose."
            }
            Self::FinderPasteImage => {
                "⌘V in a Finder window saves a copied image there as a PNG file."
            }
        }
    }

    /// The command the switch turns on, when it has one.
    pub fn command(self) -> Option<Command> {
        match self {
            Self::PastePlainText => Some(Command::PastePlainText),
            Self::CopyPath => Some(Command::CopyPath),
            Self::FinderRename => Some(Command::RenameInFinder),
            Self::CleanCopiedLinks | Self::FinderCutPaste | Self::FinderPasteImage => None,
        }
    }
}

/// One line of the list: a section's title or an entry, by its index in the results.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ListRow {
    Header(Group),
    Item {
        index: usize,
        /// This row's ⌘-digit, or `None` when it is not among the first ten visible pins.
        slot: Option<char>,
    },
}

/// Pins share one header; the rest are newest first, a header per date bucket.
pub fn list_rows(entries: &[Entry], calendar: Calendar) -> Vec<ListRow> {
    let mut rows = Vec::with_capacity(entries.len() + 6);
    let mut current = None;
    let mut pins = 0;
    for (index, entry) in entries.iter().enumerate() {
        let group = entry.group(calendar);
        if current != Some(group) {
            rows.push(ListRow::Header(group));
            current = Some(group);
        }
        let slot = if group == Group::Pinned {
            pins += 1;
            slot_digit(pins - 1)
        } else {
            None
        };
        rows.push(ListRow::Item { index, slot });
    }
    rows
}

/// ⌘1 through ⌘9, then ⌘0 for the tenth.
fn slot_digit(index: usize) -> Option<char> {
    match index {
        0..=8 => char::from_digit(index as u32 + 1, 10),
        9 => Some('0'),
        _ => None,
    }
}

/// The zero-based pin a ⌘-digit names.
fn slot_index(digit: char) -> Option<usize> {
    match digit {
        '1'..='9' => Some(digit as usize - '1' as usize),
        '0' => Some(9),
        _ => None,
    }
}

/// A row's one-line title.
pub fn row_title(entry: &Entry) -> String {
    entry.excerpt().trim().to_owned()
}

/// The Actions menu's header: whitespace collapsed, so a multi-line copy stays one clean line.
pub fn menu_header(entry: &Entry) -> String {
    match &entry.content {
        Content::Text(text) => {
            let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
            line.graphemes(true).take(40).collect()
        }
        Content::Image(_) | Content::File(_) => entry.excerpt(),
    }
}

/// Whether Copy Text is offered: an image, or a file that is one.
pub fn offers_copy_text(entry: &Entry, kind: impl FnOnce(&std::path::Path) -> FileKind) -> bool {
    matches!(
        OcrSource::from_entry(entry, kind),
        Some(OcrSource::Image(_))
    )
}

/// What the screen can do to the selected entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Reuse(PasteAction),
    PasteKeepingOpen,
    Edit,
    TogglePin,
    CopyText,
    Reveal,
    Open,
    CopyPath,
    Delete,
    DeleteAll,
}

/// One row of a menu the screen opens.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MenuRow<A> {
    pub title: String,
    pub symbol: &'static str,
    pub shortcut: Option<&'static str>,
    pub starts_section: bool,
    pub is_destructive: bool,
    pub action: A,
}

impl<A> MenuRow<A> {
    fn new(title: impl Into<String>, symbol: &'static str, action: A) -> Self {
        Self {
            title: title.into(),
            symbol,
            shortcut: None,
            starts_section: false,
            is_destructive: false,
            action,
        }
    }

    fn shortcut(mut self, shortcut: &'static str) -> Self {
        self.shortcut = Some(shortcut);
        self
    }

    fn section(mut self, starts: bool) -> Self {
        self.starts_section = starts;
        self
    }

    fn destructive(mut self) -> Self {
        self.is_destructive = true;
        self
    }
}

/// The Return chords the entry answers: an image has no text, so it has no third one.
fn return_keys(entry: &Entry) -> &'static [ReturnKey] {
    const KEYS: &[ReturnKey] = &ReturnKey::ALL;
    if matches!(entry.content, Content::Image(_)) {
        &KEYS[..2]
    } else {
        KEYS
    }
}

/// The ⌘K rows for an entry.
pub fn actions(
    entry: &Entry,
    default: PasteAction,
    target: Option<&str>,
    offers_text: bool,
) -> Vec<MenuRow<Action>> {
    let is_text = matches!(entry.content, Content::Text(_));
    let is_file = matches!(entry.content, Content::File(_));
    let mut rows: Vec<MenuRow<Action>> = return_keys(entry)
        .iter()
        .map(|key| {
            let action = default.resolve(*key, entry);
            MenuRow::new(
                action.title_into(target),
                action.symbol(),
                Action::Reuse(action),
            )
            .shortcut(key.label())
        })
        .collect();
    rows.push(
        MenuRow::new(
            "Paste and Keep Window Open",
            "macwindow",
            Action::PasteKeepingOpen,
        )
        .shortcut("⌥↵"),
    );
    if is_text {
        rows.push(
            MenuRow::new("Edit Entry", "pencil", Action::Edit)
                .section(true)
                .shortcut("⌘E"),
        );
    }
    let pin = if entry.pinned_at.is_some() {
        MenuRow::new("Unpin Entry", "pin.slash", Action::TogglePin)
    } else {
        MenuRow::new("Pin Entry", "pin", Action::TogglePin)
    };
    rows.push(pin.section(!is_text).shortcut("⌘."));
    if offers_text {
        rows.push(
            MenuRow::new("Copy Text", "doc.text.viewfinder", Action::CopyText).shortcut("⇧⌘T"),
        );
    }
    if !is_text {
        rows.push(MenuRow::new("Show in Finder", "folder", Action::Reveal).shortcut("⌘F"));
    }
    if is_file {
        rows.push(MenuRow::new("Open", "arrow.up.forward.app", Action::Open));
        rows.push(MenuRow::new(
            "Copy Path",
            "doc.on.clipboard",
            Action::CopyPath,
        ));
    }
    rows.push(
        MenuRow::new("Delete Entry", "trash", Action::Delete)
            .section(true)
            .shortcut("⌃X")
            .destructive(),
    );
    rows.push(
        MenuRow::new("Delete All Entries", "trash", Action::DeleteAll)
            .shortcut("⌃⇧X")
            .destructive(),
    );
    rows
}

/// The type filter's rows; activating one is the only way the filter changes.
pub fn filter_rows() -> Vec<MenuRow<TypeFilter>> {
    TypeFilter::ALL
        .into_iter()
        .enumerate()
        .map(|(index, filter)| {
            MenuRow::new(filter.title(), filter.symbol(), filter).section(index == 1)
        })
        .collect()
}

/// The rows a menu query keeps, by their index in `rows` and in menu order, scored the way the
/// launcher's menus are; with the place among them of the best match, where the highlight goes.
pub fn matching<A>(rows: &[MenuRow<A>], query: &str) -> (Vec<usize>, usize) {
    let query = SearchQuery::new(query);
    let mut kept = Vec::new();
    let mut best: Option<(usize, i64)> = None;
    for (index, row) in rows.iter().enumerate() {
        let Some(score) = query.score(&row.title) else {
            continue;
        };
        if score > best.map_or(i64::MIN, |(_, best)| best) {
            best = Some((kept.len(), score));
        }
        kept.push(index);
    }
    (kept, best.map_or(0, |(place, _)| place))
}

/// The modifier keys held with a key.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Modifiers {
    pub command: bool,
    pub shift: bool,
    pub option: bool,
    pub control: bool,
}

/// A key the screen answers, by what it is rather than where it sits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Down,
    Up,
    Return,
    Escape,
    /// ⌫ or ⌦.
    Delete,
    Character(char),
}

/// What a key asks of the screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Chord {
    Move(isize),
    Activate(ReturnKey),
    /// ⌥↵: the launcher stays up, so a run of entries goes over without summoning it again.
    PasteKeepingOpen,
    Escape,
    /// ⌘K.
    ToggleActions,
    /// ⌘P.
    ToggleFilter,
    Act(Action),
    /// ⌘1…⌘0: the visible pin with this zero-based place.
    Pinned(usize),
}

impl Chord {
    /// The chord a key press is, or `None` when the key stays with the search field.
    pub fn resolve(key: Key, modifiers: Modifiers) -> Option<Self> {
        let Modifiers {
            command,
            shift,
            option,
            control,
        } = modifiers;
        let bare = !command && !shift && !option && !control;
        match key {
            Key::Down => Some(Self::Move(1)),
            Key::Up => Some(Self::Move(-1)),
            Key::Escape => bare.then_some(Self::Escape),
            Key::Return if command && control => Some(Self::Activate(ReturnKey::ControlCommand)),
            Key::Return if command => Some(Self::Activate(ReturnKey::Command)),
            Key::Return if option => Some(Self::PasteKeepingOpen),
            Key::Return => Some(Self::Activate(ReturnKey::Default)),
            Key::Delete => command.then_some(Self::Act(Action::Delete)),
            Key::Character(character) => {
                let character = character.to_ascii_lowercase();
                match character {
                    'k' if command && !shift && !option && !control => Some(Self::ToggleActions),
                    'p' if command && !shift && !option && !control => Some(Self::ToggleFilter),
                    't' if command && shift => Some(Self::Act(Action::CopyText)),
                    'x' if control && shift => Some(Self::Act(Action::DeleteAll)),
                    'x' if control => Some(Self::Act(Action::Delete)),
                    'f' if command && !shift => Some(Self::Act(Action::Reveal)),
                    'e' if command && !shift && !option && !control => {
                        Some(Self::Act(Action::Edit))
                    }
                    '.' if command && !shift && !option && !control => {
                        Some(Self::Act(Action::TogglePin))
                    }
                    digit if command && !shift && !option && !control => {
                        slot_index(digit).map(Self::Pinned)
                    }
                    _ => None,
                }
            }
        }
    }

    /// Whether the chord puts an open menu away before it acts.
    pub fn closes_menu(self) -> bool {
        matches!(
            self,
            Self::Act(
                Action::Delete
                    | Action::DeleteAll
                    | Action::CopyText
                    | Action::Edit
                    | Action::Reveal
            )
        )
    }
}

/// Ordered like a bare backspace: the screen is only left once the search field is empty.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EscapeAction {
    ClearMenuQuery,
    CloseMenu,
    ClearQuery,
    /// Back to the launcher's own list, or away when the screen was summoned by its shortcut.
    Leave,
}

impl EscapeAction {
    /// `menu_query` is `None` while no menu is open.
    pub fn resolve(menu_query: Option<&str>, query: &str) -> Self {
        match menu_query {
            Some("") => Self::CloseMenu,
            Some(_) => Self::ClearMenuQuery,
            None if !query.is_empty() => Self::ClearQuery,
            None => Self::Leave,
        }
    }
}

/// What the preview's Information block needs that only the running system knows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Details {
    /// The application the entry was copied from.
    pub source: Option<String>,
    pub pixel_size: Option<(u32, u32)>,
    pub file_bytes: Option<u64>,
    /// The system's name for a file's type.
    pub type_name: Option<String>,
    pub file_kind: FileKind,
    /// The home folder, which the Path row folds into a tilde.
    pub home: String,
    /// When the entry was copied, as the system writes a date and a time.
    pub copied: String,
    /// The region's format for counts in the preview.
    pub numbers: crate::downloads_extras::inline::NumberFormat,
}

/// The Information block's rows, each a label and its value.
pub fn info_rows(entry: &Entry, details: &Details) -> Vec<(&'static str, String)> {
    let mut rows = Vec::new();
    if let Some(source) = &details.source {
        rows.push(("Source", source.clone()));
    }
    let size = details.file_bytes.map(|bytes| ("Size", file_size(bytes)));
    match &entry.content {
        Content::Text(_) => {
            let is_color = entry.color().is_some();
            rows.push(("Type", if is_color { "Color" } else { "Text" }.to_owned()));
            // A colour's length is not what you came for.
            if let Some((characters, words)) = entry.text_counts().filter(|_| !is_color) {
                rows.push((
                    "Characters",
                    details.numbers.localized(&grouped(characters as u64)),
                ));
                rows.push(("Words", details.numbers.localized(&grouped(words as u64))));
            }
        }
        Content::Image(_) => {
            rows.push(("Type", "Image".to_owned()));
            if let Some((width, height)) = details.pixel_size {
                rows.push(("Dimensions", format!("{width}×{height}")));
            }
            rows.extend(size);
        }
        Content::File(path) => {
            let kind = details
                .type_name
                .clone()
                .unwrap_or_else(|| details.file_kind.title().to_owned());
            rows.push(("Type", kind));
            rows.push(("Path", fold_home(&path.to_string_lossy(), &details.home)));
            rows.extend(size);
        }
    }
    rows.push(("Copied", details.copied.clone()));
    rows
}

fn fold_home(path: &str, home: &str) -> String {
    match path.strip_prefix(home) {
        Some(rest) if !home.is_empty() && (rest.is_empty() || rest.starts_with('/')) => {
            format!("~{rest}")
        }
        _ => path.to_owned(),
    }
}

/// A whole number with a comma between each three digits.
fn grouped(value: u64) -> String {
    let digits = value.to_string();
    let mut text = String::with_capacity(digits.len() + digits.len() / 3);
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            text.push(',');
        }
        text.push(digit);
    }
    text
}

/// A file's size the way Finder writes it: decimal units, more digits as the unit grows.
pub fn file_size(bytes: u64) -> String {
    const UNITS: [(&str, u64, usize); 4] = [
        ("TB", 1_000_000_000_000, 2),
        ("GB", 1_000_000_000, 2),
        ("MB", 1_000_000, 1),
        ("KB", 1_000, 0),
    ];
    match bytes {
        0 => "Zero KB".to_owned(),
        1 => "1 byte".to_owned(),
        2..=999 => format!("{bytes} bytes"),
        _ => {
            let (unit, scale, digits) = UNITS
                .into_iter()
                .find(|(_, scale, _)| bytes >= *scale)
                .unwrap_or(UNITS[3]);
            let value = bytes as f64 / scale as f64;
            let text = format!("{value:.digits$}");
            let text = if text.contains('.') {
                text.trim_end_matches('0').trim_end_matches('.')
            } else {
                &text
            };
            format!("{text} {unit}")
        }
    }
}

/// The question Delete All Entries asks before it runs.
pub const DELETE_ALL_TITLE: &str = "Delete All Entries";
pub const DELETE_ALL_MESSAGE: &str =
    "Are you sure you want to proceed with deleting all clipboard history entries?";
pub const DELETE_ALL_CONFIRM: &str = "Delete All";

/// What a finished action says in a notice.
pub mod notice {
    pub const MISSING_FILE: &str = "That file has moved or been deleted.";
    pub const MISSING_IMAGE: &str = "That image is no longer available.";
    pub const COPIED_PATH: &str = "Copied path";
    pub const READING_TEXT: &str = "Reading text…";
    pub const NO_TEXT: &str = "No text found";
    pub const CLIPBOARD_CHANGED: &str = "Clipboard changed, text not copied";
    pub const COPIED_TEXT: &str = "Copied text";
    pub const SECRET_KEPT: &str = "Couldn't remove it from History";
    pub const TEXT_FAILED: &str = "Couldn’t read the text";
    pub const SAVE_FAILED: &str = "Couldn’t save the clipboard entry";
    pub const UNAVAILABLE: &str = "Unavailable";
    pub const COPY_FAILED: &str = "Could not copy to clipboard.";
    pub const FINDER_AUTOMATION: &str = "Allow Automation access to Finder to copy its path.";
    pub const BROWSER_AUTOMATION: &str = "Allow Automation access to the browser to copy its link.";
    pub const DOCUMENT_ACCESSIBILITY: &str =
        "Allow Accessibility access to copy the document's path.";
    pub const PASTE_ACCESSIBILITY: &str = "Allow Accessibility access to paste.";
    pub const PASTE_UNREADABLE: &str = "Couldn't read the clipboard, so nothing was pasted.";

    /// What an edit past the limit says.
    pub fn too_long(limit: usize) -> String {
        format!(
            "Too long to save. Keep it under {} characters.",
            super::grouped(limit as u64)
        )
    }

    /// What Copy Path says after copying the links of a tab selection: one link is a path.
    pub fn copied_links(count: usize) -> String {
        if count > 1 {
            format!("Copied {count} links")
        } else {
            COPIED_PATH.to_owned()
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    const DAY: i64 = 86_400_000;
    const CALENDAR: Calendar = Calendar {
        today: 10 * DAY,
        yesterday: 9 * DAY,
        this_week: 7 * DAY,
        this_month: 3 * DAY,
    };

    #[test]
    fn one_copied_link_is_reported_as_a_path() {
        assert_eq!(notice::copied_links(1), "Copied path");
        assert_eq!(notice::copied_links(3), "Copied 3 links");
    }

    fn entry(id: i64, content: Content, copied_at: i64, pinned_at: Option<i64>) -> Entry {
        Entry {
            id: EntryId(id),
            content,
            copied_at,
            source: None,
            pinned_at,
        }
    }

    fn text(id: i64, value: &str) -> Entry {
        entry(id, Content::Text(value.to_owned()), 10 * DAY + 1, None)
    }

    fn titles(rows: &[MenuRow<Action>]) -> Vec<&str> {
        rows.iter().map(|row| row.title.as_str()).collect()
    }

    #[test]
    fn pins_share_one_header_and_the_rest_get_one_per_date_bucket() {
        let mut entries: Vec<Entry> = (0..11)
            .map(|pin| entry(pin, Content::Text("pin".into()), 0, Some(pin)))
            .collect();
        entries.push(text(20, "today"));
        entries.push(entry(21, Content::Text("y".into()), 9 * DAY, None));
        entries.push(entry(22, Content::Text("w".into()), 8 * DAY, None));
        entries.push(entry(23, Content::Text("m".into()), 4 * DAY, None));
        entries.push(entry(24, Content::Text("e".into()), DAY, None));
        let rows = list_rows(&entries, CALENDAR);
        let headers: Vec<&str> = rows
            .iter()
            .filter_map(|row| match row {
                ListRow::Header(group) => Some(group.title()),
                ListRow::Item { .. } => None,
            })
            .collect();
        assert_eq!(
            headers,
            [
                "Pinned",
                "Today",
                "Yesterday",
                "This Week",
                "This Month",
                "Earlier"
            ]
        );
        let slots: String = rows
            .iter()
            .filter_map(|row| match row {
                ListRow::Item { slot, .. } => *slot,
                ListRow::Header(_) => None,
            })
            .collect();
        assert_eq!(slots, "1234567890", "the eleventh pin has no digit");
    }

    #[test]
    fn the_actions_follow_the_default_and_the_kind_of_entry() {
        let note = text(1, "  first\n line  ");
        assert_eq!(row_title(&note), "first  line");
        assert_eq!(menu_header(&note), "first line");
        let rows = actions(&note, PasteAction::Paste, Some("Notes"), false);
        assert_eq!(
            titles(&rows),
            [
                "Paste to Notes",
                "Copy to Clipboard",
                "Paste as Plain Text to Notes",
                "Paste and Keep Window Open",
                "Edit Entry",
                "Pin Entry",
                "Delete Entry",
                "Delete All Entries",
            ]
        );
        assert_eq!(rows[0].shortcut, Some("↵"));
        assert!(rows[4].starts_section && !rows[5].starts_section);
        assert!(rows[6].starts_section && rows[6].is_destructive && rows[7].is_destructive);

        let copy_first = actions(&note, PasteAction::Copy, None, false);
        assert_eq!(
            titles(&copy_first)[..3],
            ["Copy to Clipboard", "Paste", "Paste as Plain Text"]
        );

        let image = entry(2, Content::Image(PathBuf::from("/x/a.png")), 0, Some(5));
        let rows = actions(&image, PasteAction::PlainText, None, true);
        assert_eq!(
            titles(&rows),
            [
                "Paste",
                "Copy to Clipboard",
                "Paste and Keep Window Open",
                "Unpin Entry",
                "Copy Text",
                "Show in Finder",
                "Delete Entry",
                "Delete All Entries",
            ],
            "an image has no text, so a plain-text default pastes it as it is"
        );
        assert!(rows[3].starts_section);

        let file = entry(3, Content::File(PathBuf::from("/x/report.pdf")), 0, None);
        assert_eq!(menu_header(&file), "report.pdf");
        let rows = actions(&file, PasteAction::Paste, None, false);
        assert!(titles(&rows).ends_with(&[
            "Show in Finder",
            "Open",
            "Copy Path",
            "Delete Entry",
            "Delete All Entries"
        ]));
        assert!(offers_copy_text(&file, |_| FileKind::Image));
        assert!(!offers_copy_text(&file, |_| FileKind::Pdf));
        assert!(!offers_copy_text(&note, |_| FileKind::Image));
    }

    #[test]
    fn a_menu_query_keeps_fuzzy_matches_in_order_and_points_at_the_best() {
        let rows = actions(&text(1, "a"), PasteAction::Paste, None, false);
        assert_eq!(
            matching(&rows, "  "),
            ((0..rows.len()).collect::<Vec<_>>(), 0)
        );
        let title = |place: usize, (kept, _): &(Vec<usize>, usize)| rows[kept[place]].title.clone();
        // An abbreviation finds its row.
        let found = matching(&rows, "pnen");
        assert_eq!(title(found.1, &found), "Pin Entry");
        // The best match is highlighted even below an earlier, weaker one.
        let found = matching(&rows, "entry");
        assert_eq!(title(0, &found), "Edit Entry");
        assert_eq!(title(found.1, &found), "Pin Entry");
        assert!(matching(&rows, "zzz").0.is_empty());
        let filters = filter_rows();
        assert_eq!(filters.len(), 7);
        assert!(filters[1].starts_section && !filters[0].starts_section);
        assert_eq!(filters[5].action, TypeFilter::Link);
    }

    #[test]
    fn each_chord_reaches_its_action_and_plain_typing_stays_with_the_field() {
        let held = |command, shift, option, control| Modifiers {
            command,
            shift,
            option,
            control,
        };
        let none = Modifiers::default();
        let command = held(true, false, false, false);
        let resolve = Chord::resolve;
        assert_eq!(resolve(Key::Down, none), Some(Chord::Move(1)));
        assert_eq!(
            resolve(Key::Return, none),
            Some(Chord::Activate(ReturnKey::Default))
        );
        assert_eq!(
            resolve(Key::Return, command),
            Some(Chord::Activate(ReturnKey::Command))
        );
        assert_eq!(
            resolve(Key::Return, held(true, false, false, true)),
            Some(Chord::Activate(ReturnKey::ControlCommand))
        );
        assert_eq!(
            resolve(Key::Return, held(false, false, true, false)),
            Some(Chord::PasteKeepingOpen)
        );
        assert_eq!(
            resolve(Key::Delete, command),
            Some(Chord::Act(Action::Delete))
        );
        assert_eq!(resolve(Key::Delete, none), None);
        let control = held(false, false, false, true);
        assert_eq!(
            resolve(Key::Character('x'), control),
            Some(Chord::Act(Action::Delete))
        );
        assert_eq!(
            resolve(Key::Character('X'), held(false, true, false, true)),
            Some(Chord::Act(Action::DeleteAll))
        );
        assert_eq!(
            resolve(Key::Character('t'), held(true, true, false, false)),
            Some(Chord::Act(Action::CopyText))
        );
        assert_eq!(
            resolve(Key::Character('f'), command),
            Some(Chord::Act(Action::Reveal))
        );
        assert_eq!(
            resolve(Key::Character('e'), command),
            Some(Chord::Act(Action::Edit))
        );
        assert_eq!(
            resolve(Key::Character('.'), command),
            Some(Chord::Act(Action::TogglePin))
        );
        assert_eq!(
            resolve(Key::Character('k'), command),
            Some(Chord::ToggleActions)
        );
        assert_eq!(
            resolve(Key::Character('p'), command),
            Some(Chord::ToggleFilter)
        );
        assert_eq!(
            resolve(Key::Character('1'), command),
            Some(Chord::Pinned(0))
        );
        assert_eq!(
            resolve(Key::Character('0'), command),
            Some(Chord::Pinned(9))
        );
        for typed in ['k', 'p', 'x', 'e', '1', '.'] {
            assert_eq!(resolve(Key::Character(typed), none), None, "{typed}");
        }
        assert!(Chord::Act(Action::Delete).closes_menu());
        assert!(!Chord::Act(Action::TogglePin).closes_menu());
    }

    #[test]
    fn one_escape_never_skips_a_step() {
        use EscapeAction::*;
        assert_eq!(EscapeAction::resolve(Some("paste"), ""), ClearMenuQuery);
        assert_eq!(EscapeAction::resolve(Some(""), "notes"), CloseMenu);
        assert_eq!(EscapeAction::resolve(None, "notes"), ClearQuery);
        assert_eq!(EscapeAction::resolve(None, ""), Leave);
    }

    #[test]
    fn the_information_rows_state_what_each_kind_of_entry_is() {
        let details = Details {
            source: Some("Notes".into()),
            pixel_size: Some((640, 480)),
            file_bytes: Some(1_536_000),
            type_name: Some("PDF document".into()),
            file_kind: FileKind::Pdf,
            home: "/Users/sam".into(),
            copied: "Today at 10:00:00".into(),
            numbers: Default::default(),
        };
        let labels = |entry: &Entry| -> Vec<String> {
            info_rows(entry, &details)
                .into_iter()
                .map(|(label, value)| format!("{label}: {value}"))
                .collect()
        };
        assert_eq!(
            labels(&text(1, "two words")),
            [
                "Source: Notes",
                "Type: Text",
                "Characters: 9",
                "Words: 2",
                "Copied: Today at 10:00:00"
            ]
        );
        assert_eq!(
            labels(&text(2, "#ff8800")),
            ["Source: Notes", "Type: Color", "Copied: Today at 10:00:00"]
        );
        assert_eq!(
            labels(&entry(3, Content::Image("/x/a.png".into()), 0, None))[1..4],
            ["Type: Image", "Dimensions: 640×480", "Size: 1.5 MB"]
        );
        assert_eq!(
            labels(&entry(
                4,
                Content::File("/Users/sam/Documents/a.pdf".into()),
                0,
                None
            ))[1..4],
            [
                "Type: PDF document",
                "Path: ~/Documents/a.pdf",
                "Size: 1.5 MB"
            ]
        );
        assert_eq!(
            fold_home("/Users/samantha/a", "/Users/sam"),
            "/Users/samantha/a"
        );
    }

    #[test]
    fn sizes_and_counts_read_the_way_the_system_writes_them() {
        assert_eq!(file_size(0), "Zero KB");
        assert_eq!(file_size(1), "1 byte");
        assert_eq!(file_size(999), "999 bytes");
        assert_eq!(file_size(1_000), "1 KB");
        assert_eq!(file_size(245_300), "245 KB");
        assert_eq!(file_size(2_000_000), "2 MB");
        assert_eq!(file_size(3_450_000_000), "3.45 GB");
        assert_eq!(grouped(999), "999");
        assert_eq!(grouped(32_000), "32,000");
        assert_eq!(grouped(1_234_567), "1,234,567");
        assert_eq!(
            notice::too_long(32_000),
            "Too long to save. Keep it under 32,000 characters."
        );
    }

    #[test]
    fn every_command_and_switch_reads_back() {
        for command in Command::ALL {
            assert_eq!(Command::for_id(command.id()), Some(command));
            assert!(!command.name().is_empty() && !command.symbol().is_empty());
        }
        let switches: Vec<Switch> = Switch::CLIPBOARD
            .into_iter()
            .chain(Switch::FINDER)
            .collect();
        assert_eq!(switches.len(), 6);
        for switch in switches {
            assert!(!switch.title().is_empty() && !switch.subtitle().is_empty());
        }
        assert_eq!(
            Switch::FinderRename.command(),
            Some(Command::RenameInFinder)
        );
        for (filter, retention) in TypeFilter::ALL.into_iter().zip(Retention::ALL) {
            assert!(!filter.title().is_empty() && !filter.empty_message().is_empty());
            assert!(!retention.title().is_empty());
        }
        assert_eq!(PasteAction::ALL.map(PasteAction::title).len(), 3);
    }
}
