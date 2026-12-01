// Ported from Tinycast (https://github.com/abue-ammar/tinycast), commit
// c2690533874e22df6bef89e8288b2e4e246bc258 (v0.17.0),
// Tinycast/Features/Launcher/Model/CommandID.swift (the compact bar's defaults, options and
// limit), Tinycast/Features/Settings/Panes/CompactShortcutsSection.swift (adding, replacing,
// moving and removing a shortcut) and Tests/CompactBarTests.swift. AGPL-3.0-or-later.
//
// Changed in the port: the options are the ones Islandcast has commands for, so Show Notes,
// My Schedule and Quick AI are left out, and a stored list naming one of them reads as invalid.

//! The commands the compact bar offers as round buttons, in the user's order.

use super::command::Command;

/// The commands a slot can hold, in the order the Settings menus list them.
pub const OPTIONS: [Command; 5] = [
    Command::ClipboardHistory,
    Command::SearchEmoji,
    Command::SearchFiles,
    Command::SearchQuicklinks,
    Command::SearchSnippets,
];

/// How many slots the bar has.
pub const LIMIT: usize = 4;

/// One change the Compact Shortcuts section asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edit {
    Add(Command),
    Replace(Command, Command),
    MoveUp(Command),
    MoveDown(Command),
    Remove(Command),
}

/// The chosen commands: at most [`LIMIT`], each one of [`OPTIONS`], none twice.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CompactBar(Vec<Command>);

impl Default for CompactBar {
    fn default() -> Self {
        Self(OPTIONS[..LIMIT].to_vec())
    }
}

impl CompactBar {
    /// Reads stored command ids. A list with an unknown, unsupported or repeated command, or one
    /// longer than the bar, is rejected whole; an empty list means no shortcuts.
    pub fn from_ids(ids: &[String]) -> Option<Self> {
        let commands: Vec<Command> = ids
            .iter()
            .map(|id| Command::for_entry_id(id).filter(|command| OPTIONS.contains(command)))
            .collect::<Option<_>>()?;
        let unique = commands
            .iter()
            .enumerate()
            .all(|(index, command)| !commands[..index].contains(command));
        (commands.len() <= LIMIT && unique).then_some(Self(commands))
    }

    pub fn ids(&self) -> Vec<String> {
        self.0
            .iter()
            .map(|command| command.id().to_owned())
            .collect()
    }

    pub fn commands(&self) -> &[Command] {
        &self.0
    }

    pub fn is_full(&self) -> bool {
        self.0.len() >= LIMIT
    }

    /// What the Add Shortcut menu offers: the options not yet on the bar.
    pub fn available(&self) -> Vec<Command> {
        OPTIONS
            .into_iter()
            .filter(|option| !self.0.contains(option))
            .collect()
    }

    /// What a slot's menu offers: its own command and the ones not yet on the bar.
    pub fn replacements(&self, command: Command) -> Vec<Command> {
        OPTIONS
            .into_iter()
            .filter(|&option| option == command || !self.0.contains(&option))
            .collect()
    }

    /// Carries out `edit`; one that would break the bar's rules changes nothing.
    pub fn apply(&mut self, edit: Edit) {
        let position = |command| self.0.iter().position(|&slot| slot == command);
        match edit {
            Edit::Add(command) => {
                if !self.is_full() && OPTIONS.contains(&command) && !self.0.contains(&command) {
                    self.0.push(command);
                }
            }
            Edit::Replace(command, replacement) => {
                if let Some(index) = position(command)
                    && OPTIONS.contains(&replacement)
                    && !self.0.contains(&replacement)
                {
                    self.0[index] = replacement;
                }
            }
            Edit::MoveUp(command) => {
                if let Some(index) = position(command).filter(|&index| index > 0) {
                    self.0.swap(index, index - 1);
                }
            }
            Edit::MoveDown(command) => {
                if let Some(index) = position(command).filter(|&index| index + 1 < self.0.len()) {
                    self.0.swap(index, index + 1);
                }
            }
            Edit::Remove(command) => self.0.retain(|&slot| slot != command),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(commands: &[Command]) -> Vec<String> {
        commands
            .iter()
            .map(|command| command.id().to_owned())
            .collect()
    }

    #[test]
    fn the_always_on_commands_lead_the_default() {
        assert_eq!(
            CompactBar::default().commands(),
            [
                Command::ClipboardHistory,
                Command::SearchEmoji,
                Command::SearchFiles,
                Command::SearchQuicklinks,
            ]
        );
    }

    #[test]
    fn stored_lists_keep_their_order_and_invalid_ones_are_rejected_whole() {
        assert_eq!(
            CompactBar::from_ids(&[]).map(|bar| bar.commands().to_vec()),
            Some(Vec::new())
        );
        let chosen = [
            Command::SearchSnippets,
            Command::SearchEmoji,
            Command::ClipboardHistory,
        ];
        let bar = CompactBar::from_ids(&ids(&chosen)).expect("a valid list");
        assert_eq!(bar.commands(), chosen);
        assert_eq!(CompactBar::from_ids(&bar.ids()), Some(bar));
        for invalid in [
            vec!["unknown".to_owned()],
            ids(&[Command::Quit]),
            ids(&[Command::SearchFiles, Command::SearchFiles]),
            ids(&OPTIONS),
            // Tinycast's own Quick AI, which Islandcast has no command for.
            vec!["command:ai-chat".to_owned()],
        ] {
            assert_eq!(CompactBar::from_ids(&invalid), None, "{invalid:?}");
        }
    }

    #[test]
    fn the_menus_offer_what_is_not_on_the_bar() {
        let bar = CompactBar::default();
        assert_eq!(bar.available(), [Command::SearchSnippets]);
        assert_eq!(
            bar.replacements(Command::SearchEmoji),
            [Command::SearchEmoji, Command::SearchSnippets]
        );
    }

    #[test]
    fn edits_follow_the_section_and_refuse_what_breaks_the_rules() {
        let mut bar = CompactBar::default();
        bar.apply(Edit::Add(Command::SearchSnippets));
        assert_eq!(bar, CompactBar::default(), "a full bar takes no more");

        bar.apply(Edit::Replace(Command::SearchFiles, Command::SearchSnippets));
        bar.apply(Edit::Replace(
            Command::SearchEmoji,
            Command::ClipboardHistory,
        ));
        assert_eq!(
            bar.commands(),
            [
                Command::ClipboardHistory,
                Command::SearchEmoji,
                Command::SearchSnippets,
                Command::SearchQuicklinks,
            ]
        );

        bar.apply(Edit::MoveUp(Command::ClipboardHistory));
        bar.apply(Edit::MoveDown(Command::SearchQuicklinks));
        bar.apply(Edit::MoveDown(Command::ClipboardHistory));
        bar.apply(Edit::MoveUp(Command::SearchQuicklinks));
        assert_eq!(
            bar.commands(),
            [
                Command::SearchEmoji,
                Command::ClipboardHistory,
                Command::SearchQuicklinks,
                Command::SearchSnippets,
            ]
        );

        bar.apply(Edit::Remove(Command::ClipboardHistory));
        bar.apply(Edit::Add(Command::Quit));
        bar.apply(Edit::Add(Command::SearchEmoji));
        assert_eq!(bar.commands().len(), 3);
        bar.apply(Edit::Add(Command::SearchFiles));
        assert_eq!(bar.commands().last(), Some(&Command::SearchFiles));
    }
}
