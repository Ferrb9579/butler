//! Finds a setting by its name from the search over the list of settings pages.

use crate::{empty_workspace::ink_color, provider_settings::Section};
use incular::prelude::*;

/// What each page holds, under the names that the page shows.
const ITEMS: &[(&str, Section)] = &[
    ("Thread notifications", Section::General),
    ("Terminal close confirmation", Section::General),
    ("Time format", Section::General),
    ("Keep awake while agents work", Section::General),
    ("Color scheme", Section::Appearance),
    ("Light theme", Section::Appearance),
    ("Dark theme", Section::Appearance),
    ("Add a theme", Section::Appearance),
    ("Find a theme", Section::Appearance),
    ("Make a theme", Section::Appearance),
    ("Edit the colors", Section::Appearance),
    ("Contrast", Section::Appearance),
    ("Word wrap", Section::Appearance),
    ("Chat width", Section::Appearance),
    ("Interface font", Section::Appearance),
    ("Interface font size", Section::Appearance),
    ("Prompt font", Section::Appearance),
    ("Prompt font size", Section::Appearance),
    ("Monospace font", Section::Appearance),
    ("Monospace font size", Section::Appearance),
    ("Terminal font", Section::Appearance),
    ("Terminal font size", Section::Appearance),
    ("Send shortcut", Section::Chat),
    ("Show skills in slash menu", Section::Chat),
    ("Follow-up behavior", Section::Chat),
    ("Tool calls in chat", Section::Chat),
    ("Diff layout", Section::Diffs),
    ("Hide whitespace changes", Section::Diffs),
    ("Default diff file state", Section::Diffs),
    ("Diff colors", Section::Diffs),
    ("Keybindings", Section::Keybindings),
    ("Providers", Section::Providers),
    ("Provider accounts", Section::Providers),
    ("Binary path", Section::Providers),
    ("Custom models", Section::Providers),
    ("Environment variables", Section::Providers),
    ("Add project starts in", Section::Threads),
    ("Clone into host folders", Section::Threads),
    ("Workspace for new threads", Section::Threads),
    (
        "Settle threads when their pull request merges",
        Section::Threads,
    ),
    ("Auto-settle inactive threads", Section::Threads),
    ("Archive confirmation", Section::Threads),
    ("Delete confirmation", Section::Threads),
    ("Scheduled tasks", Section::Scheduled),
    ("Projects", Section::Projects),
    ("Commit and pull request writing", Section::SourceControl),
    ("Worktree location", Section::Worktrees),
    ("Start from remote", Section::Worktrees),
    ("Branch prefix", Section::Worktrees),
    ("Delete worktrees with deleted threads", Section::Worktrees),
    ("Servers", Section::Environments),
    ("Devices with access", Section::Environments),
    ("Version", Section::About),
    ("Open source licenses", Section::About),
    ("Archived threads", Section::Archive),
];

/// Every word has to begin a word of the setting's name or of its page's.
pub fn matches(query: &str) -> Vec<(&'static str, Section)> {
    let query = query.to_lowercase();
    ITEMS
        .iter()
        .copied()
        .filter(|(title, section)| {
            let text = format!("{title} {}", section.title()).to_lowercase();
            query.split_whitespace().all(|word| {
                text.split(|letter: char| !letter.is_alphanumeric())
                    .any(|part| part.starts_with(word))
            })
        })
        .collect()
}

#[derive(Clone)]
pub struct Search {
    input: TextEditingController,
    pub focus: FocusNode,
    query: Signal<String>,
    chosen: Signal<usize>,
}

impl Search {
    pub fn new() -> Self {
        Self {
            input: TextEditingController::new(),
            focus: FocusNode::new(),
            query: Signal::new(String::new()),
            chosen: Signal::new(0),
        }
    }

    pub fn query(&self) -> String {
        self.query.get().trim().to_owned()
    }

    pub fn chosen(&self) -> usize {
        self.chosen.get()
    }

    pub fn clear(&self) {
        self.input.clear();
        self.query.set(String::new());
        self.chosen.set(0);
    }

    /// The box, which opens a page through `open`.
    pub fn field(&self, open: impl Fn(Section) + 'static) -> Widget {
        let typed = self.clone();
        let input = EditableText::new(self.input.clone())
            .center_single_line_vertically(true)
            .focus_node(self.focus.clone())
            .placeholder("Search")
            .placeholder_color(crate::empty_workspace::muted_color())
            .content_padding(EdgeInsets::ZERO)
            .style(
                crate::typography::interface()
                    .font_size(14.0)
                    .line_height_absolute(20.0)
                    .font_weight(FontWeight::W500)
                    .color(ink_color()),
            )
            .on_changed(move |query| {
                typed.query.set(query.to_owned());
                typed.chosen.set(0);
            });
        let search = self.clone();
        KeyboardListener::new(Widget::from(input).accessibility_label("Search settings"))
            .include_semantics(false)
            .on_key(move |event| {
                if !event.state.is_down() || event.is_composing || !search.focus.has_primary_focus()
                {
                    return false;
                }
                let query = search.query();
                if query.is_empty() {
                    return false;
                }
                let found = matches(&query);
                let chosen = search.chosen.get();
                match event.code {
                    Code::Escape => search.clear(),
                    _ if found.is_empty() => return false,
                    Code::ArrowDown => {
                        search.chosen.set((chosen + 1) % found.len());
                    }
                    Code::ArrowUp => {
                        search.chosen.set((chosen + found.len() - 1) % found.len());
                    }
                    Code::Enter | Code::NumpadEnter => {
                        if let Some((_, section)) = found.get(chosen) {
                            search.clear();
                            open(*section);
                        }
                    }
                    _ => return false,
                }
                true
            })
            .into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_setting_is_found_by_the_start_of_any_of_its_words() {
        let titles = |query| {
            matches(query)
                .into_iter()
                .map(|(title, _)| title)
                .collect::<Vec<_>>()
        };
        assert_eq!(titles("term font"), ["Terminal font", "Terminal font size"]);
        assert_eq!(titles("WORKTREES prefix"), ["Branch prefix"]);
        assert!(titles("ont").is_empty());
    }
}
