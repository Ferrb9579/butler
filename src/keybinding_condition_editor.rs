//! Shared anchored When expression editor for Add and existing shortcuts.
use super::{icon, ink_color, label, muted_color};
use crate::ui::{Button, ButtonStyle, ButtonVariant};
use butler::{
    keybinding_conditions::{Change, ConditionBuilder},
    keybinding_rows::Draft,
};
use incular::{
    prelude::*,
    widgets::{MenuController, RawMenuAnchor},
};
use std::rc::Rc;
#[path = "keybinding_condition_tree.rs"]
mod tree;

#[derive(Clone)]
pub(super) struct ConditionEditor {
    draft: Signal<Draft>,
    menu: MenuController,
    condition: Signal<ConditionBuilder>,
    condition_input: TextEditingController,
    tree: tree::Tree,
}

impl ConditionEditor {
    pub(super) fn new(draft: Signal<Draft>) -> Self {
        Self {
            draft,
            menu: MenuController::new(),
            condition: Signal::new(ConditionBuilder::new(None)),
            condition_input: TextEditingController::new(),
            tree: tree::Tree::default(),
        }
    }

    pub(super) fn close(&self) {
        if self.menu.is_open() {
            self.menu.close();
        }
    }

    pub(super) fn view(&self, trigger_name: String) -> Widget {
        let draft = self.draft.get();
        let expression = draft.condition();
        let control = self.clone();
        let title = if expression.is_empty() {
            "Always".to_owned()
        } else {
            expression
        };
        let trigger = Button::with_child(
            trigger_name,
            Row::new([
                label(title, 11.0, 16.0, FontWeight::W500, muted_color()),
                icon("chevron-down", 14.0, muted_color()),
            ])
            .spacing(2.0)
            .cross_axis_alignment(CrossAxisAlignment::Center)
            .main_axis_size(MainAxisSize::Min)
            .into(),
        )
        .style(
            ButtonStyle::new()
                .height(20.0)
                .variant(ButtonVariant::Ghost)
                .background(Color::TRANSPARENT)
                .padding(EdgeInsets::symmetric(6.0, 0.0)),
        )
        .on_click(move || {
            if control.menu.is_open() {
                control.menu.close();
                return;
            }
            let builder = ConditionBuilder::new(control.draft.get().condition_node());
            control.condition_input.set_text(builder.source());
            control.condition.set(builder);
            control.menu.open(None);
        });
        let panel = self.clone();
        let closed = self.clone();
        let trigger = RawMenuAnchor::new(self.menu.clone(), move |_, placement| {
            let width = 578.0_f32.min((placement.overlay_size.width - 16.0).max(0.0));
            let x = placement
                .anchor_rect
                .origin
                .x
                .clamp(8.0, (placement.overlay_size.width - width - 8.0).max(8.0));
            let y = placement.anchor_rect.origin.y + placement.anchor_rect.size.height + 6.0;
            let room = (placement.overlay_size.height - y - 8.0).max(0.0);
            let panel = panel.clone();
            let group = placement.tap_region_group_id.clone();
            let content = Builder::new(move |_| {
                let close = panel.menu.clone();
                let menu = Container::new()
                    .width(width)
                    .constraints(Constraints::new(0.0, width, 0.0, room))
                    .padding(EdgeInsets::all(16.0))
                    .decoration(
                        BoxDecoration::new()
                            .color(crate::theme::white())
                            .border(Border::new(1.0, crate::theme::rgba(228, 228, 231, 255)))
                            .border_radius(BorderRadius::circular(8.0)),
                    )
                    .child(SingleChildScrollView::new(panel.condition_panel()));
                TapRegion::new(menu)
                    .group_id(group.clone())
                    .on_tap_outside(move |_| close.close())
                    .into()
            });
            Stack::new([Positioned::new(content).left(x).top(y).width(width)]).into()
        })
        .on_close(move || {
            let mut draft = closed.draft.get();
            draft.close_condition_editor();
            closed.draft.set(draft);
        })
        .child(trigger);
        Container::new()
            .height(24.0)
            .alignment(Alignment::CENTER_LEFT)
            .child(
                Row::new([
                    label("When", 12.0, 12.0, FontWeight::W400, muted_color()),
                    trigger.into(),
                ])
                .cross_axis_alignment(CrossAxisAlignment::Center)
                .spacing(6.0),
            )
            .into()
    }

