//! The branch menu: search, switch, or create one from what was typed.
//! Pinned T3 BranchPicker.tsx and BranchToolbarBranchSelector.tsx.

use crate::{
    diff_panel::Lookup,
    empty_workspace::{ink_color, muted_color, rule_color},
    git_controls::{BranchChoice, GitControls},
    popover,
    settings_icons::icon,
    typography,
    ui::{Button, ButtonStyle, ButtonVariant},
};
use butler::branches::{Branch, typed_name};
use incular::{prelude::*, runtime::BuildContext, widgets::MenuController};
use std::{
    path::{Path, PathBuf},
    rc::Rc,
};

const ROW: f32 = 28.0;
const VISIBLE_ROWS: usize = 8;
const SEARCH: f32 = 37.0;

#[derive(Clone)]
pub struct BranchMenu {
    menu: MenuController,
    query: TextEditingController,
    focus: FocusNode,
    marked: Signal<usize>,
    opened: Signal<u64>,
    branches: Lookup<(PathBuf, u64), Vec<Branch>>,
    controls: GitControls,
}

/// One checkout's branches, ready to show from any control.
#[derive(Clone)]
pub struct Branches {
    owner: BranchMenu,
    root: PathBuf,
    list: Rc<Vec<Branch>>,
}

impl Branches {
    pub fn current(&self) -> Option<&str> {
        self.list
            .iter()
            .find(|branch| branch.current)
            .map(|branch| branch.name.as_str())
    }

    /// `anchor` gets the action that opens the menu.
    pub fn menu(&self, anchor: impl FnOnce(Rc<dyn Fn()>) -> Widget) -> Widget {
        self.owner
            .view(self.root.clone(), self.list.clone(), anchor)
    }

    /// The strip under a new thread's message box.
    pub fn strip(&self) -> Widget {
        let name = self.current().unwrap_or("Select ref").to_owned();
        let control = self.menu(move |open| {
            Button::with_child(
                format!("Branch: {name}"),
                Row::new([
                    icon("git-branch", 12.0, muted_color()),
                    line_text(&name, 12.0, muted_color()),
                    icon("chevron-down", 12.0, muted_color()),
                ])
                .spacing(5.0)
                .main_axis_size(MainAxisSize::Min)
                .cross_axis_alignment(CrossAxisAlignment::Center)
                .into(),
            )
            .style(
                ButtonStyle::new()
                    .variant(ButtonVariant::Ghost)
                    .background(Color::TRANSPARENT)
                    .height(24.0)
                    .padding(EdgeInsets::symmetric(7.0, 0.0)),
            )
            .on_click(move || open())
            .into()
        });
        let place = Row::new([
            icon("folder", 12.0, muted_color()),
            line_text("Local checkout", 12.0, muted_color()),
        ])
        .spacing(5.0)
        .main_axis_size(MainAxisSize::Min)
        .cross_axis_alignment(CrossAxisAlignment::Center);
        let mut lines = vec![Widget::from(
            Container::new()
                .padding(EdgeInsets::symmetric(8.0, 6.0))
                .child(
                    Row::new([Widget::from(Expanded::new(place)), control])
                        .cross_axis_alignment(CrossAxisAlignment::Center),
                ),
        )];
        if let Some(reason) = self.owner.controls.failure(&self.root) {
            lines.push(
                Container::new()
                    .padding(EdgeInsets::symmetric(15.0, 0.0))
                    .child(crate::git_commit_dialog::paragraph(&reason, 12.0, false))
                    .into(),
            );
        }
        Column::new(lines)
            .main_axis_size(MainAxisSize::Min)
            .cross_axis_alignment(CrossAxisAlignment::Stretch)
            .into()
    }
}

impl BranchMenu {
    pub fn new(controls: GitControls) -> Self {
        Self {
            menu: MenuController::new(),
            query: TextEditingController::new(),
            focus: FocusNode::new(),
            marked: Signal::new(0),
            opened: Signal::new(0),
            branches: Lookup::default(),
            controls,
        }
    }

    /// The checkout's branches, read when the menu opens or an action ends.
    pub fn poll(&self, cx: &BuildContext, root: Option<&Path>) -> Option<Branches> {
        let key = root.map(|root| {
            let revision = self.opened.get().wrapping_add(self.controls.revision());
            (root.to_owned(), revision)
        });
        let runner = key
            .as_ref()
            .and_then(|(root, _)| self.controls.runner(root).ok());
        let place = root.map(Path::to_owned);
        let list = self
            .branches
            .latest(cx, key, move || runner?.list_branches(&place?).ok())?;
        Some(Branches {
            owner: self.clone(),
            root: root?.to_owned(),
            list,
        })
    }

    fn view(
        &self,
        root: PathBuf,
        branches: Rc<Vec<Branch>>,
        anchor: impl FnOnce(Rc<dyn Fn()>) -> Widget,
    ) -> Widget {
        let toggle: Rc<dyn Fn()> = {
            let menu = self.clone();
            Rc::new(move || {
                if menu.menu.is_open() {
                    menu.menu.close();
                } else {
                    menu.query.clear();
                    menu.marked.set(0);
                    menu.opened.update(|count| *count = count.wrapping_add(1));
                    menu.menu.open(None);
                    menu.focus.request_focus();
                }
            })
        };
        let rows = branches.len().clamp(2, VISIBLE_ROWS) as f32;
        let size = Size::new(320.0, SEARCH + 8.0 + ROW * rows + 2.0);
        let menu = self.clone();
        popover::panel(&self.menu, size, anchor(toggle), move || {
            let (menu, root, branches) = (menu.clone(), root.clone(), branches.clone());
            Builder::new(move |_| menu.panel(&root, &branches)).into()
        })
    }

