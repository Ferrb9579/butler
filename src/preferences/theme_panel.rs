//! Appearance settings: themes found on Open VSX, and every color of a theme.
//! Pinned T3 ThemeSearchSection.tsx and ThemeEditorPanel.tsx.

use super::*;
use butler::theme_search::{Extension, SearchError, Store};
use incular::runtime::BuildContext;
use serde_json::Value;
use std::collections::BTreeMap;

const SEARCH: &str = "Search VS Code themes";
const COPY_NAME: &str = "Name of the edited theme";

enum Task {
    Search(String),
    Fetch(Extension),
}

#[derive(Clone, Default, PartialEq)]
enum Found {
    #[default]
    Nothing,
    Busy(&'static str),
    Extensions(Rc<[Extension]>),
}

struct Editing {
    theme: String,
    dark: bool,
    name: TextEditingController,
    colors: BTreeMap<String, TextEditingController>,
}

impl PartialEq for Editing {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::eq(self, other)
    }
}

pub(super) struct ThemePanel {
    store: Store,
    words: TextEditingController,
    /// The last search, so leaving the field does not search again.
    asked: RefCell<String>,
    task: RefCell<Option<Task>>,
    found: Signal<Found>,
    editing: Signal<Option<Rc<Editing>>>,
    /// Builds the page again when nothing else has changed.
    revision: Signal<u64>,
    /// What the window is painted with, light or dark.
    dark: std::cell::Cell<bool>,
}

impl ThemePanel {
    pub fn new() -> Self {
        #[cfg(test)]
        let store = TEST_STORE.with_borrow(Clone::clone).unwrap_or_default();
        #[cfg(not(test))]
        let store = Store::default();
        Self {
            store,
            words: TextEditingController::new(),
            asked: RefCell::default(),
            task: RefCell::default(),
            found: Signal::new(Found::default()),
            editing: Signal::new(None),
            revision: Signal::new(0),
            dark: std::cell::Cell::default(),
        }
    }

    pub fn painted(&self, dark: bool) {
        self.dark.set(dark);
    }

    fn again(&self) {
        self.revision
            .update(|revision| *revision = revision.wrapping_add(1));
    }
}

#[cfg(test)]
thread_local! {
    /// Stands in for Open VSX.
    pub(crate) static TEST_STORE: RefCell<Option<Store>> = const { RefCell::new(None) };
}

/// "messageActionHover" as "Message action hover".
fn title(role: &str) -> String {
    let mut words = String::new();
    for letter in role.chars() {
        if words.is_empty() {
            words.extend(letter.to_uppercase());
        } else if letter.is_ascii_uppercase() {
            words.push(' ');
            words.push(letter.to_ascii_lowercase());
        } else {
            words.push(letter);
        }
    }
    words
}

fn outline(label: &str, press: impl Fn() + 'static) -> Widget {
    Button::new(label)
        .style(
            ButtonStyle::new()
                .variant(ButtonVariant::Outline)
                .height(30.0),
        )
        .on_click(press)
        .into()
}

fn stacked(parts: Vec<Widget>) -> Widget {
    Column::new(parts)
        .spacing(6.0)
        .main_axis_size(MainAxisSize::Min)
        .cross_axis_alignment(CrossAxisAlignment::End)
        .into()
}

impl Preferences {
    /// Runs on every build of the window.
    pub fn poll(&self, cx: &BuildContext) {
        self.panel.revision.get();
        let Some(task) = self.panel.task.take() else {
            return;
        };
        let (store, preferences) = (self.panel.store.clone(), self.clone());
        match task {
            Task::Search(words) => {
                let _ = cx.spawn_blocking(
                    move || store.search(&words),
                    move |found, _| match found {
                        Ok(found) => preferences.found(found),
                        Err(_) => {
                            preferences.panel.found.set(Found::Nothing);
                        }
                    },
                );
            }
            Task::Fetch(extension) => {
                let _ = cx.spawn_blocking(
                    move || store.fetch(&extension),
                    move |files, _| match files {
                        Ok(files) => preferences.unpacked(files),
                        Err(_) => {
                            preferences.panel.found.set(Found::Nothing);
                        }
                    },
                );
            }
        }
    }

    fn found(&self, found: Result<Vec<Extension>, SearchError>) {
        let shown = match found {
            Ok(found) => Found::Extensions(found.into()),
            Err(error) => {
                self.panel.asked.borrow_mut().clear();
                self.error.set(Some(error.to_string()));
                Found::Nothing
            }
        };
        self.panel.found.set(shown);
    }

    /// Keeps every theme of an extension, and wears the first that fits.
    fn unpacked(&self, files: Result<Vec<Value>, SearchError>) {
        self.panel.found.set(Found::Nothing);
        let files = match files {
            Ok(files) => files,
            Err(error) => {
                self.error.set(Some(error.to_string()));
                return;
            }
        };
        let mut first = None;
        for file in files {
            let theme = self.themes.borrow_mut().take(&file);
            let fits = |theme: &Theme| theme.colors(self.panel.dark.get()).is_some();
            match (&theme, &first) {
                (Ok(theme), Some(Ok(old))) if fits(theme) && !fits(old) => {}
                (Ok(_), None | Some(Err(_))) | (Err(_), None) => {}
                _ => continue,
            }
            first = Some(theme);
        }
        if let Some(theme) = first
            && self.wear(theme)
        {
            self.panel.words.clear();
            self.panel.asked.borrow_mut().clear();
        }
    }

