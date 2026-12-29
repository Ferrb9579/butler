//! Local, unsent saved-thread composer. T3 v0.1.11 ChatView.tsx,
//! ComposerSurface.tsx, ChatComposer.tsx and ComposerPrimaryActions.tsx.

use crate::{agent_composer::Controls, settings_icons::compose_send, typography};
use butler::settings::SendShortcut;
use incular::{
    prelude::*,
    widgets::{BackdropFilter, TextInputFormatter, internal::ActionSurface},
};

pub const BOTTOM_INSET: f32 = 20.0;
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub const MIN_RESERVATION: f32 = 2.0 + 24.0 + 2.0 * 22.75 + 32.0 + BOTTOM_INSET;
const PLACEHOLDER: &str = "Enable a provider in Settings to send a message";
fn ink_color() -> Color {
    crate::theme::rgba(24, 24, 27, 255)
}
fn muted_color() -> Color {
    crate::theme::rgba(113, 113, 123, 255)
}
fn surface_color() -> Color {
    crate::theme::rgba(255, 255, 255, 204)
}
fn disabled_action_color() -> Color {
    crate::theme::rgba(24, 24, 27, 31)
}
fn outline_color() -> Color {
    crate::theme::rgba(0, 0, 0, 20)
}
const RADIUS: f32 = 16.0;

/// The caller owns this thread's unsent text controller and places the dock in
/// the transcript lane. Without `controls` no provider can take the message,
/// so it stays a local draft.
pub fn view(
    thread_title: &str,
    controller: TextEditingController,
    focus: Option<FocusNode>,
    controls: Option<Controls>,
    changed: impl Fn(&str) + 'static,
) -> Widget {
    let keys = controller.clone();
    let edited = controls.as_ref().map(|controls| controls.edited.clone());
    let mut editor = EditableText::new(controller)
        .center_single_line_vertically(true)
        .on_changed(move |text: &str| {
            changed(text);
            if let Some(edited) = &edited {
                edited();
            }
        })
        .input_formatter(DraftLength)
        .autofocus(controls.is_some())
        .placeholder(
            controls
                .as_ref()
                .map_or(PLACEHOLDER, |controls| controls.placeholder),
        )
        .placeholder_color(muted_color())
        .cursor_color(ink_color())
        .input_type(TextInputTypeHint::Multiline)
        .input_action(TextInputActionHint::Newline)
        .min_lines(Some(2))
        .max_lines(Some(9))
        .style(
            typography::prompt()
                .font_size(typography::prompt_size())
                .line_height_absolute(typography::prompt_size() * 1.625)
                .font_weight(FontWeight::W400)
                .color(ink_color()),
        );
    if let Some(focus) = focus {
        editor = editor.focus_node(focus);
    }
    let keyboard = controls.as_ref().map(|controls| {
        (
            controls.keys.clone(),
            controls.submit.clone(),
            controls.shortcut,
        )
    });
    let drop = controls
        .as_ref()
        .map(|controls| (controls.pictures.clone(), controls.owner));
    let mut editor = typography::own_size(editor)
        .accessibility_label(format!("Message {thread_title}"))
        .accessibility_description(if controls.is_some() {
            "Enter sends. Shift and Enter add a line."
        } else {
            "Local draft. Sending is unavailable without a provider."
        });
    if let Some((menu, submit, shortcut)) = keyboard {
        editor = KeyboardListener::new(editor)
            .include_semantics(false)
            .on_key(move |event| {
                if keys.preedit().is_none() && menu(&event) {
                    return true;
                }
                let enter = event.state.is_down()
                    && event.key == KeyboardKey::Named(NamedKey::Enter)
                    && !event.modifiers.alt()
                    && keys.preedit().is_none()
                    && keys.composing().is_none();
                if !enter {
                    return false;
                }
                let command = if cfg!(target_os = "macos") {
                    event.modifiers.meta()
                } else {
                    event.modifiers.ctrl()
                };
                let shift = event.modifiers.shift();
                let needs_command = match shortcut {
                    SendShortcut::Enter => false,
                    SendShortcut::ModEnterMultiline => keys.text().contains('\n'),
                    SendShortcut::ModEnter => true,
                };
                // With Shift as well, the message takes the other follow-up
                // behavior. Shift alone always adds a line.
                let sends = if needs_command {
                    command
                } else {
                    command || !shift
                };
                if sends {
                    submit(command && (shift || !needs_command));
                }
                sends
            })
            .into();
    }
    let body = Container::new()
        .padding(EdgeInsets::from_ltrb(16.0, 16.0, 16.0, 8.0))
        // Tiptap's 208px scroll height has 4px negative margins top/bottom.
        .child(
            Container::new()
                .constraints(Constraints::new(0.0, f32::INFINITY, 0.0, 200.0))
                .child(editor),
        );
    let (banner, drawer, mut footer, trailing, primary) = match controls {
        Some(controls) => (
            controls.banner,
            Some(controls.drawer),
            controls.leading,
            controls.trailing,
            controls.primary,
        ),
        None => (Vec::new(), None, Vec::new(), Vec::new(), disabled_send()),
    };
    footer.push(Spacer::new().into());
    footer.extend(trailing);
    footer.extend([space_before_send(), primary]);
    let footer = Container::new()
        .padding(EdgeInsets::from_ltrb(8.0, 0.0, 8.0, 8.0))
        .child(
            Row::new(footer)
                .spacing(2.0)
                .cross_axis_alignment(CrossAxisAlignment::Center),
        );
    let mut parts = banner;
    parts.extend([body.into(), footer.into()]);
    let card = Container::new()
        .padding(EdgeInsets::all(1.0))
        .decoration(
            BoxDecoration::new()
                .color(surface_color())
                .border(Border::new(1.0, outline_color()))
                .border_radius(BorderRadius::circular(RADIUS)),
        )
        .child(
            Column::new(parts)
                .main_axis_size(MainAxisSize::Min)
                .cross_axis_alignment(CrossAxisAlignment::Stretch),
        );
    let dock: Widget = Container::new()
        .decoration(
            BoxDecoration::new()
                .border_radius(BorderRadius::circular(RADIUS))
                .box_shadow([BoxShadow::new(
                    Color::rgba(0, 0, 0, 13),
                    Offset::new(0.0, 1.0),
                    2.0,
                    0.0,
                )]),
        )
        .child(ClipRRect::new(RADIUS, BackdropFilter::blur(12.0, card)))
        .into();
    let dock = match drawer {
        Some(drawer) => with_drawer(dock, drawer),
        None => dock,
    };
    match drop {
        Some((pictures, owner)) => pictures.drop_target(owner, dock),
        None => dock,
    }
}

