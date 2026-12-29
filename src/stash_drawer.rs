//! The stash above the message box: the tab that counts it and its list.
//! Reference: T3 Code v0.1.11 ComposerStashBadge.tsx and ComposerStashMenu.tsx.

use crate::{
    archive_settings::elapsed,
    composer_menu::framed,
    empty_workspace::{ink_color, muted_color, rule_color, white_color},
    settings_icons::icon,
    typography,
    ui::{Button, ButtonStyle, ButtonVariant},
};
use butler::stash::{Prompt, Stash};
use incular::{prelude::*, widgets::MouseRegion};
use std::{
    cell::RefCell,
    path::{Path, PathBuf},
    rc::Rc,
};
use uuid::Uuid;

const ROW: f32 = 32.0;
const HIGHEST: f32 = 240.0;

/// What a click or a key in the list asks for.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Choice {
    Restore(Uuid),
    Delete(Uuid),
}

#[derive(Clone)]
pub struct StashDrawer {
    stash: Rc<RefCell<Stash>>,
    open: Signal<bool>,
    marked: Signal<usize>,
    revision: Signal<u64>,
    scroll: ScrollController,
}

fn words(text: &str, color: Color) -> Widget {
    Text::new(text)
        .style(
            typography::interface()
                .font_size(13.0)
                .line_height_absolute(18.0)
                .color(color),
        )
        .max_lines(Some(1))
        .overflow(TextOverflow::Ellipsis)
        .into()
}

impl StashDrawer {
    pub fn new(profile: Option<&Path>) -> Self {
        let stash = Stash::load(profile).unwrap_or_else(|error| {
            // Nothing is written until this is mended, or the file is lost.
            eprintln!("Butler: {error}");
            Stash::default()
        });
        Self {
            stash: Rc::new(RefCell::new(stash)),
            open: Signal::new(false),
            marked: Signal::new(0),
            revision: Signal::new(0),
            scroll: ScrollController::new(),
        }
    }

    fn changed(&self) {
        self.revision.update(|count| *count = count.wrapping_add(1));
        let count = self.stash.borrow().prompts().len();
        self.marked
            .set(self.marked.get().min(count.saturating_sub(1)));
        if count == 0 {
            self.open.set(false);
        }
    }

    pub fn toggle(&self) {
        self.marked.set(0);
        self.open.set(!self.open.get());
    }

    pub fn close(&self) {
        self.open.set(false);
    }

    /// The one prompt that is there, which the shortcut brings straight back.
    pub fn only(&self) -> Option<Uuid> {
        match self.stash.borrow().prompts() {
            [prompt] => Some(prompt.id),
            _ => None,
        }
    }

    /// `Ok` holds the pictures of a prompt that had to make room.
    pub fn add(&self, text: String, images: Vec<PathBuf>) -> Result<Vec<PathBuf>, String> {
        let dropped = self
            .stash
            .borrow_mut()
            .add(Prompt {
                id: Uuid::new_v4(),
                created_at_millis: crate::agent_chat::now(),
                text,
                images,
            })
            .map_err(|error| error.to_string())?;
        self.changed();
        Ok(dropped.map(|prompt| prompt.images).unwrap_or_default())
    }

    pub fn take(&self, id: Uuid) -> Result<Option<Prompt>, String> {
        let taken = self
            .stash
            .borrow_mut()
            .take(id)
            .map_err(|error| error.to_string())?;
        self.changed();
        Ok(taken)
    }

    /// The keys of the open list. `None` leaves the key to the message box;
    /// `Some(None)` used it up.
    pub fn key(&self, event: &KeyboardEvent) -> Option<Option<Choice>> {
        if !self.open.get() || !event.state.is_down() {
            return None;
        }
        let count = self.stash.borrow().prompts().len();
        let marked = self.marked.get().min(count.saturating_sub(1));
        let id = self
            .stash
            .borrow()
            .prompts()
            .get(marked)
            .map(|prompt| prompt.id);
        let command = event.modifiers.ctrl() || event.modifiers.meta();
        match event.code {
            Code::Escape => self.close(),
            Code::ArrowDown if count > 0 => self.mark((marked + 1) % count),
            Code::ArrowUp if count > 0 => self.mark((marked + count - 1) % count),
            Code::Enter if !command && !event.modifiers.shift() => {
                return Some(id.map(Choice::Restore));
            }
            Code::Backspace if command => return Some(id.map(Choice::Delete)),
            _ => return None,
        };
        Some(None)
    }

    fn mark(&self, index: usize) {
        self.marked.set(index);
        #[expect(clippy::cast_precision_loss, reason = "a stash holds twenty")]
        let top = index as f32 * ROW;
        if self.scroll.has_clients() {
            let shown = self.scroll.offset();
            let bottom = top + ROW - (HIGHEST - ROW);
            if top < shown {
                self.scroll.jump_to(top);
            } else if bottom > shown {
                self.scroll.jump_to(bottom);
            }
        }
    }

