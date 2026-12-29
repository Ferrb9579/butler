//! Keybindings editor's native, focused shortcut capture control.

use butler::keybinding_rows::{Draft, RecordResult};
use incular::{gestures::KeyEventResult, prelude::*};

#[derive(Clone)]
pub(super) struct RecordingField {
    draft: Signal<Draft>,
    focus: FocusNode,
}

impl RecordingField {
    pub(super) fn new(draft: Signal<Draft>) -> Self {
        Self {
            draft,
            focus: FocusNode::new(),
        }
    }

    pub(super) fn view(
        &self,
        name: String,
        compact: bool,
        on_pill_focus: impl Fn() + Clone + 'static,
    ) -> Widget {
        self.view_with_autofocus(name, compact, false, on_pill_focus)
    }

    pub(super) fn view_with_autofocus(
        &self,
        name: String,
        compact: bool,
        autofocus: bool,
        on_pill_focus: impl Fn() + Clone + 'static,
    ) -> Widget {
        let field = self.clone();
        let child = Builder::new(move |_| {
            let draft = field.draft.get();
            let focus = field.focus.clone();
            let recording = draft.recording();
            let value = if recording {
                "Press shortcut"
            } else if draft.key().is_empty() {
                "Unassigned"
            } else {
                draft.key()
            };
            let label = Text::new(value)
                .max_lines(Some(1))
                .overflow(TextOverflow::Ellipsis)
                .style(
                    TextStyle::new()
                        .font_family(crate::typography::code_family())
                        .fallback_family(FontFamily::Monospace)
                        .font_size(if compact { 16.0 } else { 14.0 })
                        .line_height_absolute(if compact { 30.0 } else { 26.0 })
                        .color(if recording || draft.key().is_empty() {
                            crate::theme::rgba(113, 113, 123, 255)
                        } else {
                            crate::theme::rgba(24, 24, 27, 255)
                        }),
                );
            let button = crate::ui::Button::with_child(name.clone(), label.into())
                .style(
                    crate::ui::ButtonStyle::new()
                        .fixed_size(Size::new(176.0, if compact { 32.0 } else { 28.0 }))
                        .padding(EdgeInsets::symmetric(9.0, 0.0))
                        .background(crate::theme::rgba(252, 252, 252, 255))
                        .border_color(if recording {
                            crate::theme::rgba(27, 78, 216, 255)
                        } else {
                            crate::theme::rgba(212, 212, 216, 255)
                        })
                        .alignment(Alignment::CENTER_LEFT),
                )
                .on_click(move || {
                    focus.request_focus();
                });
            Widget::from(button)
        });
        let focus_change = self.draft.clone();
        let event_draft = self.draft.clone();
        Focus::new(child)
            .node(self.focus.clone())
            .autofocus(autofocus)
            .descendants_are_focusable(false)
            .include_semantics(false)
            .on_focus_change(move |focused| {
                let mut next = focus_change.get();
                next.set_recording(focused);
                focus_change.set(next);
            })
            .on_key_event(move |node, event| {
                if !node.has_primary_focus() {
                    return KeyEventResult::Ignored;
                }
                let mut next = event_draft.get();
                let result = next.capture(&event, cfg!(target_os = "macos"));
                if result == RecordResult::Ignored {
                    return KeyEventResult::Ignored;
                }
                event_draft.set(next);
                if let RecordResult::Cancelled { return_to_pill } = result {
                    node.unfocus();
                    if return_to_pill {
                        on_pill_focus();
                    }
                }
                KeyEventResult::Handled
            })
            .into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        thread,
        time::{Duration, Instant},
    };

    #[test]
    fn mounted_recording_field_records_the_hotkey_and_consumes_escape() {
        let draft = Signal::new(Draft::new());
        let state = draft.clone();
        let mut app = Application::new(move |_| {
            let draft = state.clone();
            let signal = state.clone();
            let field = RecordingField::new(draft);
            // The fixture body constructs just once to keep the focus handle.
            let text = Builder::new(move |_| {
                Widget::from(Text::new(format!("Recorded: {}", signal.get().key())))
            });
            Directionality::new(
                TextDirection::Ltr,
                Column::new([
                    field.view("Keybinding for new keybinding".into(), false, || {}),
                    text.into(),
                    Widget::from(Text::new("Recorder settings fixture")),
                ]),
            )
            .into()
        })
        .unwrap();
        let simulation = app.simulation();
        let window = app.primary_window();
        let worker = thread::spawn(move || {
            assert!((0..60).any(|_| {
                if simulation.click("Keybinding for new keybinding").is_ok() {
                    true
                } else {
                    thread::sleep(Duration::from_millis(4));
                    false
                }
            }));
            let modifier = if cfg!(target_os = "macos") {
                Code::MetaLeft
            } else {
                Code::ControlLeft
            };
            simulation.key_down(modifier).unwrap();
            simulation
                .press_key(KeyboardKey::Named(NamedKey::F9), Code::F9)
                .unwrap();
            simulation.key_up(modifier).unwrap();
            simulation.focus("Recorded: mod+f9").unwrap();
            simulation.click("Keybinding for new keybinding").unwrap();
            simulation.press(Code::Escape).unwrap();
            simulation.focus("Recorder settings fixture").unwrap();
            assert!(simulation.focus("Recorded: mod+f9").is_err());
        });
        let deadline = Instant::now() + Duration::from_secs(8);
        while Instant::now() < deadline {
            let now = Instant::now();
            app.process_simulation_requests();
            app.process_runtime_work_at(now);
            app.run_window_frame_at(window, Constraints::tight(Size::new(480.0, 320.0)), now)
                .unwrap();
            if worker.is_finished() {
                worker.join().unwrap();
                assert!(draft.get().key().is_empty());
                assert!(!draft.get().recording());
                return;
            }
            thread::park_timeout(Duration::from_millis(4));
        }
        panic!("shortcut field fixture did not finish");
    }
}
