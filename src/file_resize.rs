//! Local pointer/keyboard size policy for T3's left-edge separators.
//! Source: useResizableWidth, useResizeDrag and FileExplorerPane (v0.1.11).
use incular::{gestures::MouseCursor, prelude::*, widgets::HitTestBehavior};
use std::{cell::RefCell, rc::Rc};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bounds {
    min: f32,
    max: f32,
    default: f32,
}

impl Bounds {
    pub fn panel(viewport: f32, sidebar_open: bool) -> Self {
        let available = (viewport - if sidebar_open { 255.0 } else { 0.0 }).max(1.0);
        let min = 360.0_f32.min(available);
        let max = (viewport * 0.7).floor().min(available - 360.0).max(min);
        Self {
            min,
            max,
            default: 540.0_f32.clamp(min, max),
        }
    }

    pub fn explorer(panel: f32) -> Self {
        let min = 160.0_f32.min((panel - 1.0).max(1.0));
        let max = (panel - 256.0).clamp(min, 560.0);
        Self {
            min,
            max,
            default: 256.0_f32.clamp(min, max),
        }
    }

    pub fn changes_explorer(row: f32) -> Self {
        let min = 160.0;
        let default = (row * 0.4).clamp(min, 256.0);
        let max = (row - 256.0).max(default).clamp(min, 560.0);
        Self { min, max, default }
    }

    pub fn choose(self, preferred: Option<f32>) -> f32 {
        preferred
            .filter(|size| size.is_finite())
            .map_or(self.default, |size| size.clamp(self.min, self.max))
    }

    pub fn keyboard(self, current: f32, code: Code) -> Option<f32> {
        let next = match code {
            Code::ArrowLeft => current + 16.0,
            Code::ArrowRight => current - 16.0,
            Code::Home => self.min,
            Code::End => self.max,
            _ => return None,
        };
        Some(self.choose(Some(next)))
    }
}

/// The storage key and original width are fixed for the duration of the
/// drag. Pointer cancellation returns to the previously committed width.
#[derive(Clone, Debug)]
pub struct Drag<Key> {
    key: Key,
    start_width: f32,
    start_x: f32,
    pending: f32,
    moved: bool,
}

impl<Key> Drag<Key> {
    pub fn new(key: Key, start_width: f32, start_x: f32) -> Self {
        Self {
            key,
            start_width,
            start_x,
            pending: start_width,
            moved: false,
        }
    }

    pub fn update(&mut self, pointer_x: f32, bounds: Bounds) -> f32 {
        if !pointer_x.is_finite() {
            return self.pending;
        }
        let distance = self.start_x - pointer_x;
        self.pending = bounds.choose(Some(self.start_width + distance));
        self.moved |= distance.abs() > f32::EPSILON;
        self.pending
    }

    pub fn finish(self) -> Option<(Key, f32)> {
        self.moved.then_some((self.key, self.pending))
    }
}

#[derive(Clone)]
pub struct Separator<Key> {
    focus: FocusNode,
    hover: Signal<bool>,
    drag: Rc<RefCell<Option<Drag<Key>>>>,
    preview: Signal<Option<(Key, f32)>>,
}