    fn condition_panel(&self) -> Widget {
        let edit = self.clone();
        let add = self.clone();
        let group = self.clone();
        let button = |name, click: Rc<dyn Fn()>| -> Widget {
            Button::new(name)
                .style(ButtonStyle::new().height(26.0))
                .on_click(move || click())
                .into()
        };
        let controls = Row::new([
            label("When", 14.0, 20.0, FontWeight::W500, ink_color()),
            button(
                "Condition",
                Rc::new(move || add.edit_condition(Some(false))),
            ),
            button("Group", Rc::new(move || group.edit_condition(Some(true)))),
        ])
        .cross_axis_alignment(CrossAxisAlignment::Center)
        .spacing(8.0);
        let input = EditableText::new(self.condition_input.clone())
            .center_single_line_vertically(true)
            .style(
                crate::typography::interface()
                    .font_size(12.0)
                    .line_height_absolute(18.0),
            )
            .placeholder("Always")
            .on_changed(move |text| {
                let mut builder = edit.condition.get();
                builder.set_source(text.to_owned());
                let mut draft = edit.draft.get();
                draft.set_condition(builder.source());
                edit.draft.set(draft);
                edit.condition.set(builder);
            });
        let input = Container::new()
            .height(28.0)
            .padding(EdgeInsets::symmetric(8.0, 2.0))
            .decoration(
                BoxDecoration::new()
                    .color(crate::theme::white())
                    .border(Border::new(1.0, crate::theme::rgba(212, 212, 216, 255)))
                    .border_radius(BorderRadius::circular(6.0)),
            )
            .child(Widget::from(input).accessibility_label("When expression"));
        let mut items = vec![controls.into(), input.into()];
        let condition = self.condition.get();
        if !condition.is_valid() {
            items.push(label(
                "Use variables with !, &&, ||, and parentheses.",
                12.0,
                16.0,
                FontWeight::W400,
                crate::ui::destructive_color(),
            ));
        } else if !condition.unknown_names().is_empty() {
            items.push(label(
                format!(
                    "Unknown variables: {}",
                    condition.unknown_names().join(", ")
                ),
                12.0,
                16.0,
                FontWeight::W400,
                muted_color(),
            ));
        }
        if let Some(value) = condition.value() {
            let visual = self.clone();
            items.push(self.tree.view(
                value,
                condition.is_valid(),
                Rc::new(move |address, change| {
                    visual.edit_tree(address, change);
                }),
            ));
        } else if condition.is_valid() {
            let add = self.clone();
            let group = self.clone();
            items.push(
                Container::new()
                    .padding(EdgeInsets::all(12.0))
                    .decoration(
                        BoxDecoration::new()
                            .color(crate::theme::rgba(244, 244, 245, 38))
                            .border(Border::new(1.0, crate::theme::rgba(228, 228, 231, 204)))
                            .border_radius(BorderRadius::circular(6.0)),
                    )
                    .child(
                        Wrap::new([
                            button(
                                "Condition",
                                Rc::new(move || add.edit_condition(Some(false))),
                            ),
                            button("Group", Rc::new(move || group.edit_condition(Some(true)))),
                        ])
                        .spacing(8.0)
                        .run_spacing(8.0),
                    )
                    .into(),
            );
        }
        if !condition.is_valid() {
            items.push(label(
                "Fix the expression above to continue editing visually.",
                12.0,
                16.0,
                FontWeight::W400,
                crate::ui::destructive_color(),
            ));
        }
        Column::new(items)
            .cross_axis_alignment(CrossAxisAlignment::Stretch)
            .main_axis_size(MainAxisSize::Min)
            .spacing(8.0)
            .into()
    }

    fn edit_tree(&self, address: &[usize], change: Change) {
        let mut condition = self.condition.get();
        if condition.edit(address, change) {
            self.publish_tree(condition);
        }
    }

    fn publish_tree(&self, condition: ConditionBuilder) {
        self.condition_input.set_text(condition.source());
        let mut draft = self.draft.get();
        draft.set_condition(condition.source());
        self.draft.set(draft);
        self.condition.set(condition);
    }

    fn edit_condition(&self, group: Option<bool>) {
        let mut builder = self.condition.get();
        let changed = if let Some(group) = group {
            builder.append_at_root(group)
        } else {
            builder.edit(&[], Change::Remove)
        };
        if changed {
            self.publish_tree(builder);
        }
    }
}