    fn panel(&self, root: &Path, branches: &[Branch]) -> Widget {
        let typed = typed_name(&self.query.text());
        let choices = choices(branches, &typed);
        let marked = self.marked.get().min(choices.len().saturating_sub(1));
        let pick = {
            let (menu, root) = (self.clone(), root.to_owned());
            Rc::new(move |choice: &BranchChoice| {
                menu.menu.close();
                if !matches!(choice, BranchChoice::Existing(branch) if branch.current) {
                    menu.controls.switch_branch(root.clone(), choice.clone());
                }
            })
        };
        let rows: Vec<Widget> = choices
            .iter()
            .enumerate()
            .map(|(index, choice)| {
                let (pick, picked) = (pick.clone(), choice.clone());
                let (label, badge, blocked) = match choice {
                    BranchChoice::Existing(branch) => (
                        branch.name.clone(),
                        branch.badge(),
                        branch.elsewhere.is_some(),
                    ),
                    BranchChoice::New(name) => (format!("Create new ref \"{name}\""), None, false),
                };
                let mut line = vec![Widget::from(Expanded::new(line_text(
                    &label,
                    13.0,
                    if blocked { muted_color() } else { ink_color() },
                )))];
                if let Some(badge) = badge {
                    line.push(line_text(badge, 10.0, muted_color()));
                }
                Button::with_child(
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
                        .padding(EdgeInsets::symmetric(8.0, 0.0))
                        .alignment(Alignment::CENTER_LEFT)
                        .background(if index == marked {
                            crate::theme::rgba(244, 244, 245, 255)
                        } else {
                            Color::TRANSPARENT
                        }),
                )
                // Git keeps a branch in one folder at a time.
                .enabled(!blocked)
                .on_click(move || pick(&picked))
                .into()
            })
            .collect();
        let list: Widget = if rows.is_empty() {
            Container::new()
                .height(ROW)
                .alignment(Alignment::CENTER)
                .child(line_text("No refs found.", 12.0, muted_color()))
                .into()
        } else {
            Column::new(rows)
                .main_axis_size(MainAxisSize::Min)
                .cross_axis_alignment(CrossAxisAlignment::Stretch)
                .into()
        };
        let search = Container::new()
            .height(SEARCH - 1.0)
            .padding(EdgeInsets::symmetric(12.0, 0.0))
            .alignment(Alignment::CENTER_LEFT)
            .child(
                EditableText::new(self.query.clone())
                    .focus_node(self.focus.clone())
                    .placeholder("Search refs...")
                    .content_padding(EdgeInsets::ZERO)
                    .style(
                        typography::interface()
                            .font_size(13.0)
                            .line_height_absolute(18.0)
                            .color(ink_color()),
                    ),
            );
        let body = Column::new([
            Widget::from(search),
            Container::new().height(1.0).color(rule_color()).into(),
            Expanded::new(
                Container::new()
                    .padding(EdgeInsets::all(4.0))
                    .child(SingleChildScrollView::new(list)),
            )
            .into(),
        ])
        .cross_axis_alignment(CrossAxisAlignment::Stretch);
        let mark = self.marked.clone();
        KeyboardListener::new(body)
            .include_semantics(false)
            .on_key(move |event| {
                if !event.state.is_down() || event.is_composing || choices.is_empty() {
                    return false;
                }
                let last = choices.len() - 1;
                match event.code {
                    Code::ArrowDown => mark.set(if marked == last { 0 } else { marked + 1 }),
                    Code::ArrowUp => mark.set(if marked == 0 { last } else { marked - 1 }),
                    Code::Enter => {
                        if let Some(choice) = choices.get(marked)
                            && !matches!(choice, BranchChoice::Existing(b) if b.elsewhere.is_some())
                        {
                            pick(choice);
                        }
                        true
                    }
                    _ => return false,
                };
                true
            })
            .into()
    }
}

/// Matching branches, then an offer to create one with the typed name.
fn choices(branches: &[Branch], typed: &str) -> Vec<BranchChoice> {
    let query = typed.to_lowercase();
    let mut found: Vec<_> = branches
        .iter()
        .filter(|branch| branch.name.to_lowercase().contains(&query))
        .cloned()
        .map(BranchChoice::Existing)
        .collect();
    if !typed.is_empty() && !branches.iter().any(|branch| branch.name == typed) {
        found.push(BranchChoice::New(typed.to_owned()));
    }
    found
}

fn line_text(text: &str, size: f32, color: Color) -> Widget {
    Text::new(text)
        .style(
            typography::interface()
                .font_size(size)
                .line_height_absolute(size + 5.0)
                .color(color),
        )
        .max_lines(Some(1))
        .overflow(TextOverflow::Ellipsis)
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typing_filters_and_offers_a_new_branch() {
        let branch = |name: &str| Branch {
            name: name.into(),
            remote: None,
            current: false,
            default: false,
            elsewhere: None,
        };
        let all = [branch("main"), branch("Feature/login")];
        let names = |typed: &str| {
            choices(&all, typed)
                .into_iter()
                .map(|choice| match choice {
                    BranchChoice::Existing(branch) => branch.name,
                    BranchChoice::New(name) => format!("+{name}"),
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(names(""), ["main", "Feature/login"]);
        assert_eq!(names("login"), ["Feature/login", "+login"]);
        assert_eq!(names("main"), ["main"]);
        assert_eq!(names("new-one"), ["+new-one"]);
    }
}
