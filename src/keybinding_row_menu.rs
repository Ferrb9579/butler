//! Row-specific Reset, Unassign and Remove action primitive.
use super::{DisplayRow, Editor, icon, ink_color, muted_color};
use crate::ui::{Button, ButtonStyle, ButtonVariant, destructive_color};
use butler::keybinding_rows::{Identity, RowAction};
use incular::{
    gestures::KeyEventResult,
    prelude::*,
    widgets::{MenuController, MouseRegion, RawMenuAnchor},
};
use std::{cell::RefCell, collections::HashMap, rc::Rc};

#[derive(Clone)]
struct Menu {
    controller: MenuController,
    focus: FocusNode,
    hover: Signal<bool>,
    focused: Signal<bool>,
    open: Signal<bool>,
    selected: Signal<Option<usize>>,
}

impl Default for Menu {
    fn default() -> Self {
        Self {
            controller: MenuController::new(),
            focus: FocusNode::new(),
            hover: Signal::new(false),
            focused: Signal::new(false),
            open: Signal::new(false),
            selected: Signal::new(None),
        }
    }
}

#[derive(Clone, Default)]
pub(super) struct Menus(Rc<RefCell<HashMap<Identity, Menu>>>);

impl Menus {
    pub(super) fn retain(&self, keep: impl FnMut(&Identity) -> bool) {
        let mut keep = keep;
        self.0.borrow_mut().retain(|identity, _| keep(identity));
    }
}

pub(super) struct Control {
    pub(super) widget: Widget,
    pub(super) hovered: Signal<bool>,
}

impl Menu {
    fn show(&self, selected: Option<usize>) {
        self.selected.set(selected);
        self.focus.request_focus();
        self.controller.open(None);
    }

    fn close(&self, refocus: bool) {
        self.controller.close();
        if refocus {
            self.focus.request_focus();
        }
    }
}

