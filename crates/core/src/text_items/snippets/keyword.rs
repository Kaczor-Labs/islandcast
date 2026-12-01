// Ported from Tinycast, Tinycast/Features/Snippets/Model/SnippetKeywordPolicy.swift,
// ea30b309809b1337a7716c4239a28a119d831fc5, AGPL-3.0-or-later.

use std::time::Duration;

use unicode_segmentation::UnicodeSegmentation as _;

use super::super::{Enabled, fold};
use super::{Id, Snapshot};

const MAX_GRAPHEMES: usize = 256;
const INACTIVITY: Duration = Duration::from_secs(15);

/// What the listener observed in the currently eligible text editor.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Input<'a> {
    /// Text typed by the user.
    Text(&'a str),
    /// Backspace removes one grapheme without running a match.
    DeleteBackward,
    /// Real input or a target change that invalidates a pending expansion.
    Reset,
    /// A synthetic event or a modifier-only change.
    Ignore,
}

/// The eligibility and live status of the listener.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ListenerState {
    /// The user switched off keyword expansion.
    Off,
    /// The expected grant or session tap is unavailable.
    NeedsAccessibility,
    /// The listener has an enabled tap for the active session.
    Active,
}

/// The platform's current event tap state.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TapState {
    /// No tap exists.
    Absent,
    /// A tap exists but was disabled by the system.
    Disabled,
    /// The tap is receiving events.
    Active,
}

/// Next event tap operation needed to honor the user's setting.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ListenerAction {
    /// Existing tap state already agrees with the policy.
    Keep,
    /// Register the session event tap.
    Install,
    /// Reenable a tap disabled by the system.
    Reenable,
    /// Drop the session event tap and clear pending matches.
    Remove,
}

/// Decide listener state without prompting for permissions or posting events.
pub fn listener_action(
    enabled: Enabled,
    session: ListenerState,
    tap: TapState,
) -> (ListenerState, ListenerAction) {
    use ListenerAction::{Install, Keep, Reenable, Remove};
    let inactive = if tap == TapState::Absent {
        Keep
    } else {
        Remove
    };
    if !enabled.is_on() {
        return (ListenerState::Off, inactive);
    }
    if session != ListenerState::Active {
        return (ListenerState::NeedsAccessibility, inactive);
    }
    match tap {
        TapState::Absent => (ListenerState::NeedsAccessibility, Install),
        TapState::Disabled => (ListenerState::NeedsAccessibility, Reenable),
        TapState::Active => (ListenerState::Active, Keep),
    }
}

/// A matched keyword tied to the input generation that produced it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct KeywordMatch {
    /// Matched snippet identity.
    pub id: Id,
    /// Exact text observed at the end of the buffer, for guarded replacement.
    pub typed: String,
    generation: u64,
}

#[derive(Debug)]
struct Keyword {
    id: Id,
    folded: String,
    graphemes: usize,
}

/// Match enabled keywords without retaining more than the most recent 256 graphemes.
#[derive(Debug, Default)]
pub struct KeywordBuffer {
    keywords: Vec<Keyword>,
    text: String,
    last_input: Option<Duration>,
    generation: u64,
    prompt_open: bool,
}

impl KeywordBuffer {
    /// Replace the eligible keywords from a library snapshot and cancel stale input.
    pub fn update(&mut self, snapshot: &Snapshot, enabled: Enabled) {
        self.keywords.clear();
        if enabled.is_on() {
            self.keywords
                .extend(snapshot.records.iter().filter_map(|row| {
                    let keyword = row.draft.keyword.as_deref()?.trim();
                    let graphemes = keyword.graphemes(true).take(MAX_GRAPHEMES + 1).count();
                    (row.draft.enabled && (1..=MAX_GRAPHEMES).contains(&graphemes)).then(|| {
                        Keyword {
                            id: row.id.clone(),
                            folded: fold(keyword),
                            graphemes,
                        }
                    })
                }));
            self.keywords.sort_by(|left, right| {
                right
                    .graphemes
                    .cmp(&left.graphemes)
                    .then_with(|| left.id.cmp(&right.id))
            });
        }
        self.finish_prompt();
    }

    /// Apply one input using a monotonic timestamp from the caller.
    pub fn input(&mut self, input: Input<'_>, now: Duration) -> Option<KeywordMatch> {
        if self.prompt_open || input == Input::Ignore {
            return None;
        }
        self.generation = self.generation.wrapping_add(1);
        if self
            .last_input
            .is_some_and(|last| now.saturating_sub(last) > INACTIVITY)
        {
            self.clear_text();
        }

        match input {
            Input::Reset => {
                self.clear_text();
                return None;
            }
            Input::DeleteBackward => {
                if let Some((index, _)) = self.text.grapheme_indices(true).next_back() {
                    self.text.truncate(index);
                }
                self.last_input = Some(now);
                return None;
            }
            Input::Text(text) => self.text.push_str(text),
            Input::Ignore => return None,
        }
        self.last_input = Some(now);

        if let Some((index, _)) = self
            .text
            .grapheme_indices(true)
            .rev()
            .nth(MAX_GRAPHEMES - 1)
        {
            self.text.drain(..index);
        }
        // Segmented once per key and folded once per keyword length, however large the library.
        let starts: Vec<_> = self.text.grapheme_indices(true).map(|(at, _)| at).collect();
        let mut folded = vec![None; starts.len() + 1];
        let matched = self.keywords.iter().find_map(|keyword| {
            let start = *starts.get(starts.len().checked_sub(keyword.graphemes)?)?;
            let typed = &self.text[start..];
            let suffix = folded[keyword.graphemes].get_or_insert_with(|| fold(typed));
            (*suffix == keyword.folded).then(|| KeywordMatch {
                id: keyword.id.clone(),
                typed: typed.to_owned(),
                generation: self.generation,
            })
        });
        if matched.is_some() {
            self.clear_text();
        }
        matched
    }

    /// Check whether further input has canceled the captured match.
    pub fn is_current(&self, matched: &KeywordMatch) -> bool {
        matched.generation == self.generation
    }

    /// Pause matching for one argument dialog while keeping its captured match valid.
    pub fn begin_prompt(&mut self, matched: &KeywordMatch) -> bool {
        if self.prompt_open || !self.is_current(matched) {
            return false;
        }
        self.clear_text();
        self.prompt_open = true;
        true
    }

    /// Resume after completion or cancellation and invalidate the captured match.
    pub fn finish_prompt(&mut self) {
        self.prompt_open = false;
        self.generation = self.generation.wrapping_add(1);
        self.clear_text();
    }

    fn clear_text(&mut self) {
        self.last_input = None;
        self.text.clear();
    }
}
