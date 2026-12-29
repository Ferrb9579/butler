//! Whether a new thread works in the project's checkout or in a worktree of
//! its own, and making that worktree before the first message goes out.
//! Pinned T3 BranchToolbar.tsx and BranchToolbar.logic.ts.

use crate::{
    empty_workspace::{ink_color, muted_color},
    git_controls::GitControls,
    popover,
    preferences::Preferences,
    settings_icons::icon,
    typography,
    ui::{Button, ButtonStyle, ButtonVariant},
};
use butler::{
    settings::{Choice as _, ThreadPlace},
    threads::ThreadStore,
    worktrees::{self, NewWorktree, Worktree},
};
use incular::{prelude::*, runtime::BuildContext, widgets::MenuController};
use std::{
    cell::RefCell,
    path::{Path, PathBuf},
    rc::Rc,
};

type Done = Rc<dyn Fn(Result<Worktree, String>)>;
type Job = (PathBuf, NewWorktree, Done);

#[derive(Clone)]
pub struct WorktreeChoice {
    controls: GitControls,
    preferences: Preferences,
    state: Option<PathBuf>,
    /// Picked for the next thread of one project; the setting otherwise.
    place: Signal<Option<(PathBuf, ThreadPlace)>>,
    base: Signal<Option<(PathBuf, String)>>,
    /// The worktree of an earlier thread, picked for the next one.
    reused: Signal<Option<(PathBuf, Worktree)>>,
    /// What the open menu offers to reuse.
    offered: Signal<Option<Worktree>>,
    making: Signal<bool>,
    waiting: Rc<RefCell<Option<Job>>>,
    menu: MenuController,
}

impl WorktreeChoice {
    pub fn new(controls: GitControls, preferences: Preferences, state: Option<PathBuf>) -> Self {
        Self {
            controls,
            preferences,
            state,
            place: Signal::new(None),
            base: Signal::new(None),
            reused: Signal::new(None),
            offered: Signal::new(None),
            making: Signal::new(false),
            waiting: Rc::default(),
            menu: MenuController::new(),
        }
    }

    pub fn wanted(&self, root: &Path) -> bool {
        if self.reused(root).is_some() {
            return true;
        }
        let place = match self.place.get() {
            Some((picked, place)) if picked == root => place,
            _ => self.preferences.get().new_thread_place,
        };
        place == ThreadPlace::Worktree && self.state.is_some() && root.join(".git").exists()
    }

    pub fn reused(&self, root: &Path) -> Option<Worktree> {
        match self.reused.get() {
            Some((picked, tree)) if picked == root => Some(tree),
            _ => None,
        }
    }

    fn previous(&self, root: &Path) -> Option<Worktree> {
        let store = ThreadStore::new(self.state.as_ref()?);
        let path = match store.latest_worktree(root) {
            Ok(path) => path?,
            Err(error) => {
                eprintln!("Butler: could not look for the previous worktree: {error}");
                return None;
            }
        };
        let branch = self.controls.runner(&path).ok()?.current_branch();
        Some(Worktree {
            path,
            branch: branch.unwrap_or_default(),
        })
    }

    /// False when no thread of the project has a worktree.
    pub fn reuse_previous(&self, root: &Path) -> bool {
        let previous = (!self.making()).then(|| self.previous(root)).flatten();
        let found = previous.is_some();
        if let Some(tree) = previous {
            self.reused.set(Some((root.to_owned(), tree)));
        }
        found
    }

    /// A worktree is being made for a message that was sent.
    pub fn making(&self) -> bool {
        self.making.get()
    }

    /// The picked base branch, or the current one.
    pub fn base(&self, root: &Path, current: Option<&str>) -> String {
        match self.base.get() {
            Some((picked, base)) if picked == root => base,
            _ => current.unwrap_or("HEAD").into(),
        }
    }

    pub fn set_base(&self, root: &Path, base: &str) {
        self.base.set(Some((root.to_owned(), base.to_owned())));
    }

    pub fn from_remote(&self) -> bool {
        self.preferences.get().worktrees_from_remote
    }

    pub fn start(&self, root: PathBuf, done: Done) {
        if let Some(tree) = self.reused(&root) {
            done(Ok(tree));
            self.reused.set(None);
            return;
        }
        let Some(state) = &self.state else { return };
        let settings = self.preferences.get();
        let current = self
            .controls
            .runner(&root)
            .ok()
            .and_then(|runner| runner.current_branch());
        let base = self.base(&root, current.as_deref());
        let new = NewWorktree {
            from_remote: settings.worktrees_from_remote && base != "HEAD",
            base,
            prefix: settings.branch_prefix.clone(),
            home: worktrees::home(&settings.worktree_location, state),
        };
        *self.waiting.borrow_mut() = Some((root, new, done));
        self.making.set(true);
    }