fn space_before_send() -> Widget {
    SizedBox::new().width(6.0).into()
}

/// T3's --chat-composer-drawer-inset.
const DRAWER_INSET: f32 = 22.0;

/// Shows `drawer` above the box without moving the box. The drawer decides
/// whether there is anything to see.
fn with_drawer(dock: Widget, drawer: Widget) -> Widget {
    incular::widgets::OverlayPortal::new(dock)
        .role(incular::widgets::TransientRole::Popover)
        .show(true)
        .dismiss_policy(incular::widgets::TransientDismissPolicy {
            outside_pointer: false,
            escape: false,
            back: false,
            focus_loss: false,
            parent_deactivation: false,
        })
        .overlay_child_layout_builder(move |_, layout| {
            let anchor = layout.anchor_rect;
            let width = (anchor.size.width - 2.0 * DRAWER_INSET).max(0.0);
            Stack::new([Positioned::new(drawer.clone())
                .left(anchor.origin.x + DRAWER_INSET)
                .bottom(layout.overlay_size.height - anchor.origin.y)
                .width(width)])
            .into()
        })
        .into()
}

fn disabled_send() -> Widget {
    let send = Container::new()
        .width(32.0)
        .height(32.0)
        .alignment(Alignment::CENTER)
        .decoration(
            BoxDecoration::new()
                .color(disabled_action_color())
                .border_radius(BorderRadius::circular(16.0)),
        )
        .child(compose_send(muted_color()));
    let send: Widget = ActionSurface::with_child(send)
        .label("Send message")
        .size(Size::new(32.0, 32.0))
        .enabled(false)
        .into();
    send.accessibility_description("Unavailable without a provider.")
}

