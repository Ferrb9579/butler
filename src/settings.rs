//! Preferences kept in one readable file. Older settings keep their own
//! files. Unknown fields are preserved, so an older Butler does not erase
//! what a newer one has saved.

use crate::{
    agent::{TurnOptions, catalog::ExtraModel},
    places::Clock,
    profile::Provider,
    project_actions::ProjectAction,
    review_patch::DiffLayout,
    saved_views::{IssueFilters, PullRequestFilters, SavedView},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs::File,
    io::{self, Read},
    path::{Path, PathBuf},
};

pub(crate) const FILE: &str = "settings.json";
const LIMIT: u64 = 1024 * 1024;

/// A setting that is one of a few named values.
pub trait Choice: Copy + Default + PartialEq + 'static {
    const ALL: &'static [Self];
    fn label(self) -> &'static str;
}

macro_rules! choice {
    ($(#[$docs:meta])* $name:ident { $($(#[$attribute:meta])* $value:ident => $label:expr),+ $(,)? }) => {
        $(#[$docs])*
        #[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
        #[serde(rename_all = "kebab-case")]
        pub enum $name {
            $($(#[$attribute])* $value),+
        }

        impl Choice for $name {
            const ALL: &'static [Self] = &[$(Self::$value),+];

            fn label(self) -> &'static str {
                match self {
                    $(Self::$value => $label),+
                }
            }
        }
    };
}

choice!(ColorScheme {
    #[default]
    System => "System",
    Light => "Light",
    Dark => "Dark",
});

choice!(ChatWidth {
    #[default]
    Comfortable => "Comfortable",
    Wide => "Wide",
    Full => "Full",
});

impl ChatWidth {
    /// The widest that messages and the composer grow (--chat-content-max-width).
    pub fn limit(self) -> f32 {
        match self {
            Self::Comfortable => 736.0,
            Self::Wide => 1152.0,
            Self::Full => f32::INFINITY,
        }
    }
}

const MODIFIED_MULTILINE: &str = if cfg!(target_os = "macos") {
    "⌘ + Enter for multiline prompts"
} else {
    "Ctrl + Enter for multiline prompts"
};
const MODIFIED: &str = if cfg!(target_os = "macos") {
    "⌘ + Enter always"
} else {
    "Ctrl + Enter always"
};

choice!(
    /// Which key sends a message; the others add a line.
    SendShortcut {
        #[default]
        Enter => "Enter",
        ModEnterMultiline => MODIFIED_MULTILINE,
        ModEnter => MODIFIED,
    }
);

impl SendShortcut {
    /// Whether Enter alone adds a line to this message instead of sending it.
    pub fn needs_command(self, text: &str) -> bool {
        match self {
            Self::Enter => false,
            Self::ModEnterMultiline => text.contains('\n'),
            Self::ModEnter => true,
        }
    }
}

choice!(
    /// What a message does while the agent works.
    FollowUpBehavior {
        Queue => "Queue",
        #[default]
        Steer => "Steer",
    }
);

choice!(ToolCallVisibility {
    #[default]
    ShowAll => "Show all",
    HideSuccessful => "Hide successful",
    HideAll => "Hide all",
    Zen => "Zen",
});

choice!(
    /// "System" follows the usual clock of the computer's language.
    TimeFormat {
        #[default]
        System => "System default",
        Hours12 => "12-hour",
        Hours24 => "24-hour",
    }
);

impl TimeFormat {
    pub fn clock(self) -> Clock {
        match self {
            Self::Hours12 => Clock::Hours12,
            Self::Hours24 => Clock::Hours24,
            Self::System => locale_clock(
                ["LC_ALL", "LC_TIME", "LANG"]
                    .iter()
                    .filter_map(|name| std::env::var(name).ok())
                    .find(|value| !value.is_empty())
                    .as_deref(),
            ),
        }
    }
}

/// Only a few countries write 9:12 PM. Without a language, so does T3 Code.
fn locale_clock(locale: Option<&str>) -> Clock {
    const TWELVE: [&str; 13] = [
        "US", "CA", "AU", "NZ", "PH", "IN", "PK", "BD", "EG", "SA", "CO", "MY", "KR",
    ];
    let country = locale
        .and_then(|locale| locale.split(['.', '@']).next())
        .and_then(|locale| locale.split_once('_'));
    match country {
        Some((_, country)) if !TWELVE.contains(&country) => Clock::Hours24,
        _ => Clock::Hours12,
    }
}

choice!(
    /// How long a thread may rest before it settles itself.
    AutoSettle {
        Never => "Never",
        Day => "After 1 day",
        Days3 => "After 3 days",
        #[default]
        Days7 => "After 7 days",
        Days14 => "After 14 days",
        Days30 => "After 30 days",
        Days90 => "After 90 days",
    }
);

impl AutoSettle {
    pub fn millis(self) -> Option<u64> {
        let days = match self {
            Self::Never => return None,
            Self::Day => 1,
            Self::Days3 => 3,
            Self::Days7 => 7,
            Self::Days14 => 14,
            Self::Days30 => 30,
            Self::Days90 => 90,
        };
        Some(days * 86_400_000)
    }
}

choice!(
    /// What commit messages and pull request texts follow.
    WritingStyle {
        #[default]
        Repository => "Repository conventions",
        Conventional => "Conventional Commits",
        Custom => "Custom instructions",
    }
);

choice!(NotificationMode {
    #[default]
    Off => "Off",
    Notifications => "Notifications",
});

choice!(
    /// Where a new thread of a Git project works.
    ThreadPlace {
        #[default]
        Checkout => "Current checkout",
        Worktree => "New worktree",
    }
);

impl Choice for DiffLayout {
    const ALL: &'static [Self] = &[Self::Stacked, Self::Split];
    fn label(self) -> &'static str {
        match self {
            Self::Stacked => "Stacked",
            Self::Split => "Split",
        }
    }
}

choice!(
    /// Whether the files of a diff start open.
    DiffFiles {
        #[default]
        Collapsed => "Collapsed",
        Expanded => "Expanded",
    }
);

choice!(DiffColors {
    #[default]
    RedGreen => "Red & green",
    BlueOrange => "Blue & orange",
});

fn yes() -> bool {
    true
}

/// Listed first in the model picker.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct FavoriteModel {
    pub provider: Provider,
    pub id: String,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    pub color_scheme: ColorScheme,
    /// Theme ids. Empty is the standard look.
    pub light_theme: String,
    pub dark_theme: String,
    /// Font names. Empty is the font that Butler comes with.
    pub interface_font: String,
    pub interface_font_size: u8,
    pub prompt_font: String,
    pub code_font: String,
    pub code_font_size: u8,
    /// Empty is the code font.
    pub terminal_font: String,
    pub terminal_font_size: u8,
    /// Percent, from 50 to 200.
    pub contrast: u8,
    /// Prices that the user gave a model, by its id.
    pub model_prices: BTreeMap<String, crate::usage_prices::OwnPrice>,
    pub usage_metric: crate::usage::Metric,
    pub usage_period: crate::usage::Period,
    /// Providers that the Usage page leaves out.
    pub usage_hidden: Vec<Provider>,
    pub pull_request_views: Vec<SavedView<PullRequestFilters>>,
    pub issue_views: Vec<SavedView<IssueFilters>>,
    pub prompt_font_size: u8,
    pub chat_width: ChatWidth,
    /// Long lines in code blocks wrap instead of scrolling.
    #[serde(default = "yes")]
    pub word_wrap: bool,
    pub send_shortcut: SendShortcut,
    #[serde(default = "yes")]
    pub show_skills_in_slash_menu: bool,
    pub follow_up_behavior: FollowUpBehavior,
    pub tool_call_visibility: ToolCallVisibility,
    pub notification_mode: NotificationMode,
    pub time_format: TimeFormat,
    pub auto_settle: AutoSettle,
    /// Settle a thread when the pull request of its worktree is merged.
    pub settle_on_merge: bool,
    pub confirm_archive: bool,
    pub confirm_delete: bool,
    #[serde(default = "yes")]
    pub keep_awake: bool,
    pub writing_style: WritingStyle,
    pub writing_instructions: String,
    pub diff_layout: DiffLayout,
    #[serde(default = "yes")]
    pub hide_whitespace_changes: bool,
    pub diff_files: DiffFiles,
    pub diff_colors: DiffColors,
    pub new_thread_place: ThreadPlace,
    /// Holds new worktrees. Empty means a folder beside Butler's own data.
    pub worktree_location: String,
    #[serde(default = "yes")]
    pub worktrees_from_remote: bool,
    pub branch_prefix: String,
    pub delete_unused_worktrees: bool,
    /// The model and access controls last used, for new threads.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub composer: Option<TurnOptions>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub favorite_models: Vec<FavoriteModel>,
    /// Models that an installed agent reported, for the next start.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub reported_models: Vec<ExtraModel>,
    /// Model ids that the user typed.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub custom_models: BTreeMap<Provider, Vec<String>>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub provider_binaries: BTreeMap<Provider, PathBuf>,
    /// By project folder.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub project_actions: BTreeMap<PathBuf, Vec<ProjectAction>>,
    #[serde(flatten)]
    unknown: BTreeMap<String, serde_json::Value>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            color_scheme: ColorScheme::default(),
            light_theme: String::new(),
            dark_theme: String::new(),
            interface_font: String::new(),
            interface_font_size: 16,
            prompt_font: String::new(),
            code_font: String::new(),
            code_font_size: 13,
            terminal_font: String::new(),
            terminal_font_size: 12,
            contrast: 100,
            model_prices: BTreeMap::new(),
            usage_metric: crate::usage::Metric::default(),
            usage_period: crate::usage::Period::default(),
            usage_hidden: Vec::new(),
            pull_request_views: Vec::new(),
            issue_views: Vec::new(),
            prompt_font_size: 14,
            chat_width: ChatWidth::default(),
            word_wrap: true,
            send_shortcut: SendShortcut::default(),
            show_skills_in_slash_menu: true,
            follow_up_behavior: FollowUpBehavior::default(),
            tool_call_visibility: ToolCallVisibility::default(),
            notification_mode: NotificationMode::default(),
            time_format: TimeFormat::default(),
            auto_settle: AutoSettle::default(),
            settle_on_merge: true,
            confirm_archive: false,
            confirm_delete: true,
            keep_awake: true,
            writing_style: WritingStyle::default(),
            writing_instructions: String::new(),
            diff_layout: DiffLayout::default(),
            hide_whitespace_changes: true,
            diff_files: DiffFiles::default(),
            diff_colors: DiffColors::default(),
            new_thread_place: ThreadPlace::default(),
            worktree_location: String::new(),
            worktrees_from_remote: true,
            branch_prefix: "butler".into(),
            delete_unused_worktrees: false,
            composer: None,
            favorite_models: Vec::new(),
            reported_models: Vec::new(),
            custom_models: BTreeMap::new(),
            provider_binaries: BTreeMap::new(),
            project_actions: BTreeMap::new(),
            unknown: BTreeMap::new(),
        }
    }
}

