//! Color themes in T3 Code's own theme files: the ones it comes with, and any
//! that the user adds. Reference: themePalettes.ts and themePalette.ts.

use crate::theme_maker;
use serde::{Deserialize, Deserializer, Serialize, de::Error as _};
use std::{
    collections::BTreeMap,
    fs, io,
    path::{Path, PathBuf},
    sync::LazyLock,
};
use thiserror::Error;

const LARGEST_FILE: u64 = 256 * 1024;
const FOLDER: &str = "themes";
/// What an empty choice stands for.
pub const STANDARD: &str = "t3-code";

static BUILT_IN: LazyLock<Vec<Theme>> = LazyLock::new(|| {
    let files: Vec<File> = serde_json::from_str(include_str!("../assets/themes.json"))
        .expect("the bundled themes are valid");
    let first = files.first().expect("the standard theme comes first");
    let dark = first.variants.dark.as_ref().expect("in both schemes");
    // What the others leave out is taken from here.
    let standard = [first.colors.complete(), dark.complete()];
    files.into_iter().map(|file| file.over(&standard)).collect()
});

/// The standard look, light and dark.
pub(crate) fn standard() -> [Colors; 2] {
    let colors = |dark| BUILT_IN[0].colors(dark).cloned();
    [false, true].map(|dark| colors(dark).expect("in both schemes"))
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Rgb(pub [u8; 3]);

impl<'de> Deserialize<'de> for Rgb {
    fn deserialize<D: Deserializer<'de>>(input: D) -> Result<Self, D::Error> {
        let text = String::deserialize(input)?;
        let color = csscolorparser::parse(&text)
            .map_err(|_| D::Error::custom(format!("“{text}” is not a color")))?;
        let [red, green, blue, _] = color.to_rgba8();
        Ok(Self([red, green, blue]))
    }
}

impl std::fmt::Display for Rgb {
    fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let [red, green, blue] = self.0;
        write!(to, "#{red:02x}{green:02x}{blue:02x}")
    }
}

/// "text_muted" as "textMuted".
fn spelled(role: &str) -> String {
    let mut words = role.split('_');
    let first = words.next().unwrap_or_default().to_owned();
    words.fold(first, |name, word| {
        name + &word[..1].to_uppercase() + &word[1..]
    })
}

macro_rules! roles {
    ($($role:ident),* $(,)?) => {
        /// The roles of a theme that Butler paints with.
        #[derive(Clone, Debug, Eq, PartialEq)]
        pub struct Colors { $(pub $role: Rgb),* }

        /// A file may leave any of them out, and may name others.
        #[derive(Clone, Debug, Default, Deserialize)]
        #[serde(default, rename_all = "camelCase")]
        struct Named { $($role: Option<Rgb>),* }

        impl Colors {
            /// As a theme file spells them.
            pub(crate) fn named(&self) -> BTreeMap<String, String> {
                BTreeMap::from([$((spelled(stringify!($role)), self.$role.to_string())),*])
            }
        }

        impl Named {
            fn over(&self, standard: &Colors) -> Colors {
                Colors { $($role: self.$role.unwrap_or(standard.$role)),* }
            }

            fn complete(&self) -> Colors {
                Colors { $($role: self.$role.expect("a bundled color")),* }
            }
        }
    };
}

roles!(
    canvas,
    surface,
    sidebar,
    text,
    text_muted,
    placeholder,
    border,
    input,
    accent,
    accent_surface,
    message_surface,
    message_action_hover,
    terminal_background,
    terminal_foreground,
    terminal_cursor,
);

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Appearance {
    Light,
    Dark,
}

#[derive(Default, Deserialize)]
struct Variants {
    light: Option<Named>,
    dark: Option<Named>,
}