struct DraftLength;

impl TextInputFormatter for DraftLength {
    fn format_edit_update(
        &self,
        old: &TextEditingValue,
        new: &TextEditingValue,
    ) -> TextEditingValue {
        if new.text.len() <= crate::composer_drafts::MAX_TEXT_BYTES {
            new.clone()
        } else {
            old.clone()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use incular::{
        core::{InputEvent, KeyboardEvent, PointerPhase},
        rendering::PaintCommand,
        runtime::Runtime,
    };

    fn dock(controller: &TextEditingController) -> Runtime {
        Runtime::new(
            Directionality::new(
                TextDirection::Ltr,
                view(
                    "Release launch check",
                    controller.clone(),
                    None,
                    None,
                    |_| {},
                ),
            )
            .into(),
        )
        .unwrap()
    }

    #[test]
    fn paints_the_rounded_card_and_source_sized_disabled_send() {
        let mut runtime = dock(&TextEditingController::new());
        let (display, _) = runtime
            .run_frame(Constraints::new(652.0, 652.0, 0.0, 360.0))
            .unwrap();
        let card =
            incular::rendering::expand_pictures(display.commands()).find_map(
                |command| match command {
                    PaintCommand::Border { rrect, border } if border.width == 1.0 => Some(rrect),
                    _ => None,
                },
            );
        let card = card.expect("composer draws its 1px outline");
        assert_eq!(card.rect.size.width, 652.0);
        assert!((108.0..=114.0).contains(&card.rect.size.height), "{card:?}");
        assert_eq!(card.radii.top_left, RADIUS);
        assert!(
            incular::rendering::expand_pictures(display.commands()).any(|command| matches!(
                command,
                PaintCommand::RRect { rrect, .. } if rrect.rect.size == Size::new(32.0, 32.0)
                    && rrect.radii.top_left == 16.0
            ))
        );
    }

    #[test]
    fn overlarge_utf8_edit_is_rejected_without_truncating_existing_text() {
        let prior = TextEditingValue::new("Existing draft");
        let limit = crate::composer_drafts::MAX_TEXT_BYTES;
        let at_limit = TextEditingValue::new("é".repeat(limit / 2));
        assert_eq!(DraftLength.format_edit_update(&prior, &at_limit), at_limit);
        let too_large = TextEditingValue::new("é".repeat(limit / 2 + 1));
        assert_eq!(DraftLength.format_edit_update(&prior, &too_large), prior);
    }

    #[test]
    fn enter_edits_the_local_draft_and_send_cannot_consume_it() {
        let input = TextEditingController::new();
        let mut runtime = dock(&input);
        let bounds = Constraints::new(652.0, 652.0, 0.0, 360.0);
        runtime.run_frame(bounds).unwrap();
        let mut click = |position| {
            for phase in [PointerPhase::Down, PointerPhase::Up] {
                let _ = runtime.handle_input(InputEvent::Pointer { phase, position });
            }
        };
        click(Offset::new(25.0, 26.0));
        let _ = runtime.handle_input(InputEvent::Text("First line".into()));
        let _ = runtime.handle_input(InputEvent::Key(KeyboardEvent::key_down(
            KeyboardKey::Named(NamedKey::Enter),
            Code::Enter,
        )));
        let _ = runtime.handle_input(InputEvent::Text("Second line".into()));
        assert_eq!(input.text(), "First line\nSecond line");
        runtime.run_frame(bounds).unwrap();
        for phase in [PointerPhase::Down, PointerPhase::Up] {
            let _ = runtime.handle_input(InputEvent::Pointer {
                phase,
                position: Offset::new(627.0, 87.0),
            });
        }
        assert_eq!(input.text(), "First line\nSecond line");
    }
}
