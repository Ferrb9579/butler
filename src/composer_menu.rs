//! The suggestions that open while typing `/`, `$` or `@` in the message box.
//! Reference: T3 Code v0.1.11 packages/shared/src/composerTrigger.ts,
//! ComposerCommandMenu.tsx and useComposerMenuItems.ts.

use crate::{
    empty_workspace::{ink_color, muted_color, rule_color},
    settings_icons::{file_tree_file, icon},
    typography,
    ui::{Button, ButtonStyle, ButtonVariant},
};
use butler::{
    agent::commands::{self, AgentCommand, CommandKind},
    profile::Provider,
    project_file_views::{self as files, Index},
};
use incular::{prelude::*, runtime::BuildContext, text::TextSelection, widgets::MouseRegion};
use std::{
    cell::RefCell,
    ops::Range,
    path::{Path, PathBuf},
    rc::Rc,
    time::{Duration, Instant},
};

fn hover_color() -> Color {
    crate::theme::rgba(244, 244, 245, 255)
}
const FILE_LIMIT: usize = 50;
const ROW: f32 = 28.0;
const MAX_HEIGHT: f32 = 288.0;
/// Files and commands are listed afresh when the menu has been closed a while.
const FRESH: Duration = Duration::from_secs(10);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Kind {
    Slash,
    Skill,
    File,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct Trigger {
    kind: Kind,
    query: String,
    range: Range<usize>,
}

/// The word at the caret, when it asks for suggestions.
fn trigger(text: &str, caret: usize) -> Option<Trigger> {
    let before = text.get(..caret)?;
    let start = before
        .char_indices()
        .rev()
        .find(|(_, ch)| ch.is_whitespace())
        .map_or(0, |(index, ch)| index + ch.len_utf8());
    let word = &before[start..];
    let query = word.get(1..)?.to_owned();
    let kind = match word.as_bytes().first()? {
        b'/' => {
            // A second slash makes the whole word a path.
            let whole = text[start + 1..].split(char::is_whitespace).next()?;
            if whole.contains(['/', '\\']) {
                return None;
            }
            Kind::Slash
        }
        // `$5` and `$10k` are money.
        b'$' if !query.starts_with(|ch: char| ch.is_ascii_digit() || ch == '.') => Kind::Skill,
        b'@' => Kind::File,
        _ => return None,
    };
    Some(Trigger {
        kind,
        query,
        range: start..caret,
    })
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum Action {
    Insert(String),
    PickModel,
    FreshSession,
    ShowLimits,
}

#[derive(Clone, Debug)]
struct Suggestion {
    label: String,
    description: String,
    file: Option<PathBuf>,
    action: Action,
}

#[derive(Default)]
struct Sources {
    root: Option<PathBuf>,
    provider: Option<Provider>,
    read_at: Option<Instant>,
    wanted: bool,
    busy: bool,
    files: Option<Rc<Index>>,
    commands: Vec<AgentCommand>,
}

/// What the suggestions are for.
#[derive(Clone)]
pub struct Scope {
    pub input: TextEditingController,
    pub provider: Provider,
    /// The project folder; a thread without a project has no files to name.
    pub root: Option<PathBuf>,
    pub skills_in_slash: bool,
    /// Whether there is a session that `/clear` can end.
    pub started: bool,
    pub changed: Rc<dyn Fn(&str)>,
    pub pick_model: Rc<dyn Fn()>,
    pub fresh_session: Rc<dyn Fn()>,
    /// `None` where the provider does not say what is left.
    pub show_limits: Option<Rc<dyn Fn()>>,
}

#[derive(Clone)]
pub struct CommandMenu {
    sources: Rc<RefCell<Sources>>,
    revision: Signal<u64>,
    wanted: Signal<u64>,
    highlighted: Signal<usize>,
    /// The text for which the menu was closed with Escape.
    dismissed: Rc<RefCell<Option<String>>>,
    scroll: ScrollController,
}

impl Default for CommandMenu {
    fn default() -> Self {
        Self {
            sources: Rc::default(),
            revision: Signal::new(0),
            wanted: Signal::new(0),
            highlighted: Signal::new(0),
            dismissed: Rc::default(),
            scroll: ScrollController::new(),
        }
    }
}

impl CommandMenu {
    fn open_trigger(&self, scope: &Scope) -> Option<Trigger> {
        let selection = scope.input.selection();
        if !selection.is_collapsed() {
            return None;
        }
        let text = scope.input.text();
        if self.dismissed.borrow().as_ref() == Some(&text) {
            return None;
        }
        trigger(&text, selection.extent)
            .filter(|found| found.kind != Kind::File || scope.root.is_some())
    }

    fn suggestions(&self, scope: &Scope, found: &Trigger) -> Vec<Suggestion> {
        let sources = self.sources.borrow();
        let query = found.query.to_lowercase();
        let mut list = Vec::new();
        if found.kind == Kind::File {
            let Some(index) = &sources.files else {
                return list;
            };
            return files::matching_files(index, &query)
                .into_iter()
                .take(FILE_LIMIT)
                .filter_map(|path| {
                    Some(Suggestion {
                        label: path.file_name()?.to_str()?.to_owned(),
                        description: path
                            .parent()
                            .map(|folder| folder.display().to_string())
                            .unwrap_or_default(),
                        action: Action::Insert(format!(
                            "{} ",
                            crate::file_mentions::serialize(&path)?
                        )),
                        file: Some(path),
                    })
                })
                .collect();
        }
        let at_start = found.range.start == 0;
        if found.kind == Kind::Slash {
            list.push(Suggestion {
                label: "/model".into(),
                description: "Switch response model for this thread".into(),
                file: None,
                action: Action::PickModel,
            });
            if at_start && scope.started {
                list.push(Suggestion {
                    label: "/clear".into(),
                    description: "Start a fresh session; earlier messages stay visible".into(),
                    file: None,
                    action: Action::FreshSession,
                });
            }
            if at_start && scope.show_limits.is_some() {
                list.push(Suggestion {
                    label: crate::limits_panel::COMMAND.into(),
                    description: crate::limits_panel::DESCRIPTION.into(),
                    file: None,
                    action: Action::ShowLimits,
                });
            }
        }
        list.extend(
            sources
                .commands
                .iter()
                .filter(|command| match found.kind {
                    Kind::Skill => command.kind == CommandKind::Skill,
                    _ if command.kind == CommandKind::Skill => scope.skills_in_slash,
                    _ => at_start,
                })
                .map(|command| Suggestion {
                    label: match (found.kind, command.kind) {
                        (Kind::Skill, _) => command.name.clone(),
                        (_, CommandKind::Skill) => format!("/skill:{}", command.name),
                        _ => format!("/{}", command.name),
                    },
                    description: command.description.clone(),
                    file: None,
                    action: Action::Insert(command.invocation(scope.provider)),
                }),
        );
        let mut ranked = list
            .into_iter()
            .filter_map(|item| Some((rank(&item, &query)?, item)))
            .collect::<Vec<_>>();
        ranked.sort_by_key(|(rank, _)| *rank);
        ranked.into_iter().map(|(_, item)| item).collect()
    }

    /// Handles a key while suggestions are open.
    pub fn key(&self, scope: &Scope, key: &KeyboardKey) -> bool {
        let Some(found) = self.open_trigger(scope) else {
            return false;
        };
        if *key == KeyboardKey::Named(NamedKey::Escape) {
            *self.dismissed.borrow_mut() = Some(scope.input.text());
            self.revision.update(|count| *count += 1);
            return true;
        }
        let list = self.suggestions(scope, &found);
        if list.is_empty() {
            return false;
        }
        let current = self.highlighted.get().min(list.len() - 1);
        match key {
            KeyboardKey::Named(NamedKey::ArrowDown) => self.highlight((current + 1) % list.len()),
            KeyboardKey::Named(NamedKey::ArrowUp) => {
                self.highlight((current + list.len() - 1) % list.len());
            }
            KeyboardKey::Named(NamedKey::Enter | NamedKey::Tab) => {
                self.choose(scope, &found, &list[current]);
            }
            _ => return false,
        }
        true
    }

    fn highlight(&self, index: usize) {
        self.highlighted.set(index);
        if self.scroll.has_clients() {
            let (top, view) = (index as f32 * ROW, self.scroll.viewport_extent());
            let offset = self.scroll.offset();
            if top < offset {
                self.scroll.jump_to(top);
            } else if top + ROW > offset + view {
                self.scroll
                    .jump_to((top + ROW - view).min(self.scroll.max_offset()));
            }
        }
    }

    fn choose(&self, scope: &Scope, found: &Trigger, item: &Suggestion) {
        let replacement = match &item.action {
            Action::Insert(text) => text.as_str(),
            Action::PickModel | Action::FreshSession | Action::ShowLimits => "",
        };
        let text = scope.input.text();
        let next = format!(
            "{}{replacement}{}",
            &text[..found.range.start],
            &text[found.range.end..]
        );
        let caret = found.range.start + replacement.len();
        scope.input.set_value(
            TextEditingValue::new(next.clone()).with_selection(TextSelection::collapsed(caret)),
        );
        self.highlighted.set(0);
        (scope.changed)(&next);
        match item.action {
            Action::PickModel => (scope.pick_model)(),
            Action::FreshSession => (scope.fresh_session)(),
            Action::ShowLimits => {
                if let Some(show) = &scope.show_limits {
                    show();
                }
            }
            Action::Insert(_) => {}
        }
    }

    /// Runs after each edit: list files and commands when they are needed.
    pub fn edited(&self, scope: &Scope) {
        self.highlighted.set(0);
        if self.open_trigger(scope).is_none() {
            return;
        }
        let mut sources = self.sources.borrow_mut();
        let same = sources.root == scope.root && sources.provider == Some(scope.provider);
        if sources.wanted || (same && sources.read_at.is_some_and(|at| at.elapsed() < FRESH)) {
            return;
        }
        if !same {
            sources.files = None;
            sources.commands.clear();
            sources.read_at = None;
        }
        sources.root.clone_from(&scope.root);
        sources.provider = Some(scope.provider);
        sources.wanted = true;
        self.wanted.update(|count| *count += 1);
    }

    /// Runs while the window builds, where background work can be started.
    pub fn poll(&self, cx: &BuildContext) {
        self.wanted.get();
        let mut sources = self.sources.borrow_mut();
        let Some(provider) = sources.provider.filter(|_| sources.wanted && !sources.busy) else {
            return;
        };
        sources.busy = true;
        let menu = self.clone();
        let root = sources.root.clone();
        let _ = cx.spawn_blocking(
            move || {
                let home = std::env::var_os("HOME").map(PathBuf::from);
                (
                    commands::find(provider, home.as_deref(), root.as_deref()),
                    root.as_deref().and_then(index),
                )
            },
            move |loaded, _| {
                let mut sources = menu.sources.borrow_mut();
                sources.busy = false;
                sources.wanted = false;
                sources.read_at = Some(Instant::now());
                if let Ok((commands, files)) = loaded {
                    sources.commands = commands;
                    sources.files = files.map(Rc::new);
                }
                drop(sources);
                menu.revision.update(|count| *count += 1);
            },
        );
    }

    /// `None` when nothing at the caret asks for suggestions.
    pub fn view(&self, scope: &Scope) -> Option<Widget> {
        self.revision.get();
        let found = self.open_trigger(scope)?;
        let list = self.suggestions(scope, &found);
        if list.is_empty() {
            let loading = self.sources.borrow().read_at.is_none();
            let message = match (found.kind, loading) {
                (Kind::File, true) => "Searching workspace files...",
                (_, true) => "Searching workspace skills...",
                (Kind::File, false) => "No matching files or folders.",
                (Kind::Skill, false) => "No skills found. Try / to browse provider commands.",
                (Kind::Slash, false) => "No matching command.",
            };
            return Some(framed(
                Container::new()
                    .padding(EdgeInsets::symmetric(20.0, 14.0))
                    .child(words(message, FontWeight::W400, muted_color()))
                    .into(),
                46.0,
            ));
        }
        let height = (list.len() as f32 * ROW).min(MAX_HEIGHT);
        let highlighted = self.highlighted.get().min(list.len() - 1);
        let rows = list.into_iter().enumerate().map(|(index, item)| {
            let (menu, scope, found) = (self.clone(), scope.clone(), found.clone());
            let hover = self.highlighted.clone();
            let mut line: Vec<Widget> = Vec::new();
            if let Some(file) = &item.file {
                line.push(file_tree_file(file, 16.0, muted_color()));
            } else if item.label.starts_with("/skill:") || found.kind == Kind::Skill {
                line.push(icon("zap", 14.0, muted_color()));
            }
            line.extend([
                Container::new()
                    .constraints(Constraints::new(0.0, 280.0, 0.0, ROW))
                    .child(words(&item.label, FontWeight::W500, ink_color()))
                    .into(),
                Expanded::new(words(&item.description, FontWeight::W400, muted_color())).into(),
            ]);
            let label = item.label.clone();
            let button = Button::with_child(
                label,
                Row::new(line)
                    .spacing(8.0)
                    .cross_axis_alignment(CrossAxisAlignment::Center)
                    .into(),
            )
            .style(
                ButtonStyle::new()
                    .variant(ButtonVariant::Ghost)
                    .height(ROW)
                    .border_radius(8.0)
                    .background(if index == highlighted {
                        hover_color()
                    } else {
                        Color::TRANSPARENT
                    })
                    .padding(EdgeInsets::symmetric(8.0, 0.0))
                    .alignment(Alignment::CENTER_LEFT),
            )
            .on_click(move || menu.choose(&scope, &found, &item));
            MouseRegion::new(button)
                .opaque(false)
                .on_enter(move |_| {
                    hover.set(index);
                })
                .into()
        });
        let list = SingleChildScrollView::new(
            Column::new(rows.collect::<Vec<Widget>>())
                .main_axis_size(MainAxisSize::Min)
                .cross_axis_alignment(CrossAxisAlignment::Stretch),
        )
        .controller(self.scroll.clone());
        Some(framed(
            Container::new()
                .padding(EdgeInsets::all(8.0))
                .child(list)
                .into(),
            height + 16.0,
        ))
    }
}

fn index(root: &Path) -> Option<Index> {
    return files::index_local(root).ok();
}

/// Lower is better: exact, prefix, start of a word, inside, then description.
fn rank(item: &Suggestion, query: &str) -> Option<u8> {
    if query.is_empty() {
        return Some(0);
    }
    let name = item.label.trim_start_matches('/').to_lowercase();
    let bare = name.trim_start_matches("skill:");
    if bare == query || name == query {
        Some(0)
    } else if bare.starts_with(query) || name.starts_with(query) {
        Some(1)
    } else if name
        .split(['-', '_', ':'])
        .any(|part| part.starts_with(query))
    {
        Some(2)
    } else if name.contains(query) {
        Some(3)
    } else {
        item.description.to_lowercase().contains(query).then_some(4)
    }
}

fn words(value: &str, weight: FontWeight, color: Color) -> Widget {
    Text::new(value)
        .style(
            typography::interface()
                .font_size(12.0)
                .font_weight(weight)
                .color(color),
        )
        .max_lines(Some(1))
        .overflow(TextOverflow::Ellipsis)
        .into()
}

/// A drawer whose bottom edge meets the top of the message box.
pub(crate) fn framed(child: Widget, height: f32) -> Widget {
    let corner = Radius::circular(12.0);
    let shape = BorderRadius::only(corner, corner, Radius::ZERO, Radius::ZERO);
    Container::new()
        .height(height + 2.0)
        .decoration(
            BoxDecoration::new()
                .color(crate::empty_workspace::white_color())
                .border(Border::new(1.0, rule_color()))
                .border_radius(shape),
        )
        .child(ClipRRect::new(shape, child))
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_word_at_the_caret_opens_the_menu() {
        let kind = |text: &str| trigger(text, text.len()).map(|found| (found.kind, found.query));
        assert_eq!(kind("/mod"), Some((Kind::Slash, "mod".into())));
        assert_eq!(kind("see @src/ma"), Some((Kind::File, "src/ma".into())));
        assert_eq!(kind("use $pdf"), Some((Kind::Skill, "pdf".into())));
        for plain in ["", "a/b", "/usr/bin", "costs $5", "$10k.", "a@b", "@x done"] {
            assert_eq!(kind(plain), None, "{plain}");
        }
        // The path is still a path while the caret stands before its second slash.
        assert_eq!(trigger("/usr/bin", 4), None);
        assert_eq!(trigger("héllo @é", 10).unwrap().range, 7..10);
    }

    #[test]
    fn names_rank_above_descriptions() {
        let item = |label: &str, description: &str| Suggestion {
            label: label.into(),
            description: description.into(),
            file: None,
            action: Action::PickModel,
        };
        assert_eq!(rank(&item("/skill:pdf", ""), "pdf"), Some(0));
        assert_eq!(rank(&item("/security-review", ""), "rev"), Some(2));
        assert_eq!(rank(&item("/x", "Review it"), "review"), Some(4));
        assert_eq!(rank(&item("/x", ""), "review"), None);
    }
}
