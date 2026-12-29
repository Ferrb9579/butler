//! Local slice of the reference Threads settings page and Add Project base path.
use crate::{
    folder_paste::resolve_pasted_folder_query,
    settings_icons::icon,
    typography,
    ui::{Button, ButtonStyle, ButtonVariant},
};
use butler::profile::Profile;
use incular::{
    gestures::GestureCallbacks,
    prelude::*,
    widgets::{GestureDetector, internal::ExplicitSemantics},
};
use std::{cell::RefCell, rc::Rc};

fn ink_color() -> Color {
    crate::theme::rgba(24, 24, 27, 255)
}
fn muted_color() -> Color {
    crate::theme::rgba(113, 113, 122, 255)
}
fn input_color() -> Color {
    crate::theme::rgba(212, 212, 216, 255)
}
fn page_color() -> Color {
    crate::theme::rgba(252, 252, 252, 255)
}

#[derive(Clone)]
pub struct ProjectBase {
    profile: Option<Profile>,
    value: Signal<String>,
    use_host_folders: Signal<bool>,
    field: TextEditingController,
    draft: Rc<RefCell<String>>,
    at_focus: Rc<RefCell<Option<String>>>,
    error: Signal<Option<String>>,
}

impl ProjectBase {
    pub fn new(profile: Option<Profile>) -> Self {
        let loaded = profile
            .as_ref()
            .map(Profile::add_project_base_directory)
            .transpose();
        let (value, mut error) = match loaded {
            Ok(value) => (value.unwrap_or_default(), None),
            Err(error) => (
                String::new(),
                Some(format!(
                    "Could not read the project base directory: {error}"
                )),
            ),
        };
        let use_host_folders = match profile
            .as_ref()
            .map(Profile::clone_into_host_folders)
            .transpose()
        {
            Ok(value) => value.unwrap_or(false),
            Err(problem) => {
                error = Some(format!("Could not read the clone layout: {problem}"));
                false
            }
        };
        let field = TextEditingController::new();
        field.set_text(value.clone());
        Self {
            profile,
            value: Signal::new(value.clone()),
            use_host_folders: Signal::new(use_host_folders),
            field,
            draft: Rc::new(RefCell::new(value)),
            at_focus: Rc::default(),
            error: Signal::new(error),
        }
    }

    pub fn value(&self) -> String {
        self.value.get()
    }

    pub fn use_host_folders(&self) -> bool {
        self.use_host_folders.get()
    }

    fn set_host_folders(&self, enabled: bool) {
        match self
            .profile
            .as_ref()
            .ok_or_else(|| std::io::Error::other("No local profile."))
            .and_then(|profile| profile.save_clone_into_host_folders(enabled))
        {
            Ok(()) => {
                self.use_host_folders.set(enabled);
                self.error.set(None);
            }
            Err(error) => {
                self.error
                    .set(Some(format!("Could not save the clone layout: {error}")));
            }
        }
    }

    fn update_field(&self, value: &str) {
        *self.draft.borrow_mut() = value.to_owned();
        if self.field.text() != value {
            self.field.set_text(value.to_owned());
        }
    }

    fn focus_changed(&self, focused: bool) {
        let saved = self.value();
        if focused {
            *self.at_focus.borrow_mut() = Some(saved.clone());
            self.update_field(&saved);
        } else if let Some(on_focus) = self.at_focus.borrow_mut().take() {
            let value = self.field.text();
            if value != on_focus && value != saved {
                self.save(&value);
            } else {
                self.update_field(&saved);
            }
        }
    }

    fn save(&self, value: &str) {
        match self
            .profile
            .as_ref()
            .ok_or_else(|| std::io::Error::other("No local profile."))
            .and_then(|profile| profile.save_add_project_base_directory(value))
        {
            Ok(value) => {
                self.update_field(&value);
                self.value.set(value);
                self.error.set(None);
            }
            Err(error) => {
                self.update_field(&self.value());
                self.error.set(Some(format!(
                    "Could not save the project base directory: {error}"
                )));
            }
        }
    }
}

