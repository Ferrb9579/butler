//! Low-level widgets for the pinned T3 When builder's groups and conditions.
use crate::{
    settings_icons::icon,
    typography,
    ui::{Button, ButtonStyle, ButtonVariant},
};
use butler::{
    keybinding_conditions::{self, Change, Operator},
    keybindings::When,
};
use incular::{
    gestures::KeyEventResult,
    prelude::*,
    widgets::{MenuController, RawMenuAnchor},
};
use std::{cell::RefCell, collections::BTreeMap, rc::Rc};

fn ink_color() -> Color {
    crate::theme::rgba(24, 24, 27, 255)
}
fn muted_color() -> Color {
    crate::theme::rgba(113, 113, 123, 255)
}
fn border_color() -> Color {
    crate::theme::rgba(228, 228, 231, 179)
}
fn pale_color() -> Color {
    crate::theme::rgba(244, 244, 245, 26)
}
const HEIGHT: f32 = 28.0;
type Edit = Rc<dyn Fn(&[usize], Change)>;

#[derive(Clone)]
struct Select {
    menu: MenuController,
    focus: FocusNode,
    current: Signal<usize>,
    scroll: ScrollController,
}
impl Default for Select {
    fn default() -> Self {
        Self {
            menu: MenuController::new(),
            focus: FocusNode::new(),
            current: Signal::new(0),
            scroll: ScrollController::default(),
        }
    }
}

#[derive(Clone, Default)]
pub(super) struct Tree(Rc<RefCell<BTreeMap<(Vec<usize>, bool), Select>>>);

fn label(value: impl Into<String>) -> Widget {
    Text::new(value)
        .style(
            typography::interface()
                .font_size(12.0)
                .line_height_absolute(16.0)
                .color(ink_color()),
        )
        .max_lines(Some(1))
        .overflow(TextOverflow::Ellipsis)
        .into()
}

fn decorated(child: impl Into<Widget>, background: Color, corner: f32) -> Container {
    Container::new()
        .padding(EdgeInsets::all(8.0))
        .decoration(
            BoxDecoration::new()
                .color(background)
                .border(Border::new(1.0, border_color()))
                .border_radius(BorderRadius::circular(corner)),
        )
        .child(child)
}

fn action(
    label: &str,
    symbol: Option<&str>,
    tooltip: Option<&str>,
    selected: bool,
    enabled: bool,
    run: impl Fn() + 'static,
) -> Widget {
    let display = if let Some(symbol) = symbol {
        let items = if tooltip.is_some() {
            vec![icon(symbol, 14.0, muted_color())]
        } else {
            vec![icon(symbol, 14.0, ink_color()), self::label(label)]
        };
        Some(
            Row::new(items)
                .main_axis_size(MainAxisSize::Min)
                .cross_axis_alignment(CrossAxisAlignment::Center)
                .spacing(4.0)
                .into(),
        )
    } else {
        None
    };
    let id = tooltip.unwrap_or(label);
    let button = if let Some(display) = display {
        Button::with_child(id, display)
    } else {
        Button::new(id)
    };
    button
        .style(
            ButtonStyle::new()
                .variant(if tooltip.is_some() {
                    ButtonVariant::Ghost
                } else {
                    ButtonVariant::Outline
                })
                .height(HEIGHT)
                .padding(EdgeInsets::symmetric(8.0, 0.0))
                .border_radius(6.0)
                .background(if selected {
                    crate::theme::rgba(244, 244, 245, 255)
                } else if tooltip.is_some() {
                    Color::TRANSPARENT
                } else {
                    crate::theme::white()
                })
                .text_style(
                    typography::interface()
                        .font_size(12.0)
                        .line_height_absolute(16.0),
                ),
        )
        .enabled(enabled)
        .on_click(run)
        .into()
}

fn run(edit: &Edit, path: &[usize], change: Change) -> impl Fn() + use<> {
    let edit = edit.clone();
    let path = path.to_vec();
    move || edit(&path, change.clone())
}

impl Tree {
    pub(super) fn view(&self, node: &When, enabled: bool, edit: Edit) -> Widget {
        self.node(node, &[], enabled, &edit)
    }