    fn begin(&self, task: Task, doing: &'static str) {
        self.panel.task.replace(Some(task));
        self.error.set(None);
        self.panel.found.set(Found::Busy(doing));
        self.panel.again();
    }

    pub(super) fn search_themes(&self) -> SettingsRow {
        let search: Rc<dyn Fn()> = {
            let preferences = self.clone();
            Rc::new(move || {
                let words = preferences.panel.words.text().trim().to_owned();
                if words == *preferences.panel.asked.borrow() {
                    return;
                }
                preferences.panel.asked.replace(words.clone());
                if words.is_empty() {
                    preferences.panel.found.set(Found::Nothing);
                } else {
                    preferences.begin(Task::Search(words), "Searching…");
                }
            })
        };
        let mut parts = vec![text_field(&self.panel.words, SEARCH, search)];
        let line = |text: &str, color| {
            Container::new()
                .width(232.0)
                .child(words(text, 12.0, FontWeight::W400, color))
                .into()
        };
        match self.panel.found.get() {
            Found::Nothing => {}
            Found::Busy(doing) => parts.push(line(doing, muted_color())),
            Found::Extensions(found) => {
                if found.is_empty() {
                    parts.push(line("No free theme has these words.", muted_color()));
                }
                for extension in found.iter() {
                    let facts = format!(
                        "{} · {} · {} downloads",
                        extension.namespace, extension.license, extension.downloads
                    );
                    let (preferences, wanted) = (self.clone(), extension.clone());
                    parts.push(line(&extension.title, ink_color()));
                    parts.push(line(&facts, muted_color()));
                    parts.push(outline(&format!("Add {}", extension.title), move || {
                        preferences.begin(Task::Fetch(wanted.clone()), "Adding…");
                    }));
                }
            }
        }
        SettingsRow {
            title: "Find a theme".into(),
            description:
                "Searches Open VSX, the public store of VS Code extensions, when you press Enter."
                    .into(),
            reset: None,
            control: stacked(parts),
        }
    }

    fn edit_theme(&self) {
        let dark = self.panel.dark.get();
        let settings = self.get();
        let id = if dark {
            &settings.dark_theme
        } else {
            &settings.light_theme
        };
        let library = self.themes.borrow();
        let id = if id.is_empty() { themes::STANDARD } else { id };
        let Some(theme) = library.all().find(|theme| theme.id == *id) else {
            return;
        };
        let Some(colors) = theme.colors(dark) else {
            return;
        };
        let field = |text: &str| {
            let input = TextEditingController::new();
            input.set_text(text);
            input
        };
        let name = if library.comes_with_butler(id) {
            format!("My {}", theme.name)
        } else {
            theme.name.clone()
        };
        let named = colors.named().into_iter();
        self.panel.editing.set(Some(Rc::new(Editing {
            theme: id.into(),
            dark,
            name: field(&name),
            colors: named.map(|(role, color)| (role, field(&color))).collect(),
        })));
    }

    pub(super) fn edit_colors(&self) -> SettingsRow {
        let preferences = self.clone();
        self.panel.revision.get();
        let control = match self.panel.editing.get() {
            None => outline("Edit colors", move || preferences.edit_theme()),
            Some(editing) => {
                let mut parts = vec![text_field(&editing.name, COPY_NAME, Rc::new(|| {}))];
                for (role, input) in &editing.colors {
                    let name = title(role);
                    let shown = butler::theme_maker::color(&input.text()).ok();
                    let swatch = Container::new().width(16.0).height(16.0).decoration(
                        BoxDecoration::new()
                            .color(shown.map_or(Color::TRANSPARENT, |color| {
                                let [red, green, blue] = color.0;
                                Color::rgba(red, green, blue, 255)
                            }))
                            .border(Border::new(1.0, rule_color()))
                            .border_radius(BorderRadius::circular(4.0)),
                    );
                    let panel = self.panel.clone();
                    // The swatch follows once the field is left.
                    let commit = Rc::new(move || panel.again());
                    parts.push(
                        Row::new([
                            words(&name, 12.0, FontWeight::W400, muted_color()),
                            swatch.into(),
                            text_field(input, &name, commit),
                        ])
                        .spacing(8.0)
                        .main_axis_size(MainAxisSize::Min)
                        .cross_axis_alignment(CrossAxisAlignment::Center)
                        .into(),
                    );
                }
                let cancel = self.panel.editing.clone();
                parts.push(
                    Row::new([
                        outline("Cancel editing", move || {
                            cancel.set(None);
                        }),
                        outline("Save theme", move || {
                            let colors = editing.colors.iter();
                            let edited = preferences.themes.borrow_mut().edit(
                                &editing.theme,
                                editing.dark,
                                &editing.name.text(),
                                colors
                                    .map(|(role, input)| (role.clone(), input.text()))
                                    .collect(),
                            );
                            if preferences.wear(edited) {
                                preferences.panel.editing.set(None);
                            }
                        }),
                    ])
                    .spacing(8.0)
                    .main_axis_size(MainAxisSize::Min)
                    .into(),
                );
                stacked(parts)
            }
        };
        SettingsRow {
            title: "Edit the colors".into(),
            description: "Each color of the theme that is on now. One that comes with Butler is saved as a copy.".into(),
            reset: None,
            control,
        }
    }
}