#[derive(Deserialize)]
struct File {
    version: u32,
    id: Option<String>,
    name: String,
    appearance: Appearance,
    #[serde(default)]
    colors: Named,
    #[serde(default)]
    variants: Variants,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Theme {
    pub id: String,
    pub name: String,
    light: Option<Colors>,
    dark: Option<Colors>,
}

impl Theme {
    pub fn colors(&self, dark: bool) -> Option<&Colors> {
        if dark {
            self.dark.as_ref()
        } else {
            self.light.as_ref()
        }
    }
}

impl File {
    fn over(self, [light, dark]: &[Colors; 2]) -> Theme {
        let id = self.id.unwrap_or_else(|| id_of(&self.name));
        let own = |of: Appearance| (self.appearance == of).then_some(&self.colors);
        Theme {
            id,
            light: own(Appearance::Light)
                .or(self.variants.light.as_ref())
                .map(|named| named.over(light)),
            dark: own(Appearance::Dark)
                .or(self.variants.dark.as_ref())
                .map(|named| named.over(dark)),
            name: self.name,
        }
    }
}

#[derive(Debug, Error)]
pub enum BadTheme {
    #[error("Could not read the theme file: {0}")]
    Read(#[from] io::Error),
    #[error("This is not a T3 Code or VS Code theme file: {0}")]
    Format(#[from] serde_json::Error),
    #[error("This theme file has version {0}, and Butler reads version 1.")]
    Version(u32),
    #[error("“{0}” is not a color. Type one like #1b4ed8.")]
    Color(String),
    #[error("This VS Code theme has no \"editor.background\" color to start from.")]
    NoBackground,
    #[error("Themes need a name of 48 characters or fewer.")]
    Name,
    #[error("Theme ids hold only lowercase letters, numbers and hyphens.")]
    Id,
    #[error("“{0}” is the name of a theme that comes with Butler.")]
    Taken(String),
}

fn id_of(name: &str) -> String {
    let dashed: String = name
        .to_lowercase()
        .chars()
        .map(|letter| {
            if letter.is_ascii_alphanumeric() {
                letter
            } else {
                '-'
            }
        })
        .collect();
    let words = dashed.split('-').filter(|word| !word.is_empty());
    words.collect::<Vec<_>>().join("-")
}

fn read(text: &str) -> Result<Theme, BadTheme> {
    let file: File = serde_json::from_str(text)?;
    if file.version != 1 {
        return Err(BadTheme::Version(file.version));
    }
    if file.name.trim().is_empty() || file.name.chars().count() > 48 {
        return Err(BadTheme::Name);
    }
    let theme = file.over(&standard());
    let plain =
        |letter: char| letter.is_ascii_lowercase() || letter.is_ascii_digit() || letter == '-';
    if theme.id.is_empty() || theme.id.len() > 64 || !theme.id.chars().all(plain) {
        return Err(BadTheme::Id);
    }
    if BUILT_IN.iter().any(|known| known.id == theme.id) {
        return Err(BadTheme::Taken(theme.name));
    }
    Ok(theme)
}

/// Every theme to choose from, by id, the standard one first.
#[derive(Clone, Debug)]
pub struct Library {
    folder: Option<PathBuf>,
    added: BTreeMap<String, Theme>,
}

impl Library {
    /// `state` is Butler's own folder. A file there that is no theme is left
    /// alone and not listed.
    pub fn open(state: Option<&Path>) -> Self {
        let folder = state.map(|state| state.join(FOLDER));
        let files = folder.as_ref().and_then(|folder| fs::read_dir(folder).ok());
        let added = files
            .into_iter()
            .flatten()
            .filter_map(|entry| Some(load(&entry.ok()?.path()).ok()?.0))
            .map(|theme| (theme.id.clone(), theme))
            .collect();
        Self { folder, added }
    }

    pub fn all(&self) -> impl Iterator<Item = &Theme> {
        BUILT_IN.iter().chain(self.added.values())
    }

    /// The colors to paint with, or none for the standard look.
    pub fn colors(&self, id: &str, dark: bool) -> Option<&Colors> {
        if id.is_empty() || id == STANDARD {
            return None;
        }
        self.all().find(|theme| theme.id == id)?.colors(dark)
    }

    /// Keep a copy of a theme file. One with the same id is replaced.
    pub fn add(&mut self, path: &Path) -> Result<Theme, BadTheme> {
        let (theme, text) = load(path)?;
        self.keep(theme, &text)
    }

    /// Make a theme of two colors, and keep it.
    pub fn make(&mut self, name: &str, background: &str, accent: &str) -> Result<Theme, BadTheme> {
        let text = theme_maker::made(name, background, accent)?;
        self.keep(read(&text)?, &text)
    }

    fn keep(&mut self, theme: Theme, text: &str) -> Result<Theme, BadTheme> {
        if let Some(folder) = &self.folder {
            fs::create_dir_all(folder)?;
            let mut file = tempfile::NamedTempFile::new_in(folder)?;
            io::Write::write_all(&mut file, text.as_bytes())?;
            file.persist(folder.join(format!("{}.json", theme.id)))
                .map_err(|error| error.error)?;
        }
        self.added.insert(theme.id.clone(), theme.clone());
        Ok(theme)
    }
}

fn load(path: &Path) -> Result<(Theme, String), BadTheme> {
    let facts = fs::metadata(path)?;
    if !facts.is_file() || facts.len() > LARGEST_FILE {
        return Err(io::Error::other("it is not a file of a usual size").into());
    }
    let text = fs::read_to_string(path)?;
    // VS Code's have comments and commas that plain JSON does not know.
    if let Ok(theme) = json5::from_str::<serde_json::Value>(&text)
        && theme_maker::is_vscode(&theme)
    {
        let text = theme_maker::from_vscode(&theme)?.to_string();
        return Ok((read(&text)?, text));
    }
    Ok((read(&text)?, text))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bundled_themes_have_both_schemes() {
        let names: Vec<_> = BUILT_IN.iter().map(|theme| theme.name.as_str()).collect();
        assert_eq!(
            names,
            ["T3 Code", "T3 Chat", "Grove", "Ocean", "Ember", "Iris"]
        );
        for theme in BUILT_IN.iter() {
            assert!(theme.colors(false).is_some() && theme.colors(true).is_some());
        }
        let standard = BUILT_IN[0].colors(false).unwrap();
        assert_eq!(standard.accent, Rgb([27, 78, 216]));
        assert_eq!(standard.canvas, Rgb([252, 252, 252]));
    }

    #[test]
    fn a_theme_file_is_kept_and_found_again() {
        let folder = tempfile::tempdir().unwrap();
        let state = folder.path().join("state");
        let file = folder.path().join("mine.json");
        let text = r##"{"version":1,"name":"My Night","appearance":"dark","colors":{"canvas":"#102030","accent":"oklch(0.7 0.1 200)","unknownRole":"red"}}"##;
        fs::write(&file, text).unwrap();
        let mut library = Library::open(Some(&state));
        assert_eq!(library.add(&file).unwrap().id, "my-night");
        let library = Library::open(Some(&state));
        let colors = library.colors("my-night", true).unwrap();
        assert_eq!(colors.canvas, Rgb([16, 32, 48]));
        assert_eq!(colors.text, BUILT_IN[0].colors(true).unwrap().text);
        assert_eq!(library.colors("my-night", false), None);
        assert_eq!(library.colors("", true), None);
        assert_eq!(library.colors("gone", true), None);
    }

    #[test]
    fn vs_code_themes_and_two_colors_become_theme_files() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("night-color-theme.json");
        fs::write(
            &file,
            "{ // a comment\n\"name\": \"Night\", \"colors\": {\"editor.background\": \"#1a1b26\",},}",
        )
        .unwrap();
        let mut library = Library::open(Some(folder.path()));
        assert_eq!(library.add(&file).unwrap().id, "night");
        library.make("Dusk", "#fffaf0", "#aa3300").unwrap();
        let library = Library::open(Some(folder.path()));
        let night = library.colors("night", true).unwrap();
        assert_eq!(night.canvas, Rgb([0x1a, 0x1b, 0x26]));
        assert_eq!(library.colors("dusk", true), None);
        let dusk = library.colors("dusk", false).unwrap();
        assert_eq!(dusk.accent, Rgb([0xaa, 0x33, 0]));
    }

    #[test]
    fn what_is_wrong_with_a_file_is_said() {
        let said = |text: &str| read(text).unwrap_err().to_string();
        let theme = |more: &str| format!(r#"{{"name":"A","appearance":"light",{more}}}"#);
        assert!(said("nothing").contains("not a T3 Code or VS Code theme"));
        assert!(said(&theme(r#""version":2"#)).contains("version 2"));
        assert!(said(&theme(r#""version":1,"id":"../a""#)).contains("lowercase"));
        assert!(said(&theme(r#""version":1,"id":"ocean""#)).contains("comes with Butler"));
        assert!(said(&theme(r#""version":1,"colors":{"text":"nope"}"#)).contains("“nope”"));
    }
}