pub(super) fn for_row(
    menus: &Menus,
    editor: &Editor,
    row: &DisplayRow,
    compact: bool,
) -> Option<Control> {
    let data = row.model.clone()?;
    let actions: Rc<[RowAction]> = data.actions().collect::<Vec<_>>().into();
    if actions.is_empty() {
        return None;
    }
    let menu = menus
        .0
        .borrow_mut()
        .entry(data.identity.clone())
        .or_default()
        .clone();
    let size = if compact { 32.0 } else { 28.0 };
    let touched = menu.clone();
    let style = ButtonStyle::new()
        .variant(ButtonVariant::Ghost)
        .background(Color::TRANSPARENT)
        .fixed_size(Size::new(size, size))
        .padding(EdgeInsets::ZERO);
    let trigger = Button::with_child(
        format!("Actions for {}", row.title),
        icon("ellipsis", 14.0, muted_color()),
    )
    .style(style)
    .on_click(move || {
        if touched.controller.is_open() {
            touched.close(false);
        } else {
            touched.show(None);
        }
    });

    let trigger = Widget::from(trigger);
    let shown = menu.clone();
    let focus_changed = menu.focused.clone();
    let keyboard = menu.clone();
    let by_key = editor.clone();
    let key_row = data.clone();
    let key_actions = actions.clone();
    let child = Builder::new(move |_| {
        let visible = shown.hover.get() || shown.focused.get() || shown.open.get() || compact;
        Opacity::new(if visible { 1.0 } else { 0.0 }, trigger.clone())
            .always_include_semantics(true)
            .into()
    });
    let child = Focus::new(child)
        .node(menu.focus.clone())
        .include_semantics(false)
        .on_focus_change(move |focused| {
            focus_changed.set(focused);
        })
        .on_key_event(move |_, event| {
            if !event.state.is_down() || event.is_composing {
                return KeyEventResult::Ignored;
            }
            let count = key_actions.len();
            if !keyboard.controller.is_open() {
                let index = match event.code {
                    Code::ArrowDown | Code::Enter | Code::NumpadEnter | Code::Space => 0,
                    Code::ArrowUp => count - 1,
                    _ => return KeyEventResult::Ignored,
                };
                keyboard.show(Some(index));
                return KeyEventResult::Handled;
            }
            let current = keyboard.selected.get();
            match event.code {
                Code::ArrowDown => keyboard
                    .selected
                    .set(Some(current.map_or(0, |n| (n + 1) % count))),
                Code::ArrowUp => keyboard
                    .selected
                    .set(Some(current.map_or(count - 1, |n| (n + count - 1) % count))),
                Code::Home => keyboard.selected.set(Some(0)),
                Code::End => keyboard.selected.set(Some(count - 1)),
                Code::Escape => {
                    keyboard.close(true);
                    true
                }
                Code::Tab => {
                    keyboard.close(false);
                    return KeyEventResult::Ignored;
                }
                Code::Enter | Code::NumpadEnter | Code::Space => {
                    if let Some(action) = current.and_then(|n| key_actions.get(n)) {
                        keyboard.close(true);
                        by_key.send_row_action(&key_row, *action);
                    }
                    true
                }
                _ => return KeyEventResult::Ignored,
            };
            KeyEventResult::Handled
        });

    let hovered = menu.hover.clone();
    let opened = menu.open.clone();
    let closed = menu.open.clone();
    let popup = menu.clone();
    let editor = editor.clone();
    let widget = RawMenuAnchor::new(menu.controller.clone(), move |_, bounds| {
        let available = bounds.overlay_size;
        let width = 152.0_f32.min((available.width - 16.0).max(0.0));
        let height = 10.0 + actions.len() as f32 * size;
        let anchor = bounds.anchor_rect;
        let x = (anchor.origin.x + anchor.size.width - width)
            .clamp(8.0, (available.width - width - 8.0).max(8.0));
        let below = anchor.origin.y + anchor.size.height + 4.0;
        let y = if below + height <= available.height - 8.0 {
            below
        } else {
            (anchor.origin.y - height - 4.0).max(8.0)
        };
        let actions = actions.clone();
        let popup = popup.clone();
        let editor = editor.clone();
        let data = data.clone();
        let group = bounds.tap_region_group_id.clone();
        let content = Builder::new(move |_| {
            let selected = popup.selected.get();
            let children = actions.iter().copied().enumerate().map(|(i, action)| {
                let (editor, data, choose, hover) =
                    (editor.clone(), data.clone(), popup.clone(), popup.clone());
                let button = Button::new(action.title())
                    .style(
                        ButtonStyle::new()
                            .variant(ButtonVariant::Ghost)
                            .foreground(if action == RowAction::Reset {
                                ink_color()
                            } else {
                                destructive_color()
                            })
                            .background(if selected == Some(i) {
                                crate::theme::rgba(244, 244, 245, 255)
                            } else {
                                Color::TRANSPARENT
                            })
                            .height(size)
                            .border_radius(4.0)
                            .padding(EdgeInsets::symmetric(8.0, 0.0))
                            .alignment(Alignment::CENTER_LEFT),
                    )
                    .on_click(move || {
                        choose.close(true);
                        editor.send_row_action(&data, action);
                    });
                MouseRegion::new(button).opaque(false).on_enter(move |_| {
                    hover.selected.set(Some(i));
                })
            });
            let panel = Container::new()
                .width(width)
                .padding(EdgeInsets::all(4.0))
                .decoration(
                    BoxDecoration::new()
                        .color(crate::theme::white())
                        .border(Border::new(1.0, crate::theme::rgba(228, 228, 231, 255)))
                        .border_radius(BorderRadius::circular(8.0)),
                )
                .child(
                    Column::new(children)
                        .main_axis_size(MainAxisSize::Min)
                        .cross_axis_alignment(CrossAxisAlignment::Stretch),
                );
            let dismiss = popup.clone();
            TapRegion::new(panel)
                .group_id(group.clone())
                .on_tap_outside(move |_| dismiss.close(false))
                .into()
        });
        Stack::new([Positioned::new(content).left(x).top(y).width(width)]).into()
    })
    .on_open(move || {
        opened.set(true);
    })
    .on_close(move || {
        closed.set(false);
    })
    .child_focus_node(menu.focus.clone())
    .child(child);
    Some(Control {
        widget: widget.into(),
        hovered,
    })
}
