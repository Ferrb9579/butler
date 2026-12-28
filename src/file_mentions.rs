//! File mention serialization matching T3 v0.1.11 composerTrigger.ts.
use std::path::Path;

/// Produces a Markdown file chip reference from an anchored relative path.
/// This is draft text only; it never opens a file or sends a message.
pub fn serialize(path: &Path) -> Option<String> {
    let path = path.to_str()?;
    let basename = path
        .rsplit(['/', '\\'])
        .next()
        .filter(|name| !name.is_empty())?;
    let mut label = String::with_capacity(basename.len());
    for ch in basename.chars() {
        if matches!(ch, '\\' | '[' | ']' | '*' | '_') {
            label.push('\\');
        }
        label.push(ch);
    }
    use std::fmt::Write;
    let mut destination = String::with_capacity(path.len());
    // This is encodeURI with T3's extra escapes for parentheses, hash,
    // question mark and backslash. Escape UTF-8 bytes, not Unicode scalars.
    for byte in path.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.!~*';,/:@&=+$".contains(&byte) {
            destination.push(char::from(byte));
        } else {
            let _ = write!(&mut destination, "%{byte:02X}");
        }
    }
    Some(format!("[{label}]({destination})"))
}

pub fn append(text: &str, mention: &str, max_bytes: usize) -> Option<String> {
    let boundary = text.chars().last().is_some_and(|ch| !ch.is_whitespace());
    if text
        .len()
        .checked_add(mention.len())?
        .checked_add(1 + usize::from(boundary))?
        > max_bytes
    {
        return None;
    }
    let gap = if boundary { " " } else { "" };
    Some(format!("{text}{gap}{mention} "))
}

use crate::{
    composer_drafts::{self, Editor},
    empty_workspace::{page_color, rule_color},
    thread_details::ClipboardWriter,
    typography,
    ui::{Button, ButtonStyle, ButtonVariant},
};
use incular::{
    prelude::*,
    widgets::{HitTestBehavior, Listener, MenuController, RawMenuAnchor},
};

#[derive(Clone)]
pub struct Actions {
    clipboard: ClipboardWriter,
    draft: Option<Editor>,
}

impl Actions {
    pub fn new(clipboard: ClipboardWriter, draft: Option<Editor>) -> Self {
        Self { clipboard, draft }
    }

    pub fn row(&self, row: Widget, path: &Path) -> Widget {
        let Some(mention) = serialize(path) else {
            return row;
        };
        let focus = FocusNode::new();
        let menu = MenuController::new();
        let close = menu.clone();
        let actions = self.clone();
        RawMenuAnchor::new(menu, move |_, layout| {
            const WIDTH: f32 = 156.0;
            const ROW_HEIGHT: f32 = 26.0;
            const PADDING: f32 = 4.0;
            const BORDER: f32 = 1.0;
            // The decoration border participates in Incular's internal layout.
            const INSET: f32 = PADDING + BORDER;
            const HEIGHT: f32 = 2.0 * (ROW_HEIGHT + INSET);
            let point = layout
                .position
                .unwrap_or(Offset::new(0.0, layout.anchor_rect.size.height));
            let x = (layout.anchor_rect.origin.x + point.x)
                .clamp(4.0, (layout.overlay_size.width - WIDTH - 4.0).max(4.0));
            let y = (layout.anchor_rect.origin.y + point.y)
                .clamp(4.0, (layout.overlay_size.height - HEIGHT - 4.0).max(4.0));
            let styling = || {
                ButtonStyle::new()
                    .variant(ButtonVariant::Ghost)
                    .fixed_size(Size::new(WIDTH - 2.0 * INSET, ROW_HEIGHT))
                    .padding(EdgeInsets::symmetric(8.0, 0.0))
                    .alignment(Alignment::CENTER_LEFT)
                    .border_radius(4.0)
                    .text_style(
                        typography::interface()
                            .font_size(13.0)
                            .line_height_absolute(20.0),
                    )
            };
            let done = close.clone();
            let clipboard = actions.clipboard.clone();
            let copy_text = mention.clone();
            let copy = Button::new("Copy mention")
                .style(styling())
                .on_click(move || {
                    done.close();
                    clipboard.write(copy_text.clone());
                });
            let draft = actions.draft.clone();
            let insert = mention.clone();
            let done = close.clone();
            let add = Button::new("Add to chat")
                .style(styling())
                .enabled(draft.is_some())
                .on_click(move || {
                    let Some(editor) = &draft else {
                        return;
                    };
                    if editor.controller.preedit().is_some()
                        || editor.controller.composing().is_some()
                    {
                        return;
                    }
                    if let Some(next) = append(
                        &editor.controller.text(),
                        &insert,
                        composer_drafts::MAX_TEXT_BYTES,
                    ) {
                        let end = next.len();
                        editor.controller.set_value(
                            TextEditingValue::new(next.clone())
                                .with_selection(TextSelection::collapsed(end)),
                        );
                        editor.changed(&next);
                        done.close();
                        editor.focus.request_focus();
                    }
                });
            let panel = Container::new()
                .width(WIDTH)
                .height(HEIGHT)
                .padding(EdgeInsets::all(PADDING))
                .decoration(
                    BoxDecoration::new()
                        .color(page_color())
                        .border(Border::new(BORDER, rule_color()))
                        .border_radius(BorderRadius::circular(8.0)),
                )
                .child(
                    Column::new([Widget::from(copy), add.into()]).main_axis_size(MainAxisSize::Min),
                );
            let dismiss = close.clone();
            let panel = TapRegion::new(panel)
                .group_id(layout.tap_region_group_id.clone())
                .on_tap_outside(move |_| dismiss.close());
            Stack::new([Positioned::new(panel).left(x).top(y).width(WIDTH)]).into()
        })
        .child(Focus::new(row).node(focus.clone()))
        .child_focus_node(focus)
        .builder(|_, menu, row| {
            let menu = menu.clone();
            Listener::new(row.expect("file explorer row"))
                .behavior(HitTestBehavior::Opaque)
                .on_pointer_down(move |press| {
                    if press.button == Some(SECONDARY_POINTER_BUTTON) {
                        menu.open(Some(press.local_position));
                    }
                })
                .into()
        })
        .into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn serializes_a_relative_chip_with_the_reference_label_and_uri_rules() {
        assert_eq!(
            serialize(Path::new("src/__init__.py")).as_deref(),
            Some(r"[\_\_init\_\_.py](src/__init__.py)")
        );
        assert_eq!(
            serialize(Path::new("src/[new] (é)#?.rs")).as_deref(),
            Some(r"[\[new\] (é)#?.rs](src/%5Bnew%5D%20%28%C3%A9%29%23%3F.rs)")
        );
        assert_eq!(
            serialize(Path::new(r"nested\note.txt")).as_deref(),
            Some("[note.txt](nested%5Cnote.txt)")
        );
    }

    #[test]
    fn adds_a_space_only_at_a_missing_boundary_and_preserves_existing_draft() {
        assert_eq!(
            append("Check", "[notes](notes)", 128).as_deref(),
            Some("Check [notes](notes) ")
        );
        assert_eq!(
            append("Check\n", "[notes](notes)", 128).as_deref(),
            Some("Check\n[notes](notes) ")
        );
        assert_eq!(append("", "[notes](notes)", 10), None);
    }
}
