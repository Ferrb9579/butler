//! T3 v0.1.11's Changes comparison ref picker, using local tracking refs only.
use crate::{
    empty_workspace::{ink_color, muted_color, page_color, rule_color, white_color},
    settings_icons::icon,
    ui::{Button, ButtonStyle, ButtonVariant},
};
use butler::workspace_branch::{ComparisonRef, ComparisonRefs};
use incular::{
    prelude::*,
    widgets::{MenuController, RawMenuAnchor},
};
use std::{collections::BTreeMap, rc::Rc};

#[derive(Clone, Debug, Eq, PartialEq)]
struct Choice {
    label: String,
    local: Option<ComparisonRef>,
    remote: Option<ComparisonRef>,
}

impl Choice {
    fn selected_value(&self, current: Option<&str>) -> Option<String> {
        self.remote
            .as_ref()
            .filter(|r| Some(r.full.as_str()) == current || Some(r.name.as_str()) == current)
            .or(self.local.as_ref())
            .or(self.remote.as_ref())
            .map(|target| target.full.clone())
    }

    fn matches(&self, needle: &str) -> bool {
        self.label.to_lowercase().contains(needle)
            || self
                .local
                .as_ref()
                .is_some_and(|r| r.name.to_lowercase().contains(needle))
            || self
                .remote
                .as_ref()
                .is_some_and(|r| r.name.to_lowercase().contains(needle))
    }
}

fn choices(refs: &ComparisonRefs) -> Vec<Choice> {
    let mut remote_groups = BTreeMap::<String, Vec<usize>>::new();
    for (index, reference) in refs.remote.iter().enumerate() {
        let short = reference
            .name
            .split_once('/')
            .map_or(reference.name.as_str(), |(_, branch)| branch);
        remote_groups
            .entry(short.to_owned())
            .or_default()
            .push(index);
    }
    let mut claimed = vec![false; refs.remote.len()];
    let mut options = Vec::new();
    for local in &refs.local {
        let index = remote_groups
            .get(&local.name)
            .and_then(|matches| {
                matches
                    .iter()
                    .find(|i| refs.remote[**i].remote.as_deref() == Some("origin"))
                    .or_else(|| matches.first())
            })
            .copied();
        let remote = index.map(|i| {
            claimed[i] = true;
            refs.remote[i].clone()
        });
        options.push(Choice {
            label: local.name.clone(),
            local: Some(local.clone()),
            remote,
        });
    }
    options.extend(
        refs.remote
            .iter()
            .zip(claimed)
            .filter_map(|(reference, taken)| {
                (!taken).then(|| Choice {
                    label: reference.name.clone(),
                    local: None,
                    remote: Some(reference.clone()),
                })
            }),
    );
    options
}

fn matches(items: &[Choice], query: &str) -> Vec<Option<Choice>> {
    let query = query.trim().to_lowercase();
    let mut output = Vec::new();
    if query.is_empty() {
        output.push(None);
    }
    output.extend(
        items
            .iter()
            .filter(|item| item.matches(&query))
            .take(200)
            .cloned()
            .map(Some),
    );
    output
}

fn short_ref(value: &str) -> &str {
    value
        .strip_prefix("refs/heads/")
        .or_else(|| value.strip_prefix("refs/remotes/"))
        .unwrap_or(value)
}

#[derive(Clone)]
pub struct BaseMenu {
    menu: MenuController,
    editor: TextEditingController,
    focus: FocusNode,
    query: Signal<String>,
    active: Signal<usize>,
    scroll: ScrollController,
}

impl BaseMenu {
    pub fn new() -> Self {
        Self {
            menu: MenuController::new(),
            editor: TextEditingController::new(),
            focus: FocusNode::new(),
            query: Signal::new(String::new()),
            active: Signal::new(0),
            scroll: ScrollController::new(),
        }
    }

    pub fn close(&self) {
        self.menu.close();
    }