impl<Key: Clone + PartialEq + 'static> Separator<Key> {
    pub fn new() -> Self {
        Self {
            focus: FocusNode::new(),
            hover: Signal::new(false),
            drag: Default::default(),
            preview: Signal::new(None),
        }
    }

    pub fn cancel(&self) {
        self.drag.borrow_mut().take();
        self.preview.set(None);
        self.hover.set(false);
    }

    pub fn width(&self, key: &Key, ordinary: f32, bounds: Bounds) -> f32 {
        let preview = self.preview.get();
        bounds.choose(
            preview
                .filter(|(pending, _)| pending == key)
                .map(|(_, width)| width)
                .or(Some(ordinary)),
        )
    }

    pub fn widget(
        &self,
        key: Key,
        label: &str,
        width: f32,
        bounds: Bounds,
        commit: impl Fn(Key, f32) + 'static,
    ) -> Widget {
        let selected = self.preview.get().is_some() || self.focus.has_primary_focus();
        let line = if selected {
            crate::theme::rgba(27, 78, 216, 153)
        } else if self.hover.get() {
            crate::empty_workspace::rule_color()
        } else {
            Color::TRANSPARENT
        };
        let commit = Rc::new(commit);
        let preview = self.preview.clone();
        let origin = self.drag.clone();
        let begin = self.drag.clone();
        let begin_key = key.clone();
        let start_focus = self.focus.clone();
        let finish = self.drag.clone();
        let finish_preview = self.preview.clone();
        let end_commit = commit.clone();
        let cancel = self.drag.clone();
        let cancel_preview = self.preview.clone();
        let gesture = GestureDetector::new(
            Container::new()
                .width(4.0)
                .alignment(Alignment::CENTER_LEFT)
                .child(Container::new().width(1.0).color(line)),
        )
        .behavior(HitTestBehavior::Opaque)
        .on_horizontal_drag_down(move |down| {
            start_focus.request_focus();
            *begin.borrow_mut() = Some(Drag::new(begin_key.clone(), width, down.global_position.x));
        })
        .on_horizontal_drag_update(move |details| {
            if let Some(drag) = origin.borrow_mut().as_mut() {
                let pending = drag.update(details.global_position.x, bounds);
                preview.set(Some((drag.key.clone(), pending)));
            }
        })
        .on_horizontal_drag_end(move |details| {
            if let Some(mut drag) = finish.borrow_mut().take() {
                drag.update(details.global_position.x, bounds);
                if let Some((key, width)) = drag.finish() {
                    end_commit(key, width);
                }
            }
            finish_preview.set(None);
        })
        .on_horizontal_drag_cancel(move || {
            cancel.borrow_mut().take();
            cancel_preview.set(None);
        });
        let enter = self.hover.clone();
        let exit = self.hover.clone();
        let region = MouseRegion::new(gesture)
            .cursor(MouseCursor::ResizeHorizontal)
            .on_enter(move |_| {
                enter.set(true);
            })
            .on_exit(move |_| {
                exit.set(false);
            });
        Widget::from(
            KeyboardListener::new(region)
                .focus_node(self.focus.clone())
                .on_key(move |event| {
                    if !event.state.is_down()
                        || event.modifiers.ctrl()
                        || event.modifiers.alt()
                        || event.modifiers.meta()
                        || event.is_composing
                    {
                        return false;
                    }
                    let Some(next) = bounds.keyboard(width, event.code) else {
                        return false;
                    };
                    commit(key.clone(), next);
                    true
                }),
        )
        .accessibility_label(label.to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounds_match_t3_defaults_keyboard_steps_and_visible_region() {
        let outer = Bounds::panel(1280.0, true);
        assert_eq!(outer.choose(None), 540.0);
        assert_eq!(outer.choose(Some(900.0)), 665.0);
        assert_eq!(outer.choose(Some(f32::NAN)), 540.0);
        assert_eq!(Bounds::panel(810.0, true).choose(None), 360.0);
        let tree = Bounds::explorer(540.0);
        assert_eq!(tree.choose(None), 256.0);
        assert_eq!(tree.keyboard(256.0, Code::ArrowLeft), Some(272.0));
        assert_eq!(tree.keyboard(256.0, Code::ArrowRight), Some(240.0));
        assert_eq!(tree.keyboard(256.0, Code::Home), Some(160.0));
        assert_eq!(tree.keyboard(256.0, Code::End), Some(284.0));
        assert_eq!(tree.keyboard(256.0, Code::Escape), None);
    }

    #[test]
    fn changes_files_preserve_the_responsive_default_and_code_reserve() {
        let short = Bounds::changes_explorer(320.0);
        assert_eq!(short.choose(None), 160.0);
        assert_eq!(short.choose(Some(500.0)), 160.0);
        let mid = Bounds::changes_explorer(500.0);
        assert_eq!(mid.choose(None), 200.0);
        assert_eq!(mid.keyboard(200.0, Code::ArrowLeft), Some(216.0));
        assert_eq!(mid.keyboard(200.0, Code::End), Some(244.0));
        let wide = Bounds::changes_explorer(960.0);
        assert_eq!(wide.choose(None), 256.0);
        assert_eq!(wide.choose(Some(600.0)), 560.0);
        assert_eq!(wide.keyboard(560.0, Code::ArrowRight), Some(544.0));
        assert_eq!(mid.choose(Some(544.0)), 244.0);
        assert_eq!(wide.choose(Some(544.0)), 544.0);
    }

    #[test]
    fn pointer_uses_original_position_and_only_changed_widths_commit() {
        let mut drag = Drag::new("source-key", 256.0, 1024.0);
        assert_eq!(drag.update(1044.0, Bounds::explorer(540.0)), 236.0);
        assert_eq!(drag.update(970.0, Bounds::explorer(540.0)), 284.0);
        assert_eq!(drag.update(970.0, Bounds::explorer(600.0)), 310.0);
        assert_eq!(drag.finish(), Some(("source-key", 310.0)));
        assert_eq!(Drag::new("untouched", 256.0, 1024.0).finish(), None);
    }
}