    fn node(&self, node: &When, path: &[usize], enabled: bool, edit: &Edit) -> Widget {
        let remove_text = if path.is_empty() {
            "Clear all conditions"
        } else if keybinding_conditions::visible_leaf(node).is_some() {
            "Remove condition"
        } else {
            "Remove group and its conditions"
        };
        let remove = action(
            "",
            Some("minus"),
            Some(remove_text),
            false,
            enabled,
            run(edit, path, Change::Remove),
        );
        if let Some((name, negated)) = keybinding_conditions::visible_leaf(node) {
            let negate = action(
                "Not",
                None,
                None,
                negated,
                enabled,
                run(edit, path, Change::Negate(!negated)),
            );
            let mut options = keybinding_conditions::variable_options();
            if !options.iter().any(|option| option == name) {
                options.insert(0, name.into());
            }
            let select = self.selector(
                path,
                false,
                name,
                &format!("Condition variable: {name}"),
                options,
                enabled,
                edit,
            );
            return decorated(
                Row::new([negate, Expanded::new(select).into(), remove])
                    .cross_axis_alignment(CrossAxisAlignment::Center)
                    .spacing(8.0),
                crate::theme::rgba(255, 255, 255, 153),
                6.0,
            )
            .into();
        }
        if let Some((operator, nodes)) = keybinding_conditions::visible_group(node) {
            let mode = if operator == Operator::And {
                "and"
            } else {
                "or"
            };
            let select = self.selector(
                path,
                true,
                mode,
                &format!("Boolean operator: {mode}"),
                vec!["and".into(), "or".into()],
                enabled,
                edit,
            );
            let controls = Wrap::new([
                select,
                action(
                    "Condition",
                    Some("plus"),
                    None,
                    false,
                    enabled,
                    run(edit, path, Change::AddCondition),
                ),
                action(
                    "Group",
                    Some("plus"),
                    None,
                    false,
                    enabled,
                    run(edit, path, Change::AddGroup),
                ),
                remove,
            ])
            .spacing(8.0)
            .run_spacing(8.0)
            .cross_axis_alignment(WrapCrossAlignment::Center);
            let mut children = vec![Widget::from(controls)];
            for (i, child) in nodes.iter().enumerate() {
                let mut next = path.to_vec();
                next.push(i);
                children.push(self.branch(self.node(child, &next, enabled, edit)));
            }
            return decorated(
                Column::new(children)
                    .main_axis_size(MainAxisSize::Min)
                    .cross_axis_alignment(CrossAxisAlignment::Stretch)
                    .spacing(8.0),
                pale_color(),
                8.0,
            )
            .into();
        }
        if let When::Not(inner) = node {
            let mut next = path.to_vec();
            next.push(0);
            let header = Row::new([
                action(
                    "Not",
                    None,
                    None,
                    true,
                    enabled,
                    run(edit, path, Change::Negate(false)),
                ),
                Expanded::new(SizedBox::new()).into(),
                remove,
            ])
            .cross_axis_alignment(CrossAxisAlignment::Center)
            .spacing(8.0);
            return decorated(
                Column::new([
                    Widget::from(header),
                    self.branch(self.node(inner, &next, enabled, edit)),
                ])
                .main_axis_size(MainAxisSize::Min)
                .cross_axis_alignment(CrossAxisAlignment::Stretch)
                .spacing(8.0),
                pale_color(),
                8.0,
            )
            .into();
        }
        SizedBox::new().into()
    }

    fn branch(&self, child: Widget) -> Widget {
        Stack::new([
            Widget::from(
                Container::new()
                    .padding(EdgeInsets::only(16.0, 0.0, 0.0, 0.0))
                    .child(child),
            ),
            Positioned::new(Container::new().width(1.0).color(border_color()))
                .left(6.0)
                .top(0.0)
                .bottom(0.0)
                .into(),
            Positioned::new(
                Container::new()
                    .height(1.0)
                    .width(10.0)
                    .color(border_color()),
            )
            .left(6.0)
            .top(16.0)
            .into(),
        ])
        .into()
    }

