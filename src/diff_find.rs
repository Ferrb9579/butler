//! The Pierre CodeView search panel for the read-only Changes surface.
use crate::{empty_workspace::page_color, settings_icons::diff_file_icon};
use butler::review_search::{FindOptions, Hit, step};
use incular::{
    prelude::*,
    widgets::{
        EnsureVisible, GlobalKey, Scrollable,
        internal::{
            ActionInteractionController, ActionPolicy, ActionSplashPolicy, ActionSurface,
            ExplicitSemantics,
        },
    },
};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::Duration,
};

// Pierre v1.7.0-beta.4 SearchPanelWidget2.js. Convert the light
// foreground/background Lab blends to sRGB using the pinned diff colors.
fn find_ink_color() -> Color {
    crate::theme::rgba(10, 10, 10, 255)
}
fn find_card_color() -> Color {
    crate::theme::rgba(244, 244, 244, 255)
}
fn find_border_color() -> Color {
    crate::theme::rgba(222, 222, 222, 255)
}
fn find_counter_color() -> Color {
    crate::theme::rgba(122, 122, 122, 255)
}
fn find_empty_color() -> Color {
    crate::theme::rgba(160, 160, 160, 255)
}
fn find_icon_color() -> Color {
    crate::theme::rgba(87, 87, 87, 255)
}
fn find_active_color() -> Color {
    crate::theme::rgba(0, 159, 255, 255)
}

type ScrollTarget = (Vec<u8>, Hit, GlobalKey);

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct FindState {
    pub visible: bool,
    pub text: String,
    pub options: FindOptions,
    pub active: Option<usize>,
}

#[derive(Clone)]
pub struct Find {
    pub state: Signal<FindState>,
    pub surface_focus: FocusNode,
    control_scope: FocusScopeNode,
    controls: [FocusNode; 6],
    editor: TextEditingController,
    field: FocusNode,
    total: Rc<Cell<usize>>,
    target: Rc<RefCell<Option<ScrollTarget>>>,
    focus_outline: Signal<bool>,
    pending_focus: Rc<Cell<bool>>,
}

impl Find {
    pub fn new() -> Self {
        Self {
            state: Signal::new(FindState::default()),
            surface_focus: FocusNode::new(),
            control_scope: FocusScopeNode::new(),
            controls: std::array::from_fn(|_| FocusNode::new()),
            editor: TextEditingController::new(),
            field: FocusNode::new(),
            total: Rc::new(Cell::new(0)),
            target: Default::default(),
            focus_outline: Signal::new(false),
            pending_focus: Rc::new(Cell::new(false)),
        }
    }

    fn contains_focus(&self) -> bool {
        self.surface_focus.has_focus()
            || self.control_scope.has_focus()
            || self.field.has_primary_focus()
            || self.controls.iter().any(FocusNode::has_primary_focus)
    }

    pub fn activate(&self) -> bool {
        if !self.contains_focus() {
            return false;
        }
        if self.state.get().visible {
            self.field.request_focus();
        } else {
            self.pending_focus.set(true);
            self.state.update(|state| state.visible = true);
        }
        true
    }

    pub fn reset(&self) {
        self.state.update(|state| {
            state.visible = false;
            state.text.clear();
            state.active = None;
        });
        self.editor.clear();
        self.total.set(0);
        self.target.take();
        self.focus_outline.set(false);
        self.pending_focus.set(false);
    }

    fn dismiss(&self) {
        self.reset();
        self.surface_focus.request_focus();
    }

    pub fn escape(&self) -> bool {
        if !self.state.get().visible || !self.contains_focus() || self.editor.composing().is_some()
        {
            return false;
        }
        self.dismiss();
        true
    }

    pub fn step(&self, previous: bool) -> bool {
        if !self.state.get().visible || !self.contains_focus() {
            return false;
        }
        self.advance(previous);
        true
    }

    fn advance(&self, previous: bool) {
        let total = self.total.get();
        let next = step(self.current(total), total, previous);
        self.state.update(|state| state.active = next);
    }

    pub fn current(&self, total: usize) -> Option<usize> {
        (total > 0).then(|| self.state.get().active.unwrap_or(0).min(total - 1))
    }

    pub fn record_total(&self, total: usize) {
        self.total.set(total);
        if total == 0 {
            self.target.take();
        }
    }

