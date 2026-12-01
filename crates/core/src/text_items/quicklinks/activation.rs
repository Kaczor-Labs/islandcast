// Ported from Tinycast, Tinycast/Features/Quicklinks/UI/QuicklinkCoordinator.swift and
// Tinycast/Features/Quicklinks/Service/QuicklinkLauncher.swift,
// ea30b309809b1337a7716c4239a28a119d831fc5, AGPL-3.0-or-later.

use std::path::{Path, PathBuf};

use super::super::placeholders::{Argument, Arguments, TextContext};
#[cfg(feature = "storage")]
use super::super::placeholders::{BlankArgument, DynamicValues};
#[cfg(feature = "storage")]
use super::destination::has_braces;
use super::{Destination, Error};
#[cfg(feature = "storage")]
use super::{Id, Quicklinks};

/// Where the activation originated.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Source<'a> {
    /// Root-search activation with the query and its clock in Unix milliseconds.
    Root {
        /// Submitted search query.
        query: &'a str,
        /// Activation timestamp.
        now: i64,
    },
    /// Selected row in the argument browser.
    Browser,
    /// A registered per-item shortcut.
    Shortcut,
}

/// Whether to use the handler saved on the quicklink.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Handler {
    /// Prefer the saved handler if present.
    Configured,
    /// Bypass the saved handler for this attempt only.
    SystemDefault,
}

/// What the caller needs to do to complete a quicklink activation.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Launch {
    /// Show or focus the ordered fields while retaining the handler override.
    Arguments {
        /// Fields that still need values.
        missing: Vec<Argument>,
        /// The handler selection for resubmission.
        handler: Handler,
    },
    /// The template requires nonempty selection from the captured target.
    SelectionRequired,
    /// Dispatch through the app's own route handler.
    Internal(String),
    /// Pass the resolved request to the operating system.
    Open(OpenRequest),
}

/// A resolved destination and its optional app override.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OpenRequest {
    /// Checked destination type.
    pub destination: Destination,
    /// Bundle ID when the saved handler should be used.
    pub bundle_id: Option<String>,
}

impl OpenRequest {
    /// Run the request through the platform and report its asynchronous result.
    pub fn run(
        &self,
        platform: &impl LinkPlatform,
        complete: impl FnOnce(Result<(), OpenError>) + Send + 'static,
    ) {
        if let Destination::Path(path) = &self.destination
            && !platform.path_exists(path)
        {
            complete(Err(OpenError::MissingPath(path.clone())));
            return;
        }
        platform.open(self, complete);
    }

    /// Keep the resolved destination and retry it with the default handler.
    pub fn use_default_handler(&self) -> Self {
        Self {
            destination: self.destination.clone(),
            bundle_id: None,
        }
    }
}

/// Required operating-system operations for an open, copy or reveal.
pub trait LinkPlatform {
    /// Check that a local destination still exists.
    fn path_exists(&self, path: &Path) -> bool;

    /// Open with the configured or default application, reporting exactly one result.
    fn open(
        &self,
        request: &OpenRequest,
        complete: impl FnOnce(Result<(), OpenError>) + Send + 'static,
    );

    /// Copy the literal destination template.
    fn copy_link(&self, text: &str) -> Result<(), OpenError>;

    /// Reveal the existing path in the file manager.
    fn reveal_path(&self, path: &Path) -> Result<(), OpenError>;
}

/// Failures that can be presented beside the attempted quicklink.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum OpenError {
    /// Library lookup or usage write failed.
    #[error(transparent)]
    Library(#[from] Error),
    /// The feature or row is currently unavailable for this source.
    #[error("this quicklink is unavailable")]
    Unavailable,
    /// The target did not supply text for a required selection placeholder.
    #[error("could not get the selected text")]
    MissingSelection,
    /// The expansion could not produce a recognized destination.
    #[error("the expanded link is not a URL, file path, or deeplink")]
    Unresolved,
    /// App links cannot run another quicklink.
    #[error("a quicklink cannot open another quicklink")]
    ChainedQuicklink,
    /// Nothing exists at the requested local path.
    #[error("nothing exists at {}", .0.display())]
    MissingPath(PathBuf),
    /// The selected app no longer exists, so the caller can offer a default-handler retry.
    #[error("the configured application is no longer installed")]
    MissingHandler(String),
    /// macOS refused the open and supplied a reason.
    #[error("macOS could not open the link: {0}")]
    Refused(String),
    /// The pasteboard write failed.
    #[error("could not copy the link")]
    CopyFailed,
}

#[cfg(feature = "storage")]
impl Quicklinks {
    /// Copy the saved template verbatim without resolving its placeholders.
    pub fn copy(&self, id: &Id, platform: &impl LinkPlatform) -> Result<(), OpenError> {
        platform.copy_link(&self.find(id)?.draft.link)
    }