pub fn view(settings: ProjectBase, compact: bool) -> Widget {
    let horizontal_inset = if compact { 12.0 } else { 16.0 };
    let title = Container::new()
        .height(28.0)
        .padding(EdgeInsets::symmetric(horizontal_inset, 0.0))
        .alignment(Alignment::CENTER_LEFT)
        .child(text(
            "New projects",
            16.0,
            24.0,
            FontWeight::W600,
            ink_color(),
        ));
    let error = settings.error.get();
    let clone_layout = clone_layout_row(settings.clone(), compact);
    let content = LayoutBuilder::new(move |_, constraints| {
        let field_width = if constraints.max_width() >= 512.0 {
            Some(288.0)
        } else {
            None
        };
        let edit = settings.clone();
        let focus = settings.clone();
        let mut input = Container::new()
            .height(if compact { 32.0 } else { 28.0 })
            .decoration(
                BoxDecoration::new()
                    .color(page_color())
                    .border(Border::new(1.0, input_color()))
                    .border_radius(BorderRadius::circular(8.0)),
            )
            .child(
                GestureDetector::new(
                    Widget::from(
                        EditableText::new(settings.field.clone())
                            .center_single_line_vertically(true)
                            .placeholder("~/")
                            .placeholder_color(muted_color())
                            .read_only(settings.profile.is_none())
                            .content_padding(EdgeInsets::symmetric(9.0, 0.0))
                            .style(
                                typography::interface()
                                    .font_size(if compact { 16.0 } else { 14.0 })
                                    .color(ink_color()),
                            )
                            .on_changed(move |next| {
                                let normalized = {
                                    let previous = edit.draft.borrow();
                                    resolve_pasted_folder_query(&previous, next)
                                };
                                if normalized != next {
                                    let caret = normalized.len();
                                    edit.field.set_value(
                                        TextEditingValue::new(normalized.clone())
                                            .with_selection(TextSelection::collapsed(caret)),
                                    );
                                }
                                *edit.draft.borrow_mut() = normalized;
                            }),
                    )
                    .semantics(
                        ExplicitSemantics::new(SemanticRole::TextField)
                            .label("Add project base directory")
                            .state(SemanticState {
                                enabled: true,
                                focusable: true,
                                ..SemanticState::default()
                            })
                            .actions([SemanticActionKind::Focus]),
                    ),
                )
                .callbacks(GestureCallbacks {
                    on_focus_within: Some(Rc::new(move |focused| focus.focus_changed(focused))),
                    ..GestureCallbacks::default()
                }),
            );
        let mut header = vec![text(
            "Add project starts in",
            14.0,
            20.0,
            FontWeight::W500,
            ink_color(),
        )];
        if !settings.value().is_empty() && settings.profile.is_some() {
            let reset = settings.clone();
            header.push(
                Button::with_child(
                    "Reset add project base directory to default",
                    icon("undo-2", 12.0, muted_color()),
                )
                .style(
                    ButtonStyle::new()
                        .variant(ButtonVariant::Ghost)
                        .fixed_size(Size::new(20.0, 20.0))
                        .padding(EdgeInsets::ZERO),
                )
                .on_click(move || reset.save(""))
                .into(),
            );
        }
        let heading = Row::new(header)
            .cross_axis_alignment(CrossAxisAlignment::Center)
            .spacing(6.0);
        let copy = Column::new(vec![
            heading.into(),
            text(
                "Leave empty to use \"~/\" when the Add Project browser opens.",
                12.0,
                18.0,
                FontWeight::W400,
                muted_color(),
            ),
        ])
        .spacing(4.0)
        .main_axis_size(MainAxisSize::Min)
        .cross_axis_alignment(CrossAxisAlignment::Start);
        if let Some(width) = field_width {
            input = input.width(width);
            Row::new(vec![Widget::from(Expanded::new(copy)), input.into()])
                .spacing(32.0)
                .cross_axis_alignment(CrossAxisAlignment::Center)
                .into()
        } else {
            Column::new(vec![Widget::from(copy), input.into()])
                .spacing(12.0)
                .main_axis_size(MainAxisSize::Min)
                .cross_axis_alignment(CrossAxisAlignment::Stretch)
                .into()
        }
    });
    let inset = |child: Widget| -> Widget {
        Container::new()
            .padding(EdgeInsets::symmetric(horizontal_inset, 12.0))
            .child(child)
            .into()
    };
    let group = Container::new()
        .decoration(
            BoxDecoration::new()
                .color(crate::theme::rgba(253, 253, 253, 255))
                .border(Border::new(1.0, crate::theme::rgba(228, 228, 231, 153)))
                .border_radius(BorderRadius::circular(12.0)),
        )
        .child(
            Column::new(vec![
                inset(content.into()),
                Container::new()
                    .height(1.0)
                    .color(crate::theme::rgba(228, 228, 231, 128))
                    .into(),
                inset(clone_layout),
            ])
            .main_axis_size(MainAxisSize::Min)
            .cross_axis_alignment(CrossAxisAlignment::Stretch),
        );
    let mut widgets = vec![title.into(), group.into()];
    if let Some(error) = error {
        widgets.push(text(
            &error,
            12.0,
            18.0,
            FontWeight::W400,
            crate::theme::rgba(161, 38, 38, 255),
        ));
    }
    Column::new(widgets)
        .spacing(10.0)
        .main_axis_size(MainAxisSize::Min)
        .cross_axis_alignment(CrossAxisAlignment::Stretch)
        .into()
}