    pub fn view(
        &self,
        refs: &ComparisonRefs,
        selected: Option<&str>,
        width: f32,
        choose: Rc<dyn Fn(Option<String>)>,
    ) -> Widget {
        let current = selected
            .map(short_ref)
            .or_else(|| refs.automatic.as_deref().map(short_ref))
            .unwrap_or("Automatic");
        let style = crate::typography::interface()
            .font_size(12.0)
            .line_height_absolute(16.0)
            .color(muted_color());
        let measured = incular::text::TextPainter::compute_max_intrinsic_width(
            TextSpan::new(current).style(style.clone()),
            TextDirection::Ltr,
            0.0,
            f32::INFINITY,
        )
        .unwrap_or_default();
        let width = (measured.ceil() + 29.0).clamp(36.0, width.max(36.0));
        let label = format!("Change comparison target. Currently {current}");
        let child: Widget = Row::new([
            Expanded::new(
                Text::new(current)
                    .style(style)
                    .soft_wrap(false)
                    .max_lines(Some(1))
                    .overflow(TextOverflow::Ellipsis),
            )
            .into(),
            icon("chevron-down", 14.0, muted_color()),
        ])
        .spacing(2.0)
        .cross_axis_alignment(CrossAxisAlignment::Center)
        .into();
        let toggle = self.clone();
        let trigger = Button::with_child(label, child)
            .style(
                ButtonStyle::new()
                    .variant(ButtonVariant::Ghost)
                    .fixed_size(Size::new(width, 24.0))
                    .padding(EdgeInsets::only(7.0, 0.0, 5.0, 0.0))
                    .background(Color::TRANSPARENT)
                    .alignment(Alignment::CENTER_LEFT),
            )
            .on_click(move || {
                if toggle.menu.is_open() {
                    toggle.menu.close();
                } else {
                    toggle.editor.clear();
                    toggle.query.set(String::new());
                    toggle.active.set(0);
                    toggle.scroll.jump_to(0.0);
                    toggle.menu.open(None);
                }
            });
        let show = self.clone();
        let options = Rc::new(choices(refs));
        let selected = selected.map(str::to_owned);
        RawMenuAnchor::new(self.menu.clone(), move |_, anchor| {
            let (menu, rows, value, apply) = (
                show.clone(),
                options.clone(),
                selected.clone(),
                choose.clone(),
            );
            let body =
                Builder::new(move |_| menu.popup(rows.clone(), value.clone(), apply.clone()));
            let body = TapRegion::new(body).group_id(anchor.tap_region_group_id.clone());
            let left = anchor
                .anchor_rect
                .origin
                .x
                .clamp(4.0, (anchor.overlay_size.width - 292.0).max(4.0));
            let top = (anchor.anchor_rect.origin.y + anchor.anchor_rect.size.height + 4.0)
                .min((anchor.overlay_size.height - 330.0).max(4.0));
            Stack::new([Positioned::new(body).left(left).top(top).width(288.0)]).into()
        })
        .child(trigger)
        .into()
    }

    fn highlight(&self, index: usize) {
        self.active.set(index);
        let top = index as f32 * 28.0;
        let offset = self.scroll.offset();
        if top < offset {
            self.scroll.jump_to(top);
        } else if top + 28.0 > offset + 256.0 {
            self.scroll.jump_to(top + 28.0 - 256.0);
        }
    }