    fn selector(
        &self,
        path: &[usize],
        group: bool,
        caption: &str,
        semantics: &str,
        options: Vec<String>,
        enabled: bool,
        edit: &Edit,
    ) -> Widget {
        let select = self
            .0
            .borrow_mut()
            .entry((path.to_vec(), group))
            .or_default()
            .clone();
        let options: Rc<[String]> = options.into();
        let committed = options.iter().position(|item| item == caption).unwrap_or(0);
        let edit = edit.clone();
        let path = path.to_vec();
        let choose = Rc::new(move |option: &str| {
            edit(
                &path,
                if group {
                    Change::SetOperator(if option == "and" {
                        Operator::And
                    } else {
                        Operator::Or
                    })
                } else {
                    Change::ChangeName(option.to_owned())
                },
            )
        });
        let menu = select.clone();
        let candidates = options.clone();
        let keyboard = select.clone();
        let by_key = choose.clone();
        let trigger = select.clone();
        let caption = Row::new([
            Expanded::new(label(caption)).into(),
            icon("chevron-down", 14.0, muted_color()),
        ])
        .cross_axis_alignment(CrossAxisAlignment::Center)
        .spacing(4.0);
        let style = ButtonStyle::new()
            .height(HEIGHT)
            .padding(EdgeInsets::symmetric(7.0, 0.0))
            .border_radius(6.0);
        let style = if group {
            style.fixed_size(Size::new(96.0, HEIGHT))
        } else {
            style
        };
        let button = Button::with_child(semantics, caption.into())
            .style(style)
            .enabled(enabled)
            .on_click(move || {
                if trigger.menu.is_open() {
                    trigger.menu.close();
                } else {
                    trigger.current.set(committed);
                    trigger.focus.request_focus();
                    trigger.menu.open(None);
                }
            });
        let focus = Focus::new(button)
            .node(select.focus.clone())
            .include_semantics(false)
            .on_key_event(move |node, event| {
                if !node.has_primary_focus() || !event.state.is_down() || !enabled {
                    return KeyEventResult::Ignored;
                }
                if !keyboard.menu.is_open() {
                    if matches!(
                        event.code,
                        Code::Enter
                            | Code::NumpadEnter
                            | Code::Space
                            | Code::ArrowDown
                            | Code::ArrowUp
                    ) {
                        keyboard.current.set(committed);
                        keyboard.menu.open(None);
                        return KeyEventResult::Handled;
                    }
                    return KeyEventResult::Ignored;
                }
                let current = keyboard.current.get();
                match event.code {
                    Code::ArrowDown => {
                        keyboard.current.set((current + 1) % candidates.len());
                    }
                    Code::ArrowUp => {
                        keyboard
                            .current
                            .set((current + candidates.len() - 1) % candidates.len());
                    }
                    Code::Home => {
                        keyboard.current.set(0);
                    }
                    Code::End => {
                        keyboard.current.set(candidates.len() - 1);
                    }
                    Code::Escape => {
                        keyboard.menu.close();
                    }
                    Code::Tab => {
                        keyboard.menu.close();
                        return KeyEventResult::Ignored;
                    }
                    Code::Enter | Code::NumpadEnter | Code::Space => {
                        keyboard.menu.close();
                        if let Some(option) = candidates.get(current) {
                            by_key(option);
                        }
                    }
                    _ => return KeyEventResult::Ignored,
                }
                let next = keyboard.current.get() as f32 * HEIGHT;
                let offset = keyboard.scroll.offset();
                if next < offset || next > offset + 288.0 - HEIGHT - 8.0 {
                    keyboard.scroll.jump_to(next);
                }
                KeyEventResult::Handled
            });
        RawMenuAnchor::new(select.menu.clone(), move |_, bounds| {
            let w = if group { 104.0 } else { 178.0 };
            let h = (HEIGHT * options.len() as f32 + 10.0).min(288.0);
            let x = bounds
                .anchor_rect
                .origin
                .x
                .clamp(4.0, (bounds.overlay_size.width - w - 4.0).max(4.0));
            let bottom = bounds.anchor_rect.origin.y + bounds.anchor_rect.size.height + 4.0;
            let y = if bottom + h <= bounds.overlay_size.height - 4.0 {
                bottom
            } else {
                (bounds.anchor_rect.origin.y - h - 4.0).max(4.0)
            };
            let options = options.clone();
            let choose = choose.clone();
            let menu = menu.clone();
            let region = bounds.tap_region_group_id.clone();
            let popup = Builder::new(move |_| {
                let current = menu.current.get();
                let widgets = options.iter().enumerate().map(|(index, value)| {
                    let choose = choose.clone();
                    let menu = menu.clone();
                    let value = value.clone();
                    Button::new(value.clone())
                        .style(
                            ButtonStyle::new()
                                .variant(ButtonVariant::Ghost)
                                .height(HEIGHT)
                                .alignment(Alignment::CENTER_LEFT)
                                .background(if index == current {
                                    crate::theme::rgba(244, 244, 245, 255)
                                } else {
                                    Color::TRANSPARENT
                                })
                                .padding(EdgeInsets::symmetric(8.0, 0.0))
                                .border_radius(4.0),
                        )
                        .on_click(move || {
                            menu.menu.close();
                            choose(&value);
                        })
                });
                let panel = decorated(
                    SingleChildScrollView::new(
                        Column::new(widgets)
                            .main_axis_size(MainAxisSize::Min)
                            .cross_axis_alignment(CrossAxisAlignment::Stretch),
                    )
                    .controller(menu.scroll.clone()),
                    crate::theme::white(),
                    8.0,
                )
                .height(h)
                .width(w)
                .padding(EdgeInsets::all(4.0));
                let close = menu.menu.clone();
                TapRegion::new(panel)
                    .group_id(region.clone())
                    .on_tap_outside(move |_| close.close())
                    .into()
            });
            Stack::new([Positioned::new(popup).left(x).top(y).width(w)]).into()
        })
        .child_focus_node(select.focus)
        .child(focus)
        .into()
    }
}
