//! T3 right panel presentation (per local saved thread).
use crate::ui::{Button, ButtonStyle, ButtonVariant};
use icu_properties::{
    CodePointMapData,
    props::{GeneralCategory, GeneralCategoryGroup, Script},
};
use incular::{prelude::*, widgets::RawTooltip};
use std::{collections::BTreeSet, path::PathBuf, rc::Rc, sync::Arc};
use uuid::Uuid;

// T3's surfaceShortcutKey.ts preserves Latin layouts. Only strings consisting
// of non-Latin letters or marks fall back to their physical letter key.
pub(crate) fn launcher_letter(logical: &str, physical: Code, modifiers: Modifiers) -> Option<char> {
    if modifiers.contains(Modifiers::ALT_GRAPH)
        && !(logical.len() == 1 && logical.as_bytes()[0].is_ascii_alphanumeric())
    {
        return None;
    }
    let logical = logical.to_lowercase();
    match logical.as_str() {
        "f" => return Some('f'),
        "t" => return Some('t'),
        "d" => return Some('d'),
        _ => {}
    }
    let categories = CodePointMapData::<GeneralCategory>::new();
    let scripts = CodePointMapData::<Script>::new();
    if logical.is_empty()
        || !logical.chars().all(|ch| {
            let category = categories.get(ch);
            scripts.get(ch) != Script::Latin
                && (GeneralCategoryGroup::Letter.contains(category)
                    || GeneralCategoryGroup::Mark.contains(category))
        })
    {
        return None;
    }
    match physical {
        Code::KeyF => Some('f'),
        Code::KeyT => Some('t'),
        Code::KeyD => Some('d'),
        _ => None,
    }
}

pub(crate) fn unavailable_tooltip(hint: &'static str, button: Widget) -> Widget {
    RawTooltip::new(hint, button)
        .content(move || {
            DecoratedBox::new(
                Container::new()
                    .constraints(Constraints::new(0.0, 320.0, 0.0, f32::INFINITY))
                    .padding(EdgeInsets::symmetric(9.0, 5.0))
                    .child(
                        Text::new(hint).style(
                            crate::typography::interface()
                                .font_size(12.0)
                                .color(crate::theme::rgba(24, 24, 27, 255)),
                        ),
                    ),
            )
            .decoration(
                BoxDecoration::new()
                    .color(crate::theme::rgba(255, 255, 255, 255))
                    .border_radius(BorderRadius::circular(6.0))
                    .border(Border::all(BorderSide::solid(
                        crate::theme::rgba(228, 228, 231, 255),
                        1.0,
                    ))),
            )
            .into()
        })
        .semantics_tooltip(hint)
        .prefer_below(false)
        .vertical_offset(4.0)
        .position_delegate(|geometry| {
            // The offset is measured from the trigger edge, not
            // the center used by Flutter's default RawTooltip.
            let left = geometry.target.x - geometry.tooltip_size.width * 0.5;
            let top = geometry.target.y
                - geometry.target_size.height * 0.5
                - geometry.vertical_offset
                - geometry.tooltip_size.height;
            Offset::new(
                left.clamp(
                    5.0,
                    (geometry.overlay_size.width - geometry.tooltip_size.width - 5.0).max(5.0),
                ),
                top,
            )
        })
        .into()
}

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(crate) struct Scope {
    pub root: PathBuf,
    pub thread: Uuid,
}

/// Connect the profile snapshot only to live, validated local thread IDs.
pub(crate) struct Persistence {
    store: Option<(
        butler::profile::Profile,
        std::cell::RefCell<butler::profile::SavedRightPanels>,
    )>,
    restored: std::cell::RefCell<BTreeSet<Scope>>,
}

impl Persistence {
    pub fn new(profile: Option<butler::profile::Profile>) -> Self {
        let store = profile.and_then(|profile| match profile.saved_right_panels() {
            Ok(state) => Some((profile, std::cell::RefCell::new(state))),
            Err(error) => {
                eprintln!("Could not read saved right panels: {error}");
                None
            }
        });
        Self {
            store,
            restored: Default::default(),
        }
    }