    pub fn reveal(&self, cx: &BuildContext, path: &[u8], hit: &Hit) -> GlobalKey {
        if let Some((previous_path, previous_hit, key)) = self.target.borrow().as_ref()
            && previous_path == path
            && previous_hit == hit
        {
            return *key;
        }
        let key = GlobalKey::new();
        self.target.replace(Some((path.to_vec(), hit.clone(), key)));
        // Resolve the exact mounted code line after its layout. A result
        // superseded by typing or stepping no longer owns a mounted key.
        cx.dispatch(move |runtime| {
            let owner = runtime.dispatcher();
            add_post_frame_callback(move |_| {
                owner.dispatch(move |runtime| {
                    if let Some(element) = runtime.tree().element_with_key(&key.into())
                        && Scrollable::ensure_visible(
                            runtime.tree(),
                            element,
                            EnsureVisible::new().alignment(0.5),
                        ) > 0
                    {
                        runtime.request_frame();
                    }
                });
            });
            runtime.request_frame();
        });
        key
    }

    pub fn overlay(
        &self,
        content: Widget,
        total: usize,
        pane_width: f32,
        unsupported: bool,
    ) -> Widget {
        // In the pinned 1280px capture the CodeView anchor precedes
        // Pierre's 16px inset by 24px. The control wrapper itself includes
        // another 10px for its close affordance across the card corner.
        Stack::new([
            content,
            Positioned::new(self.bar(total, pane_width, unsupported))
                .right(6.0)
                .top(30.0)
                .into(),
        ])
        .into()
    }

