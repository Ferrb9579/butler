//! The local General → Confirmations preference for terminal closure.
use crate::{
    settings_icons::icon,
    typography,
    ui::{Button, ButtonStyle, ButtonVariant},
};
use butler::profile::Profile;
use incular::prelude::*;

fn ink_color() -> Color {
    crate::theme::rgba(24, 24, 27, 255)
}
fn muted_color() -> Color {
    crate::theme::rgba(113, 113, 122, 255)
}

#[derive(Clone)]
pub struct Preference {
    profile: Option<Profile>,
    enabled: Signal<bool>,
    error: Signal<Option<String>>,
}

impl Preference {
    pub fn new(profile: Option<Profile>) -> Self {
        let stored = profile
            .as_ref()
            .map(Profile::confirm_terminal_close)
            .transpose();
        let (enabled, error) = match stored {
            Ok(value) => (value.unwrap_or(true), None),
            Err(error) => (
                true,
                Some(format!(
                    "Could not read the terminal close preference: {error}"
                )),
            ),
        };
        Self {
            profile,
            enabled: Signal::new(enabled),
            error: Signal::new(error),
        }
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub fn requires_confirm(&self) -> bool {
        self.enabled.get_untracked()
    }

    fn set(&self, enabled: bool) {
        let Some(profile) = &self.profile else { return };
        match profile.save_confirm_terminal_close(enabled) {
            Ok(()) => {
                self.enabled.set(enabled);
                self.error.set(None);
            }
            Err(error) => {
                self.error.set(Some(format!(
                    "Could not save the terminal close preference: {error}"
                )));
            }
        }
    }

    pub fn section(&self, compact: bool) -> Widget {
        let inset = if compact { 12.0 } else { 16.0 };
        let checked = self.enabled.get();
        let title = Container::new()
            .height(28.0)
            .padding(EdgeInsets::symmetric(inset, 0.0))
            .alignment(Alignment::CENTER_LEFT)
            .child(text(
                "Confirmations",
                16.0,
                24.0,
                FontWeight::W600,
                ink_color(),
            ));
        let mut header = vec![text(
            "Terminal close confirmation",
            14.0,
            20.0,
            FontWeight::W500,
            ink_color(),
        )];
        if !checked && self.profile.is_some() {
            let reset = self.clone();
            header.push(
                Button::with_child(
                    "Reset terminal close confirmation to default",
                    icon("undo-2", 12.0, muted_color()),
                )
                .style(
                    ButtonStyle::new()
                        .variant(ButtonVariant::Ghost)
                        .fixed_size(Size::new(20.0, 20.0))
                        .padding(EdgeInsets::ZERO),
                )
                .on_click(move || reset.set(true))
                .into(),
            );
        }
        let copy = Column::new([
            Row::new(header)
                .spacing(6.0)
                .cross_axis_alignment(CrossAxisAlignment::Center)
                .into(),
            text(
                "Ask before closing terminals and stopping their running processes.",
                12.0,
                18.0,
                FontWeight::W400,
                muted_color(),
            ),
        ])
        .spacing(4.0)
        .main_axis_size(MainAxisSize::Min)
        .cross_axis_alignment(CrossAxisAlignment::Start);
        let choice = self.clone();
        let switch = crate::provider_settings::settings_switch(
            "Confirm terminal closing".to_owned(),
            checked,
            compact,
            self.profile.is_some(),
            move || choice.set(!checked),
        );
        let row = LayoutBuilder::new(move |_, constraints| {
            if constraints.max_width() >= 512.0 {
                Row::new([Widget::from(Expanded::new(copy.clone())), switch.clone()])
                    .spacing(32.0)
                    .cross_axis_alignment(CrossAxisAlignment::Center)
                    .into()
            } else {
                Column::new([copy.clone().into(), switch.clone()])
                    .spacing(12.0)
                    .main_axis_size(MainAxisSize::Min)
                    .cross_axis_alignment(CrossAxisAlignment::Start)
                    .into()
            }
        });
        let mut entries = vec![
            title.into(),
            Container::new()
                .padding(EdgeInsets::symmetric(inset, 12.0))
                .decoration(
                    BoxDecoration::new()
                        .color(crate::theme::rgba(252, 252, 252, 102))
                        .border_radius(BorderRadius::circular(12.0))
                        .border(Border::new(1.0, crate::theme::rgba(228, 228, 231, 153))),
                )
                .child(row)
                .into(),
        ];
        if let Some(error) = self.error.get() {
            entries.push(text(
                &error,
                12.0,
                18.0,
                FontWeight::W500,
                crate::theme::rgba(193, 0, 7, 255),
            ));
        }
        Column::new(entries)
            .spacing(10.0)
            .main_axis_size(MainAxisSize::Min)
            .cross_axis_alignment(CrossAxisAlignment::Stretch)
            .into()
    }
}

fn text(copy: &str, size: f32, line: f32, weight: FontWeight, paint: Color) -> Widget {
    Text::new(copy)
        .style(
            typography::interface()
                .font_size(size)
                .line_height_absolute(line)
                .font_weight(weight)
                .color(paint),
        )
        .into()
}