    pub fn prepare(
        &self,
        turn: &butler::threads::Conversation,
        layout: &Layout,
        files: &crate::file_picker::Files,
    ) {
        let (Some((_, saved)), Some(root)) = (&self.store, turn.checkout()) else {
            return;
        };
        let scope = Scope {
            root: root.to_owned(),
            thread: turn.id,
        };
        if self.restored.borrow_mut().insert(scope.clone()) {
            let previous = saved.borrow().get(&scope.root, scope.thread).cloned();
            if let Some(panel) = previous {
                files.restore_panel(&panel, layout);
            }
        }
    }

    pub fn record(&self, scope: Scope, layout: &Layout, files: &crate::file_picker::Files) {
        let Some((profile, saved)) = &self.store else {
            return;
        };
        // The validated selection action must restore before the first
        // workspace build, which should read and record without changing Signals.
        if !self.restored.borrow().contains(&scope) {
            return;
        }
        let panel = files.saved_panel(&scope, layout);
        let mut pending = {
            let state = saved.borrow();
            match state.get(&scope.root, scope.thread) {
                Some(previous) if previous == &panel => return,
                None if panel.surfaces.is_empty() && !panel.hidden && !panel.launcher_open => {
                    return;
                }
                _ => state.clone(),
            }
        };
        match pending.set(panel) {
            Ok(false) => return,
            Ok(true) => {}
            Err(error) => {
                eprintln!("Could not snapshot the right panel: {error}");
                return;
            }
        }
        match profile.save_right_panels(&pending) {
            Ok(()) => *saved.borrow_mut() = pending,
            Err(error) => eprintln!("Could not save the right panel: {error}"),
        }
    }
}

#[derive(Clone)]
pub(crate) struct Layout {
    maximized: Signal<BTreeSet<Scope>>,
    hidden: Signal<BTreeSet<Scope>>,
    empty_open: Signal<BTreeSet<Scope>>,
    panel_focus: FocusNode,
    launcher_focus: FocusNode,
    launcher_highlight: Signal<Option<(Scope, usize)>>,
}