    /// Runs on every build of the window.
    pub fn poll(&self, cx: &BuildContext) {
        self.making.get();
        let Some((root, new, done)) = self.waiting.borrow_mut().take() else {
            return;
        };
        let runner = self.controls.runner(&root);
        let choice = self.clone();
        cx.spawn_blocking(
            move || {
                runner
                    .and_then(|runner| runner.create_worktree(&new))
                    .map_err(|error| error.to_string())
            },
            move |result, _| {
                choice.making.set(false);
                if matches!(&result, Ok(Ok(_))) {
                    // The next thread starts from the defaults again.
                    choice.place.set(None);
                    choice.base.set(None);
                }
                done(result.unwrap_or_else(|_| Err("The worktree was not finished.".into())));
            },
        );
    }

    pub fn toggle(&self, root: &Path) {
        if self.menu.is_open() {
            self.menu.close();
        } else if !self.making() {
            self.offered.set(self.previous(root));
            self.menu.open(None);
        }
    }

    /// "Current checkout" or "New worktree", as a menu.
    pub fn picker(&self, root: &Path) -> Widget {
        let reused = self.reused(root);
        let current = if reused.is_some() {
            None
        } else if self.wanted(root) {
            Some(ThreadPlace::Worktree)
        } else {
            Some(ThreadPlace::Checkout)
        };
        let glyph = |place| match place {
            ThreadPlace::Checkout => "folder",
            ThreadPlace::Worktree => "folder-git-2",
        };
        let label = if self.making() {
            "Setting up worktree..."
        } else {
            current.map_or("Previous worktree", ThreadPlace::label)
        };
        let trigger = Button::with_child(
            format!("Workspace: {label}"),
            Row::new([
                icon(current.map_or("folder-git-2", glyph), 12.0, muted_color()),
                text(label, 12.0, muted_color()),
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
        .enabled(!self.making())
        .on_click({
            let (choice, root) = (self.clone(), root.to_owned());
            move || choice.toggle(&root)
        });
        let (choice, root) = (self.clone(), root.to_owned());
        let offered = self.offered.get();
        popover::panel(
            &self.menu,
            if offered.is_some() {
                Size::new(260.0, 94.0)
            } else {
                Size::new(200.0, 66.0)
            },
            trigger.into(),
            move || {
                let row = |glyph: &str, label: String, picked: bool, press: Rc<dyn Fn()>| {
                    let mut line = vec![
                        icon(glyph, 14.0, muted_color()),
                        Expanded::new(text(&label, 13.0, ink_color())).into(),
                    ];
                    if picked {
                        line.push(icon("check", 14.0, ink_color()));
                    }
                    let menu = choice.menu.clone();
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
                            .background(Color::TRANSPARENT)
                            .height(28.0)
                            .padding(EdgeInsets::symmetric(8.0, 0.0)),
                    )
                    .on_click(move || {
                        menu.close();
                        press();
                    })
                    .into()
                };
                let mut rows = Vec::<Widget>::new();
                for &place in ThreadPlace::ALL {
                    let (choice, root) = (choice.clone(), root.clone());
                    let press = Rc::new(move || {
                        choice.reused.set(None);
                        choice.place.set(Some((root.clone(), place)));
                    });
                    let picked = Some(place) == current;
                    rows.push(row(glyph(place), place.label().into(), picked, press));
                }
                if let Some(tree) = &offered {
                    let label = if tree.branch.is_empty() {
                        "Previous worktree".into()
                    } else {
                        format!("Previous worktree ({})", tree.branch)
                    };
                    let picked = reused.as_ref() == Some(tree);
                    let (choice, root, tree) = (choice.clone(), root.clone(), tree.clone());
                    let press = Rc::new(move || {
                        choice.reused.set(Some((root.clone(), tree.clone())));
                    });
                    rows.push(row("folder-git-2", label, picked, press));
                }
                Container::new()
                    .padding(EdgeInsets::all(4.0))
                    .child(Column::new(rows).cross_axis_alignment(CrossAxisAlignment::Stretch))
                    .into()
            },
        )
    }
}

fn text(words: &str, size: f32, color: Color) -> Widget {
    Text::new(words)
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
