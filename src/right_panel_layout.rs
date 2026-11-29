//! T3 right panel presentation (per local saved thread).
use crate::ui::{Button, ButtonStyle, ButtonVariant};
use incular::{prelude::*, widgets::RawTooltip};
use std::{collections::BTreeSet, path::PathBuf, sync::Arc};
use uuid::Uuid;

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(crate) struct Scope {
    pub root: PathBuf,
    pub thread: Uuid,
}

#[derive(Clone)]
pub(crate) struct Layout {
    maximized: Signal<BTreeSet<Scope>>,
    hidden: Signal<BTreeSet<Scope>>,
    panel_focus: FocusNode,
}

impl Default for Layout {
    fn default() -> Self {
        Self {
            maximized: Signal::new(BTreeSet::new()),
            hidden: Signal::new(BTreeSet::new()),
            panel_focus: FocusNode::new(),
        }
    }
}

impl Layout {
    pub fn hidden(&self, scope: &Scope) -> bool {
        self.hidden.get().contains(scope)
    }

    pub fn show(&self, scope: &Scope) {
        let mut hidden = self.hidden.get();
        if hidden.remove(scope) {
            self.hidden.set(hidden);
        }
    }

    fn hide(&self, scope: &Scope) {
        let mut maximized = self.maximized.get();
        if maximized.remove(scope) {
            self.maximized.set(maximized);
        }
        let mut hidden = self.hidden.get();
        if hidden.insert(scope.clone()) {
            self.hidden.set(hidden);
        }
    }

    pub fn control(&self, scope: Scope, width: f32, sidebar_open: bool) -> Control {
        // The primary workspace Row keeps the sidebar and both dividers.
        let available = (width - if sidebar_open { 256.0 } else { 0.0 } - 1.0).max(1.0);
        Control {
            layout: self.clone(),
            scope,
            available,
        }
    }
}

#[derive(Clone)]
pub(crate) struct Control {
    layout: Layout,
    pub scope: Scope,
    available: f32,
}

impl Control {
    pub fn hidden(&self) -> bool {
        self.layout.hidden(&self.scope)
    }

    pub fn toggle_visibility(&self) {
        if self.hidden() {
            self.layout.show(&self.scope);
        } else {
            self.layout.hide(&self.scope);
        }
    }

    pub fn maximized(&self) -> bool {
        self.layout.maximized.get().contains(&self.scope)
    }

    pub fn width(&self, normal: f32) -> f32 {
        if self.maximized() {
            self.available
        } else {
            normal
        }
    }

    pub fn toggle(&self) {
        let mut state = self.layout.maximized.get();
        if !state.remove(&self.scope) {
            self.layout.panel_focus.request_focus();
            state.insert(self.scope.clone());
        }
        self.layout.maximized.set(state);
    }

    pub fn panel_focus(&self, panel: Widget) -> Widget {
        Focus::new(panel)
            .node(self.layout.panel_focus.clone())
            .include_semantics(false)
            .into()
    }

    pub fn widget(&self) -> Widget {
        let maximized = self.maximized();
        let name = if maximized {
            "Restore panel size"
        } else {
            "Maximize panel"
        };
        let action = self.clone();
        RawTooltip::new(
            name,
            Button::with_child(name, glyph(maximized))
                .on_click(move || action.toggle())
                .style(
                    ButtonStyle::new()
                        .variant(ButtonVariant::Ghost)
                        .fixed_size(Size::new(28.0, 28.0))
                        .padding(EdgeInsets::ZERO)
                        .background(if maximized {
                            Color::rgba(244, 244, 245, 255)
                        } else {
                            Color::TRANSPARENT
                        }),
                ),
        )
        .into()
    }
}

fn glyph(maximized: bool) -> Widget {
    // Lucide 0.564.0 maximize-2.svg and minimize-2.svg, in its unchanged
    // 24px viewBox. The runtime scales them to the source Toggle's 16px.
    const MAX: &[&[(f32, f32)]] = &[
        &[(15.0, 3.0), (21.0, 3.0), (21.0, 9.0)],
        &[(21.0, 3.0), (14.0, 10.0)],
        &[(3.0, 21.0), (10.0, 14.0)],
        &[(9.0, 21.0), (3.0, 21.0), (3.0, 15.0)],
    ];
    const MIN: &[&[(f32, f32)]] = &[
        &[(14.0, 10.0), (21.0, 3.0)],
        &[(20.0, 10.0), (14.0, 10.0), (14.0, 4.0)],
        &[(3.0, 21.0), (10.0, 14.0)],
        &[(4.0, 14.0), (10.0, 14.0), (10.0, 20.0)],
    ];
    let mut path = Path::builder();
    for line in if maximized { MIN } else { MAX } {
        path.move_to(Offset::new(line[0].0, line[0].1));
        for &(x, y) in &line[1..] {
            path.line_to(Offset::new(x, y));
        }
    }
    let mut canvas = Canvas::default();
    canvas.save_transform(AffineTransform::scale(16.0 / 24.0));
    canvas.stroke_path(
        Arc::new(path.build()),
        Color::rgba(24, 24, 27, 204),
        Stroke {
            width: 2.0,
            cap: LineCap::Round,
            join: LineJoin::Round,
            ..Stroke::default()
        },
    );
    canvas.restore();
    Widget::from(CustomPaint::new(Size::new(16.0, 16.0), canvas.finish())).exclude_semantics()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn visibility_is_scoped_and_hiding_clears_maximize() {
        let layout = Layout::default();
        let scope = Scope {
            root: "project".into(),
            thread: Uuid::new_v4(),
        };
        let a = layout.control(scope.clone(), 1280.0, true);
        let b = layout.control(
            Scope {
                root: scope.root,
                thread: Uuid::new_v4(),
            },
            1280.0,
            true,
        );
        assert!(!a.hidden());
        a.toggle();
        assert!(a.maximized());
        a.toggle_visibility();
        assert!(a.hidden());
        assert!(!a.maximized());
        assert!(!b.hidden());
        a.toggle_visibility();
        assert!(!a.hidden());
        assert_eq!(a.width(540.0), 540.0);
    }

    #[test]
    fn maximize_is_scoped_and_restores_the_portion_without_touching_normal_width() {
        let layout = Layout::default();
        let first = Scope {
            root: "first".into(),
            thread: Uuid::new_v4(),
        };
        let second = Scope {
            root: "first".into(),
            thread: Uuid::new_v4(),
        };
        let a = layout.control(first.clone(), 1280.0, true);
        assert_eq!(a.width(540.0), 540.0);
        a.toggle();
        assert_eq!(a.width(540.0), 1023.0);
        assert_eq!(layout.control(second, 1280.0, true).width(540.0), 540.0);
        let a = layout.control(first, 960.0, false);
        assert_eq!(a.width(480.0), 959.0);
        a.toggle();
        assert_eq!(a.width(480.0), 480.0);
    }
}