pub(crate) fn load(profile: &Path) -> io::Result<Settings> {
    let file = match File::open(profile.join(FILE)) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Settings::default()),
        Err(error) => return Err(error),
    };
    let mut data = Vec::new();
    file.take(LIMIT + 1).read_to_end(&mut data)?;
    if data.len() as u64 > LIMIT {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "The settings file is too large.",
        ));
    }
    serde_json::from_slice(&data).map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::RealPath;
    use crate::profile::Profile;
    use std::fs;

    #[test]
    fn the_system_clock_follows_the_country() {
        for (locale, clock) in [
            (None, Clock::Hours12),
            (Some("C.UTF-8"), Clock::Hours12),
            (Some("en_US.UTF-8"), Clock::Hours12),
            (Some("en_IN"), Clock::Hours12),
            (Some("de_DE.UTF-8@euro"), Clock::Hours24),
        ] {
            assert_eq!(locale_clock(locale), clock, "{locale:?}");
        }
    }

    #[test]
    fn edits_keep_other_fields_and_a_damaged_file_is_not_replaced() {
        let folder = std::env::temp_dir()
            .real_path()
            .unwrap()
            .join(format!("butler-settings-{}", uuid::Uuid::new_v4()));
        let profile = Profile::new(&folder);
        assert_eq!(profile.settings().unwrap(), Settings::default());
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join(FILE), r#"{"fromTheFuture":{"a":1}}"#).unwrap();
        profile
            .update_settings(|settings| {
                settings
                    .provider_binaries
                    .insert(Provider::Codex, "/opt/codex".into());
            })
            .unwrap();
        let text = fs::read_to_string(folder.join(FILE)).unwrap();
        assert!(text.contains("fromTheFuture") && text.contains("/opt/codex"));
        assert!(
            profile.settings().unwrap().word_wrap,
            "a missing value is its default"
        );
        fs::write(folder.join(FILE), "{").unwrap();
        assert!(
            profile
                .update_settings(|settings| settings.composer = None)
                .is_err()
        );
        assert_eq!(fs::read_to_string(folder.join(FILE)).unwrap(), "{");
        fs::remove_dir_all(folder).unwrap();
    }
}