    fn popup(
        &self,
        items: Rc<Vec<Choice>>,
        selected: Option<String>,
        choose: Rc<dyn Fn(Option<String>)>,
    ) -> Widget {
        let rows = matches(&items, &self.query.get());
        let index = self.active.get().min(rows.len().saturating_sub(1));
        let changed = self.clone();
        let keys = self.clone();
        let key_selected = selected.clone();
        let key_choose = choose.clone();
        let search = KeyboardListener::new(
            Widget::from(
                EditableText::new(self.editor.clone())
                    .center_single_line_vertically(true)
                    .focus_node(self.focus.clone())
                    .autofocus(true)
                    .placeholder("Search refs...")
                    .placeholder_color(muted_color())
                    .style(
                        crate::typography::interface()
                            .font_size(14.0)
                            .line_height_absolute(20.0)
                            .color(ink_color()),
                    )
                    .on_changed(move |query| {
                        changed.query.set(query.to_owned());
                        changed.active.set(0);
                        changed.scroll.jump_to(0.0);
                    }),
            )
            .accessibility_label("Search refs..."),
        )
        .include_semantics(false)
        .on_key(move |event| {
            if !event.state.is_down()
                || event.is_composing
                || keys.editor.composing().is_some()
                || event.modifiers.ctrl()
                || event.modifiers.meta()
                || event.modifiers.alt()
                || event.modifiers.shift()
            {
                return false;
            }
            let rows = matches(&items, &keys.query.get());
            let current = keys.active.get().min(rows.len().saturating_sub(1));
            match event.code {
                Code::ArrowDown if !rows.is_empty() => {
                    keys.highlight((current + 1).min(rows.len() - 1));
                    true
                }
                Code::ArrowUp if !rows.is_empty() => {
                    keys.highlight(current.saturating_sub(1));
                    true
                }
                Code::Enter if !rows.is_empty() => {
                    key_choose(
                        rows[current]
                            .as_ref()
                            .and_then(|item| item.selected_value(key_selected.as_deref())),
                    );
                    keys.menu.close();
                    true
                }
                Code::Escape => {
                    keys.menu.close();
                    true
                }
                _ => false,
            }
        });
        let header = Row::new([
            Expanded::new(crate::empty_workspace::label(
                "BRANCH",
                9.0,
                FontWeight::W500,
                muted_color(),
            ))
            .into(),
            crate::empty_workspace::label("REMOTE", 9.0, FontWeight::W500, muted_color()),
        ])
        .cross_axis_alignment(CrossAxisAlignment::Center);
        let mut list: Vec<Widget> = Vec::new();
        for (pos, row) in rows.into_iter().enumerate() {
            let caption = row.as_ref().map_or("Automatic", |choice| &choice.label);
            let id = row
                .as_ref()
                .and_then(|c| c.selected_value(selected.as_deref()));
            let checked = match (&id, &selected) {
                (None, None) => true,
                (Some(a), Some(b)) => a == b || short_ref(a) == b,
                _ => false,
            };
            let mut columns: Vec<Widget> = vec![
                if checked {
                    icon("check", 12.0, ink_color())
                } else {
                    SizedBox::new().width(12.0).into()
                },
                Expanded::new(
                    Text::new(caption)
                        .style(
                            crate::typography::interface()
                                .font_size(14.0)
                                .color(ink_color()),
                        )
                        .soft_wrap(false)
                        .max_lines(Some(1))
                        .overflow(TextOverflow::Ellipsis),
                )
                .into(),
            ];
            let row_menu = self.menu.clone();
            let activate = choose.clone();
            let label = format!("Compare with {caption}");
            let body = Row::new(columns.drain(..))
                .spacing(8.0)
                .cross_axis_alignment(CrossAxisAlignment::Center);
            let mut cells = vec![Widget::from(Expanded::new(
                Button::with_child(label, body.into())
                    .style(
                        ButtonStyle::new()
                            .variant(ButtonVariant::Ghost)
                            .height(28.0)
                            .padding(EdgeInsets::symmetric(8.0, 0.0))
                            .background(if pos == index {
                                crate::theme::rgba(244, 244, 245, 255)
                            } else {
                                Color::TRANSPARENT
                            })
                            .border_radius(4.0)
                            .alignment(Alignment::CENTER_LEFT),
                    )
                    .on_click(move || {
                        activate(id.clone());
                        row_menu.close();
                    }),
            ))];
            if let Some(choice) = row {
                match (choice.local, choice.remote) {
                    (Some(local), Some(remote)) => {
                        let chosen_remote = selected
                            .as_deref()
                            .is_some_and(|s| s == remote.full || s == remote.name);
                        let value = if chosen_remote {
                            local.full
                        } else {
                            remote.full
                        };
                        let activate = choose.clone();
                        let rail = Container::new()
                            .width(26.0)
                            .height(14.0)
                            .padding(EdgeInsets::all(1.0))
                            .decoration(
                                BoxDecoration::new()
                                    .color(if chosen_remote {
                                        crate::theme::rgba(27, 78, 216, 255)
                                    } else {
                                        rule_color()
                                    })
                                    .border_radius(BorderRadius::circular(7.0)),
                            )
                            .alignment(if chosen_remote {
                                Alignment::CENTER_RIGHT
                            } else {
                                Alignment::CENTER_LEFT
                            })
                            .child(
                                Container::new().width(12.0).height(12.0).decoration(
                                    BoxDecoration::new()
                                        .color(white_color())
                                        .border_radius(BorderRadius::circular(6.0)),
                                ),
                            );
                        let name = format!("Use remote version of {}", choice.label);
                        cells.push(
                            Widget::from(
                                Button::with_child(&name, rail.into())
                                    .style(
                                        ButtonStyle::new()
                                            .variant(ButtonVariant::Ghost)
                                            .fixed_size(Size::new(40.0, 28.0))
                                            .background(Color::TRANSPARENT)
                                            .padding(EdgeInsets::ZERO),
                                    )
                                    .on_click(move || activate(Some(value.clone()))),
                            )
                            .semantics(
                                incular::widgets::internal::ExplicitSemantics::new(
                                    SemanticRole::Switch,
                                )
                                .label(name)
                                .state(SemanticState {
                                    toggled: Some(chosen_remote),
                                    ..Default::default()
                                }),
                            ),
                        );
                    }
                    (None, Some(_)) => cells.push(
                        Container::new()
                            .width(40.0)
                            .alignment(Alignment::CENTER)
                            .child(icon("check", 12.0, muted_color()))
                            .into(),
                    ),
                    _ => (),
                }
            }
            list.push(
                Row::new(cells)
                    .cross_axis_alignment(CrossAxisAlignment::Center)
                    .into(),
            );
        }
        if list.is_empty() {
            list.push(
                Container::new()
                    .height(32.0)
                    .padding(EdgeInsets::symmetric(8.0, 0.0))
                    .alignment(Alignment::CENTER_LEFT)
                    .child(crate::empty_workspace::label(
                        "No matching refs.",
                        14.0,
                        FontWeight::W400,
                        muted_color(),
                    ))
                    .into(),
            );
        }
        let height = ((list.len() as f32) * 28.0).clamp(32.0, 256.0);
        let separator = || Container::new().height(1.0).color(rule_color()).into();
        Container::new()
            .decoration(
                BoxDecoration::new()
                    .color(page_color())
                    .border(Border::new(1.0, rule_color()))
                    .border_radius(BorderRadius::circular(8.0)),
            )
            .child(
                Column::new([
                    Widget::from(
                        Container::new()
                            .height(36.0)
                            .alignment(Alignment::CENTER_LEFT)
                            .padding(EdgeInsets::symmetric(10.0, 0.0))
                            .child(search),
                    ),
                    separator(),
                    Container::new()
                        .height(25.0)
                        .padding(EdgeInsets::only(28.0, 0.0, 15.0, 0.0))
                        .child(header)
                        .into(),
                    separator(),
                    Container::new()
                        .height(height + 8.0)
                        .padding(EdgeInsets::all(4.0))
                        .child(
                            SingleChildScrollView::new(
                                Column::new(list).cross_axis_alignment(CrossAxisAlignment::Stretch),
                            )
                            .controller(self.scroll.clone()),
                        )
                        .into(),
                ])
                .main_axis_size(MainAxisSize::Min)
                .cross_axis_alignment(CrossAxisAlignment::Stretch),
            )
            .into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(name: &str, remote: Option<&str>) -> ComparisonRef {
        ComparisonRef {
            name: name.into(),
            full: format!(
                "refs/{}/{name}",
                if remote.is_some() { "remotes" } else { "heads" }
            ),
            remote: remote.map(str::to_owned),
        }
    }

    #[test]
    fn origin_pairs_with_local_and_other_cached_remotes_remain_distinct() {
        let refs = ComparisonRefs {
            head: "me".into(),
            automatic: None,
            local: vec![sample("stable", None)],
            remote: vec![
                sample("fork/stable", Some("fork")),
                sample("origin/stable", Some("origin")),
            ],
        };
        let values = choices(&refs);
        assert_eq!(
            values[0].selected_value(None).as_deref(),
            Some("refs/heads/stable")
        );
        assert_eq!(
            values[0]
                .selected_value(Some("refs/remotes/origin/stable"))
                .as_deref(),
            Some("refs/remotes/origin/stable")
        );
        assert_eq!(values[1].label, "fork/stable");
        let found = matches(&values, " ORIGIN ");
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].as_ref().unwrap().label, "stable");
    }
}