    /// The tab, or the list when it is open.
    pub fn view(
        &self,
        choose: &Rc<dyn Fn(Choice)>,
        shortcut: &str,
        box_focus: &FocusNode,
    ) -> Option<Widget> {
        self.revision.get();
        let stash = self.stash.borrow();
        let count = stash.prompts().len();
        if !self.open.get() {
            return (count > 0).then(|| self.tab(count, box_focus.clone()));
        }
        let marked = self.marked.get();
        let now = crate::agent_chat::now();
        let rows: Vec<Widget> = stash
            .prompts()
            .iter()
            .enumerate()
            .map(|(index, prompt)| self.row(index, prompt, index == marked, now, choose))
            .collect();
        #[expect(clippy::cast_precision_loss, reason = "a stash holds twenty")]
        let height = (rows.len().max(1) as f32 * ROW).min(HIGHEST - ROW);
        let list: Widget = if rows.is_empty() {
            Container::new()
                .height(ROW)
                .padding(EdgeInsets::symmetric(12.0, 0.0))
                .alignment(Alignment::CENTER_LEFT)
                .child(words(
                    &format!(
                        "Nothing stashed yet. Press {shortcut} with a prompt in the composer to stash it."
                    ),
                    muted_color(),
                ))
                .into()
        } else {
            SingleChildScrollView::new(
                Column::new(rows)
                    .main_axis_size(MainAxisSize::Min)
                    .cross_axis_alignment(CrossAxisAlignment::Stretch),
            )
            .controller(self.scroll.clone())
            .into()
        };
        let close = self.clone();
        let head = Button::with_child(
            "Close stash",
            Row::new([
                icon("bookmark", 14.0, muted_color()),
                Expanded::new(words("Stash", muted_color())).into(),
                words(&count.to_string(), muted_color()),
                icon("chevron-down", 14.0, muted_color()),
            ])
            .spacing(8.0)
            .cross_axis_alignment(CrossAxisAlignment::Center)
            .into(),
        )
        .style(
            ButtonStyle::new()
                .variant(ButtonVariant::Ghost)
                .background(Color::TRANSPARENT)
                .height(ROW)
                .padding(EdgeInsets::symmetric(12.0, 0.0)),
        )
        .on_click(move || close.close());
        Some(framed(
            Column::new([
                Widget::from(head),
                Container::new().height(height).child(list).into(),
            ])
            .cross_axis_alignment(CrossAxisAlignment::Stretch)
            .into(),
            ROW + height,
        ))
    }

    fn tab(&self, count: usize, box_focus: FocusNode) -> Widget {
        let open = self.clone();
        let tab = Button::with_child(
            format!("Stashed prompts: {count}. Open stash."),
            Row::new([
                icon("bookmark", 14.0, muted_color()),
                words(&count.to_string(), muted_color()),
            ])
            .spacing(6.0)
            .main_axis_size(MainAxisSize::Min)
            .cross_axis_alignment(CrossAxisAlignment::Center)
            .into(),
        )
        .style(
            ButtonStyle::new()
                .variant(ButtonVariant::Ghost)
                .background(Color::TRANSPARENT)
                .height(28.0)
                .padding(EdgeInsets::symmetric(10.0, 0.0)),
        )
        .on_click(move || {
            open.toggle();
            // The list is worked from the message box.
            box_focus.request_focus();
        });
        Row::new([
            Widget::from(Spacer::new()),
            Container::new()
                .decoration(
                    BoxDecoration::new()
                        .color(white_color())
                        .border(Border::new(1.0, rule_color()))
                        .border_radius(BorderRadius::vertical(
                            Radius::circular(12.0),
                            Radius::ZERO,
                        )),
                )
                .child(tab)
                .into(),
        ])
        .into()
    }

    fn row(
        &self,
        index: usize,
        prompt: &Prompt,
        marked: bool,
        now: u64,
        choose: &Rc<dyn Fn(Choice)>,
    ) -> Widget {
        let (id, snippet) = (prompt.id, prompt.snippet());
        let restore = choose.clone();
        let mut line = vec![
            icon("file-text", 14.0, muted_color()),
            Expanded::new(words(&snippet, ink_color())).into(),
        ];
        if !prompt.text.trim().is_empty() && !prompt.images.is_empty() {
            line.extend([
                icon("image", 12.0, muted_color()),
                words(&prompt.images.len().to_string(), muted_color()),
            ]);
        }
        line.push(words(
            &elapsed(now, prompt.created_at_millis),
            muted_color(),
        ));
        let main = Button::with_child(
            format!("Restore stashed prompt: {snippet}"),
            Row::new(line)
                .spacing(8.0)
                .cross_axis_alignment(CrossAxisAlignment::Center)
                .into(),
        )
        .style(
            ButtonStyle::new()
                .variant(ButtonVariant::Ghost)
                .background(Color::TRANSPARENT)
                .height(ROW)
                .padding(EdgeInsets::only(12.0, 0.0, 4.0, 0.0)),
        )
        .on_click(move || restore(Choice::Restore(id)));
        let delete = choose.clone();
        let remove = Button::with_child("Delete stashed prompt", icon("x", 14.0, muted_color()))
            .style(
                ButtonStyle::new()
                    .variant(ButtonVariant::Ghost)
                    .background(Color::TRANSPARENT)
                    .fixed_size(Size::new(24.0, 24.0))
                    .padding(EdgeInsets::ZERO)
                    .border_radius(6.0),
            )
            .on_click(move || delete(Choice::Delete(id)));
        let mark = self.marked.clone();
        MouseRegion::new(
            Container::new()
                .height(ROW)
                .padding(EdgeInsets::only(0.0, 0.0, 8.0, 0.0))
                .color(if marked {
                    crate::theme::rgba(244, 244, 245, 255)
                } else {
                    Color::TRANSPARENT
                })
                .child(
                    Row::new([Widget::from(Expanded::new(main)), remove.into()])
                        .cross_axis_alignment(CrossAxisAlignment::Center),
                ),
        )
        .opaque(false)
        // Only a moved pointer marks a row: the list may open under a still one.
        .on_hover(move |_| {
            mark.set(index);
        })
        .into()
    }
}