    fn bar(&self, total: usize, pane_width: f32, unsupported: bool) -> Widget {
        if self.pending_focus.replace(false) {
            let field = self.field.clone();
            let state = self.state.clone();
            // Apply the explicit keyboard request after mounting the scope.
            add_post_frame_callback(move |_| {
                if state.get().visible {
                    field.request_focus();
                }
            });
        }
        let narrow = pane_width < 400.0;
        let width = (pane_width - 32.0).clamp(1.0, 320.0);
        let active = self.current(total);
        let counter = if unsupported {
            "No results".to_owned()
        } else if let Some(index) = active {
            format!("{} of {total}", index + 1)
        } else if total == 0 {
            "No results".into()
        } else if total == 1 {
            "1 result".into()
        } else {
            format!("{total} results")
        };
        let current = self.state.get().options;
        let toggle = |slot: usize, title, image, pressed, change: fn(&mut FindOptions)| {
            let find = self.clone();
            control(
                title,
                image,
                ControlKind::Toggle(pressed),
                true,
                self.controls[slot].clone(),
                move || {
                    find.state.update(|state| {
                        change(&mut state.options);
                        state.active = None;
                    });
                },
            )
        };
        let options = Row::new([
            toggle(
                0,
                "Match Case",
                "review-search-case",
                current.match_case,
                |o| o.match_case = !o.match_case,
            ),
            toggle(
                1,
                "Whole Word",
                "review-search-whole-word",
                current.whole_word,
                |o| o.whole_word = !o.whole_word,
            ),
            toggle(2, "Regexp", "review-search-regex", current.regex, |o| {
                o.regex = !o.regex
            }),
        ])
        .spacing(1.0)
        .cross_axis_alignment(CrossAxisAlignment::Center);
        let changed = self.clone();
        let key_find = self.clone();
        let field: Widget = EditableText::new(self.editor.clone())
            .center_single_line_vertically(true)
            .focus_node(self.field.clone())
            .placeholder("Search")
            .placeholder_color(find_counter_color())
            .cursor_color(find_ink_color())
            .style(
                crate::typography::interface()
                    .font_size(13.0)
                    .line_height_absolute(24.0)
                    .color(find_ink_color()),
            )
            .on_editing_complete(|| {})
            .on_changed(move |text| {
                changed.state.update(|state| {
                    state.text = text.to_owned();
                    state.active = None;
                });
            })
            .into();
        let field = KeyboardListener::new(field.accessibility_label("Search diff"))
            .include_semantics(false)
            .on_key(move |event| {
                if !event.state.is_down()
                    || event.is_composing
                    || key_find.editor.composing().is_some()
                {
                    return false;
                }
                match event.code {
                    Code::Enter => key_find.step(event.modifiers.shift()),
                    Code::Escape => {
                        key_find.dismiss();
                        true
                    }
                    _ => false,
                }
            });
        let outline = self.focus_outline.clone();
        let field = Widget::from(
            Focus::new(field)
                .can_request_focus(false)
                .skip_traversal(true)
                .include_semantics(false)
                .on_focus_change(move |active| {
                    outline.set(active);
                }),
        );
        let input = Widget::from(
            Container::new()
                // Reference input is a 24px line plus browser block
                // padding and the 1px border on both sides.
                .height(28.0)
                .padding(EdgeInsets::only(6.0, 0.0, 4.0, 0.0))
                .decoration(
                    BoxDecoration::new()
                        .color(page_color())
                        .border(Border::new(
                            1.0,
                            if self.focus_outline.get() {
                                find_active_color()
                            } else {
                                find_border_color()
                            },
                        ))
                        .border_radius(BorderRadius::circular(6.0)),
                )
                .child(
                    Row::new([Widget::from(Expanded::new(field)), options.into()])
                        .cross_axis_alignment(CrossAxisAlignment::Center),
                ),
        );
        let arrow = |slot: usize, caption, image, past| {
            let next = self.clone();
            control(
                caption,
                image,
                ControlKind::Navigate,
                total > 0,
                self.controls[slot].clone(),
                move || next.advance(past),
            )
        };
        let close = self.clone();
        let close = control(
            "Close search",
            "review-search-close",
            ControlKind::Close,
            true,
            self.controls[5].clone(),
            move || close.dismiss(),
        );
        let color = if total > 0 {
            find_counter_color()
        } else {
            find_empty_color()
        };
        let status = Widget::from(
            Text::new(counter.clone())
                .style(
                    crate::typography::interface()
                        .font_size(12.0)
                        .line_height_absolute(20.0)
                        .font_weight(FontWeight::W500)
                        .font_features(r#""tnum" 1"#)
                        .color(color),
                )
                .max_lines(Some(1))
                .soft_wrap(false),
        )
        .semantics(
            ExplicitSemantics::new(SemanticRole::Text)
                .label(counter)
                .state(SemanticState {
                    live_region: true,
                    ..Default::default()
                }),
        );
        let previous = arrow(3, "Previous match", "review-search-arrow-up", true);
        let next = arrow(4, "Next match", "review-search-arrow-down", false);
        let navigation: Widget = Row::new([previous, next])
            .cross_axis_alignment(CrossAxisAlignment::Center)
            .into();
        let contents: Widget = if narrow {
            Column::new([
                input,
                Row::new([navigation, Expanded::new(status).into()])
                    .spacing(6.0)
                    .into(),
            ])
            .spacing(4.0)
            .main_axis_size(MainAxisSize::Min)
            .cross_axis_alignment(CrossAxisAlignment::Stretch)
            .into()
        } else {
            Row::new([
                Expanded::new(input).into(),
                Container::new()
                    .constraints(Constraints::new(50.0, f32::INFINITY, 0.0, f32::INFINITY))
                    .child(status)
                    .into(),
                navigation,
            ])
            .spacing(6.0)
            .cross_axis_alignment(CrossAxisAlignment::Center)
            .into()
        };
        let card = Container::new()
            .width(width)
            .padding(EdgeInsets::all(if narrow { 10.0 } else { 4.0 }))
            .decoration(
                BoxDecoration::new()
                    .color(find_card_color())
                    .border(Border::new(1.0, crate::theme::rgba(10, 10, 10, 51)))
                    .border_radius(BorderRadius::circular(9.0))
                    .box_shadow([
                        BoxShadow::new(Color::rgba(0, 0, 0, 19), Offset::new(0.0, 4.0), 8.0, 0.0),
                        BoxShadow::new(Color::rgba(0, 0, 0, 19), Offset::new(0.0, 6.0), 18.0, 0.0),
                    ]),
            )
            .child(contents);
        // The close control is centered on the card’s upper-right corner.
        // Include its overflow in the hit region, rather than paint-only overflow.
        FocusScope::new(
            Stack::new([
                Widget::from(Padding::new(EdgeInsets::only(0.0, 10.0, 10.0, 0.0), card)),
                Positioned::new(close).right(0.0).top(0.0).into(),
            ])
            .clip_behavior(incular::config::Clip::None),
        )
        .include_semantics(false)
        .debug_label("Diff find controls")
        .node(self.control_scope.clone())
        .into()
    }
}

#[derive(Clone, Copy)]
enum ControlKind {
    Toggle(bool),
    Navigate,
    Close,
}

fn control(
    label: &'static str,
    icon: &'static str,
    kind: ControlKind,
    enabled: bool,
    focus: FocusNode,
    press: impl Fn() + 'static,
) -> Widget {
    let interaction = ActionInteractionController::new();
    let state = interaction.clone();
    let toggle = match kind {
        ControlKind::Toggle(value) => Some(value),
        _ => None,
    };
    let close = matches!(kind, ControlKind::Close);
    let view = Widget::stateful_builder(state.revision(), move |_| {
        let now = state.state();
        let _ = state.take_ink_events();
        let (extent, radius) = if close {
            (20.0, 10.0)
        } else if toggle.is_some() {
            (20.0, 4.0)
        } else {
            (24.0, 4.0)
        };
        // SearchPanelWidget2.js CSS sets svg width and height to 12px,
        // overriding the sizes in its generated SVG presentation attributes.
        let size = 12.0;
        let fg = if close {
            find_card_color()
        } else if toggle == Some(true) {
            find_active_color()
        } else if now.hovered && enabled {
            find_ink_color()
        } else if !enabled {
            crate::theme::rgba(87, 87, 87, 64)
        } else {
            find_icon_color()
        };
        let bg = if close && now.hovered {
            find_ink_color()
        } else if close {
            find_counter_color()
        } else {
            Color::TRANSPARENT
        };
        Container::new()
            .width(extent)
            .height(extent)
            .alignment(Alignment::CENTER)
            .decoration(
                BoxDecoration::new()
                    .color(bg)
                    .border_radius(BorderRadius::circular(radius))
                    .border(if now.focused && enabled {
                        Border::new(1.0, find_active_color())
                    } else {
                        Border::new(0.0, Color::TRANSPARENT)
                    }),
            )
            .child(diff_file_icon(icon, size, fg))
            .into()
    });
    let activate = Rc::new(press);
    let clicked = activate.clone();
    let clicked_focus = focus.clone();
    let action = Widget::from(
        ActionSurface::with_child(view)
            .label(label)
            .enabled(enabled)
            .mouse_cursor(if enabled {
                MouseCursor::Click
            } else {
                MouseCursor::Basic
            })
            .interaction_controller(interaction)
            .policy(ActionPolicy {
                feedback_enabled: false,
                splash: ActionSplashPolicy::None,
                transition_duration: Duration::from_millis(100),
            })
            .on_press(move || {
                clicked_focus.request_focus();
                clicked();
            }),
    )
    .semantics(
        ExplicitSemantics::new(SemanticRole::Button)
            .label(label)
            .state(SemanticState {
                toggled: toggle,
                enabled,
                has_enabled_state: true,
                ..Default::default()
            }),
    );
    // The low-level press primitive does not choose a roving focus target
    // for this CodeView toolbar. Provide it as part of the app control.
    Focus::new(action)
        .node(focus)
        .skip_traversal(true)
        .can_request_focus(enabled)
        .include_semantics(false)
        .on_key_event(move |node, event| {
            if node.has_primary_focus()
                && event.state.is_down()
                && matches!(event.code, Code::Enter | Code::Space)
                && !event.is_composing
            {
                activate();
                KeyEventResult::Handled
            } else {
                KeyEventResult::Ignored
            }
        })
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mounted_review_find_uses_the_measured_codeview_anchor_before_the_inset() {
        let search = Find::new();
        let mut app = incular::runtime::Application::new(move |_| {
            Directionality::new(
                TextDirection::Ltr,
                search.overlay(Container::new().color(page_color()).into(), 2, 538.0, false),
            )
            .into()
        })
        .unwrap();
        app.run_window_frame_at(
            app.primary_window(),
            Constraints::tight(Size::new(538.0, 300.0)),
            std::time::Instant::now(),
        )
        .unwrap();
        let (send, receive) = std::sync::mpsc::channel();
        app.dispatch(move |runtime| {
            let tree = runtime.tree().semantics();
            let mut work = tree.roots().to_vec();
            let mut field = None;
            let mut count = None;
            while let Some(id) = work.pop() {
                if let Some(node) = tree.node(id) {
                    match node.label.as_deref() {
                        Some("Search diff") => field = Some(node.bounds),
                        Some("1 of 2") => count = Some(node.bounds),
                        _ => {}
                    }
                    work.extend(node.children.iter().copied());
                }
            }
            send.send((field, count)).unwrap();
        });
        app.process_runtime_work();
        let (Some(field), Some(counter)) = receive.try_recv().unwrap() else {
            panic!("search field and live count must be accessible");
        };
        assert!((43.0..=47.0).contains(&field.origin.y), "{field:?}");
        assert!((field.size.height - 26.0).abs() <= 2.0, "{field:?}");
        assert!(
            counter.origin.x > field.origin.x + field.size.width,
            "{field:?}, {counter:?}"
        );
        assert!(
            (counter.origin.y - field.origin.y).abs() <= 6.0,
            "{field:?}, {counter:?}"
        );
    }
}