    /// Reveal a saved local path without expanding templates or opening the destination.
    pub fn reveal(
        &self,
        id: &Id,
        home: &Path,
        platform: &impl LinkPlatform,
    ) -> Result<(), OpenError> {
        let row = self.find(id)?;
        let link = &row.draft.link;
        if !has_braces(link)
            && let Some(Destination::Path(path)) = Destination::resolve(link, home)
        {
            if !platform.path_exists(&path) {
                return Err(OpenError::MissingPath(path));
            }
            return platform.reveal_path(&path);
        }
        Err(OpenError::Unresolved)
    }
}

/// Inputs captured for one open attempt and kept unchanged across a selection retry.
#[derive(Debug)]
pub struct Attempt<'a> {
    /// Activation surface.
    pub source: Source<'a>,
    /// Configured or one-time default handler.
    pub handler: Handler,
    /// User-entered values.
    pub arguments: &'a Arguments,
    /// Captured clipboard and selection.
    pub context: &'a TextContext,
    /// Home directory for tilde paths.
    pub home: &'a Path,
}

/// Validate activation, collect missing input, then resolve or dispatch the quicklink.
#[cfg(feature = "storage")]
pub fn request_open(
    library: &mut Quicklinks,
    id: &Id,
    attempt: &Attempt<'_>,
    dynamic: &impl DynamicValues,
) -> Result<Launch, OpenError> {
    open_with_selection(library, id, attempt, dynamic, false)
}

/// Resume an open after one selection copy attempt, even if it returned no text.
#[cfg(feature = "storage")]
pub fn request_open_after_selection(
    library: &mut Quicklinks,
    id: &Id,
    attempt: &Attempt<'_>,
    dynamic: &impl DynamicValues,
) -> Result<Launch, OpenError> {
    open_with_selection(library, id, attempt, dynamic, true)
}

#[cfg(feature = "storage")]
fn open_with_selection(
    library: &mut Quicklinks,
    id: &Id,
    attempt: &Attempt<'_>,
    dynamic: &impl DynamicValues,
    selection_tried: bool,
) -> Result<Launch, OpenError> {
    let settings = library.preferences()?;
    let row = library.find(id)?;
    if !settings.enabled
        || !row.enabled
        || (matches!(attempt.source, Source::Root { .. })
            && (!settings.show_in_launcher || !row.draft.show_in_root))
    {
        return Err(OpenError::Unavailable);
    }

    let template = row.template();
    let mut seeded = None;
    if settings.pass_selected_text
        && attempt.source == Source::Shortcut
        && let Some(field) = template.arguments().into_iter().next()
        && field.options.is_empty()
        && !attempt.arguments.contains_key(&field.name)
    {
        if attempt.context.selection.is_empty() {
            if !selection_tried {
                return Ok(Launch::SelectionRequired);
            }
        } else {
            // Tinycast/Features/Quicklinks/UI/QuicklinkCoordinator.swift:129-134 trims the seed and
            // seeds nothing from a blank selection; `{selection}` keeps the raw text.
            let text = attempt.context.selection.trim();
            if !text.is_empty() {
                let mut values = attempt.arguments.clone();
                values.insert(field.name, text.to_owned());
                seeded = Some(values);
            }
        }
    }
    let arguments = seeded.as_ref().unwrap_or(attempt.arguments);
    let missing = template.missing_arguments(arguments, BlankArgument::UseDefault);
    if !missing.is_empty() {
        return Ok(Launch::Arguments {
            missing,
            handler: attempt.handler,
        });
    }
    if template.reads_selection() && attempt.context.selection.is_empty() {
        return if selection_tried {
            Err(OpenError::MissingSelection)
        } else {
            Ok(Launch::SelectionRequired)
        };
    }

    // The launcher's own ranking already learned this open; a second copy here would survive
    // Reset Ranking (Tinycast/Features/Launcher/Model/LauncherRankingStore.swift:90-109).
    let expansion = template
        .expand(
            attempt.context,
            arguments,
            BlankArgument::UseDefault,
            dynamic,
        )
        .map_err(|_| OpenError::Unresolved)?;
    let destination =
        Destination::resolve(&expansion.text, attempt.home).ok_or(OpenError::Unresolved)?;
    if let Destination::DeepLink(link) = &destination
        && let Ok(url) = url::Url::parse(link)
        && url.scheme() == "islandcast"
    {
        let action = url.host_str().unwrap_or_else(|| {
            url.path()
                .trim_start_matches('/')
                .split('/')
                .next()
                .unwrap_or_default()
        });
        if let Ok(url::Host::Domain(action)) = url::Host::parse(action)
            && (action.eq_ignore_ascii_case("quicklink")
                || action.eq_ignore_ascii_case("quicklinks"))
        {
            return Err(OpenError::ChainedQuicklink);
        }
        return Ok(Launch::Internal(link.clone()));
    }
    let bundle_id = match attempt.handler {
        Handler::Configured => row.draft.bundle_id,
        Handler::SystemDefault => None,
    };
    Ok(Launch::Open(OpenRequest {
        destination,
        bundle_id,
    }))
}