fn clone_layout_row(base: ProjectBase, compact: bool) -> Widget {
    let checked = base.use_host_folders();
    let mut header = vec![text(
        "Clone into host folders",
        14.0,
        20.0,
        FontWeight::W500,
        ink_color(),
    )];
    if checked && base.profile.is_some() {
        let reset = base.clone();
        header.push(
            Button::with_child(
                "Reset clone into host folders to default",
                icon("undo-2", 12.0, muted_color()),
            )
            .style(
                ButtonStyle::new()
                    .variant(ButtonVariant::Ghost)
                    .fixed_size(Size::new(20.0, 20.0))
                    .padding(EdgeInsets::ZERO),
            )
            .on_click(move || reset.set_host_folders(false))
            .into(),
        );
    }
    let copy = Column::new(vec![
        Row::new(header)
            .spacing(6.0)
            .cross_axis_alignment(CrossAxisAlignment::Center)
            .into(),
        text(
            "Clones go to github.com/owner/repo under the folder above, like ghq.",
            12.0,
            18.0,
            FontWeight::W400,
            muted_color(),
        ),
    ])
    .spacing(4.0)
    .main_axis_size(MainAxisSize::Min)
    .cross_axis_alignment(CrossAxisAlignment::Start);
    let can_use = base.profile.is_some();
    let toggle = crate::provider_settings::settings_switch(
        "Clone into host folders".to_owned(),
        checked,
        compact,
        can_use,
        move || base.set_host_folders(!checked),
    );
    LayoutBuilder::new(move |_, constraints| {
        if constraints.max_width() >= 512.0 {
            Row::new(vec![
                Widget::from(Expanded::new(copy.clone())),
                toggle.clone(),
            ])
            .spacing(32.0)
            .cross_axis_alignment(CrossAxisAlignment::Center)
            .into()
        } else {
            Column::new(vec![Widget::from(copy.clone()), toggle.clone()])
                .spacing(12.0)
                .main_axis_size(MainAxisSize::Min)
                .cross_axis_alignment(CrossAxisAlignment::Start)
                .into()
        }
    })
    .into()
}

fn text(value: &str, size: f32, height: f32, weight: FontWeight, color: Color) -> Widget {
    Text::new(value)
        .style(
            typography::interface()
                .font_size(size)
                .line_height_absolute(height)
                .font_weight(weight)
                .color(color),
        )
        .into()
}