impl Default for Layout {
    fn default() -> Self {
        Self {
            maximized: Signal::new(BTreeSet::new()),
            hidden: Signal::new(BTreeSet::new()),
            empty_open: Signal::new(BTreeSet::new()),
            panel_focus: FocusNode::new(),
            launcher_focus: FocusNode::new(),
            launcher_highlight: Signal::new(None),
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
        self.set_empty_open(scope, false);
    }

    fn set_empty_open(&self, scope: &Scope, open: bool) {
        let mut state = self.empty_open.get();
        let changed = if open {
            state.insert(scope.clone())
        } else {
            state.remove(scope)
        };
        if changed {
            self.empty_open.set(state);
            if self
                .launcher_highlight
                .get()
                .as_ref()
                .is_some_and(|(previous, _)| previous == scope)
            {
                self.launcher_highlight.set(None);
            }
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

    pub(crate) fn restore(
        &self,
        scope: &Scope,
        hidden: bool,
        maximized: bool,
        launcher_open: bool,
    ) {
        if hidden {
            self.hide(scope);
        } else {
            self.show(scope);
            self.set_empty_open(scope, launcher_open);
            if maximized {
                let mut state = self.maximized.get();
                if state.insert(scope.clone()) {
                    self.maximized.set(state);
                }
            }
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

    pub fn empty_open(&self) -> bool {
        self.layout.empty_open.get().contains(&self.scope)
    }

    pub fn toggle_for_surfaces(&self, has_surface: bool) {
        if has_surface {
            self.toggle_visibility();
        } else if self.empty_open() {
            self.layout.set_empty_open(&self.scope, false);
            self.layout.hide(&self.scope);
        } else {
            self.layout.show(&self.scope);
            self.layout.set_empty_open(&self.scope, true);
            self.layout.launcher_focus.request_focus();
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

    pub fn launcher(
        &self,
        normal_width: f32,
        files: Rc<dyn Fn()>,
        diff: Option<Rc<dyn Fn()>>,
        terminal: Rc<dyn Fn()>,
    ) -> Widget {
        let node = self.layout.launcher_focus.clone();
        let keys = self.clone();
        let count = if diff.is_some() { 3 } else { 2 };
        let highlight = self
            .layout
            .launcher_highlight
            .get()
            .filter(|(scope, _)| scope == &self.scope)
            .map(|(_, index)| index.min(count - 1));
        let width = self.width(normal_width);
        let row_width = (width - 49.0).clamp(1.0, 320.0);
        let heading = Text::new("Open a surface").style(
            crate::typography::interface()
                .font_size(14.0)
                .font_weight(FontWeight::W500)
                .color(crate::theme::rgba(24, 24, 27, 255)),
        );
        let row = |title, key, icon, action: Option<Rc<dyn Fn()>>, index| -> Widget {
            let enabled = action.is_some();
            let color = crate::theme::rgba(24, 24, 27, if enabled { 255 } else { 128 });
            let content = Row::new([
                crate::settings_icons::icon(icon, 16.0, color),
                Widget::from(SizedBox::new().width(10.0)),
                Expanded::new(
                    Text::new(title)
                        .style(crate::typography::interface().font_size(14.0).color(color)),
                )
                .into(),
                Text::new(key)
                    .style(crate::typography::interface().font_size(12.0).color(color))
                    .into(),
            ])
            .cross_axis_alignment(CrossAxisAlignment::Center);
            let button = Button::with_child(title, content.into())
                .enabled(enabled)
                .on_click(move || {
                    if let Some(run) = &action {
                        run();
                    }
                })
                .style(
                    ButtonStyle::new()
                        .variant(ButtonVariant::Ghost)
                        .fixed_size(Size::new(row_width, 32.0))
                        .padding(EdgeInsets::symmetric(10.0, 0.0))
                        .background(if highlight == Some(index) {
                            crate::theme::rgba(244, 244, 245, 153)
                        } else {
                            Color::TRANSPARENT
                        }),
                );
            if enabled {
                button.into()
            } else {
                // RightPanelEmptyState uses the short launcher hint, not the
                // full reason from the header's Add surface menu.
                let hint = "Available for Git repositories.";
                unavailable_tooltip(hint, button.into())
            }
        };
        let body: Widget = Column::new([
            heading.into(),
            SizedBox::new().height(12.0).into(),
            row(
                "Terminal",
                "T",
                "square-terminal",
                Some(terminal.clone()),
                0,
            ),
            SizedBox::new().height(2.0).into(),
            row("Files", "F", "files", Some(files.clone()), 1),
            SizedBox::new().height(2.0).into(),
            row("Diff", "D", "file-diff", diff.clone(), 2),
        ])
        .main_axis_size(MainAxisSize::Min)
        .cross_axis_alignment(CrossAxisAlignment::Center)
        .into();
        let focus = node.clone();
        let focused = Focus::new(body)
            .node(node)
            .include_semantics(false)
            .on_key_event(move |_, event| {
                if !event.state.is_down()
                    || event.is_composing
                    || event.modifiers.ctrl()
                    || event.modifiers.meta()
                    || event.modifiers.alt()
                {
                    return KeyEventResult::Ignored;
                }
                let current = keys
                    .layout
                    .launcher_highlight
                    .get()
                    .filter(|(scope, _)| scope == &keys.scope)
                    .map(|(_, index)| index.min(count - 1));
                let action = match &event.key {
                    KeyboardKey::Character(key) => {
                        match launcher_letter(key, event.code, event.modifiers) {
                            Some('f') => Some(&files),
                            Some('t') => Some(&terminal),
                            Some('d') => diff.as_ref(),
                            _ => None,
                        }
                    }
                    KeyboardKey::Named(NamedKey::Enter) if focus.has_primary_focus() => {
                        match current {
                            Some(0) => Some(&terminal),
                            Some(1) => Some(&files),
                            Some(_) => diff.as_ref(),
                            None => None,
                        }
                    }
                    KeyboardKey::Named(NamedKey::ArrowDown | NamedKey::ArrowRight) => {
                        keys.layout.launcher_highlight.set(Some((
                            keys.scope.clone(),
                            current.map_or(0, |i| (i + 1) % count),
                        )));
                        return KeyEventResult::Handled;
                    }
                    KeyboardKey::Named(NamedKey::ArrowUp | NamedKey::ArrowLeft) => {
                        keys.layout.launcher_highlight.set(Some((
                            keys.scope.clone(),
                            current.map_or(count - 1, |i| (i + count - 1) % count),
                        )));
                        return KeyEventResult::Handled;
                    }
                    _ => None,
                };
                if let Some(action) = action {
                    action();
                    KeyEventResult::Handled
                } else {
                    KeyEventResult::Ignored
                }
            });
        let semantics = incular::widgets::Semantics::new(focused)
            .container(true)
            .explicit_child_nodes(true)
            .label("Open a surface")
            .focusable(true);
        let node = self.layout.launcher_focus.clone();
        let pane = Row::new([
            Widget::from(
                Container::new()
                    .width(1.0)
                    .color(crate::theme::rgba(228, 228, 231, 255)),
            ),
            Expanded::new(
                Column::new([
                    Widget::from(Row::new([
                        Expanded::new(SizedBox::new()).into(),
                        self.widget(),
                    ])),
                    Expanded::new(
                        Container::new()
                            .alignment(Alignment::CENTER)
                            .padding(EdgeInsets::only(24.0, 0.0, 24.0, 56.0))
                            .child(semantics.on_focus(move || node.request_focus())),
                    )
                    .into(),
                ])
                .cross_axis_alignment(CrossAxisAlignment::Stretch),
            )
            .into(),
        ])
        .cross_axis_alignment(CrossAxisAlignment::Stretch);
        // PreviewPanelShell paints bg-background across the split, not just
        // under a row. The captured light surface is #fcfcfc.
        SizedBox::new()
            .width(width)
            .child(
                Container::new()
                    .color(crate::theme::rgba(252, 252, 252, 255))
                    .child(pane),
            )
            .into()
    }

    /// The panel, for moving the keyboard to it.
    pub fn area(&self) -> FocusNode {
        self.layout.panel_focus.clone()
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
        crate::tooltip::tip(
            name,
            Button::with_child(name, glyph(maximized))
                .on_click(move || action.toggle())
                .style(
                    ButtonStyle::new()
                        .variant(ButtonVariant::Ghost)
                        .fixed_size(Size::new(28.0, 28.0))
                        .padding(EdgeInsets::ZERO)
                        .background(if maximized {
                            crate::theme::rgba(244, 244, 245, 255)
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
        crate::theme::rgba(24, 24, 27, 204),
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
    fn launcher_key_respects_logical_latin_and_non_latin_physical_fallback() {
        for (text, physical, modifiers, expected) in [
            ("D", Code::KeyF, Modifiers::SHIFT, Some('d')),
            ("f", Code::KeyD, Modifiers::empty(), Some('f')),
            ("ф", Code::KeyF, Modifiers::empty(), Some('f')),
            ("́", Code::KeyD, Modifiers::empty(), Some('d')),
            ("é", Code::KeyF, Modifiers::empty(), None),
            ("é", Code::KeyF, Modifiers::empty(), None),
            (".", Code::KeyF, Modifiers::empty(), None),
            ("Dead", Code::KeyF, Modifiers::empty(), None),
            ("ф", Code::KeyF, Modifiers::ALT_GRAPH, None),
            ("F", Code::KeyD, Modifiers::ALT_GRAPH, Some('f')),
            ("ф", Code::Digit1, Modifiers::empty(), None),
            ("", Code::KeyF, Modifiers::empty(), None),
        ] {
            assert_eq!(
                launcher_letter(text, physical, modifiers),
                expected,
                "{text:?}"
            );
        }
    }

    #[test]
    fn opening_an_empty_launcher_is_distinct_from_hidden_or_retained_surfaces() {
        let layout = Layout::default();
        let a = layout.control(
            Scope {
                root: "project".into(),
                thread: Uuid::new_v4(),
            },
            1280.0,
            true,
        );
        let b = layout.control(
            Scope {
                root: "project".into(),
                thread: Uuid::new_v4(),
            },
            1280.0,
            true,
        );
        assert!(!a.empty_open());
        a.toggle_for_surfaces(false);
        assert!(a.empty_open());
        assert!(!b.empty_open());
        a.toggle();
        a.toggle_for_surfaces(false);
        assert!(!a.empty_open());
        assert!(!a.maximized());
        a.toggle_for_surfaces(false);
        assert!(a.empty_open());
        layout.show(&a.scope); // Explicit surface insertion replaces the launcher.
        assert!(!a.empty_open());
        assert!(!a.hidden());
        a.toggle_for_surfaces(true);
        assert!(a.hidden());
        assert!(!a.empty_open());
        a.toggle_for_surfaces(true);
        assert!(!a.hidden());
        assert!(!a.empty_open());
    }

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
