//! IG-020: compare frames requested by the runtime with one explicit diagnostic draw.
use incular::{
    config::Constraints,
    core::{
        Color, InputEvent, Offset, PointerDeviceKind, PointerPhase, PointerSampleMetadata, Rect,
        Size,
    },
    prelude::*,
    runtime::Runtime,
    widgets::{
        MenuController, MouseRegion, RawMenuAnchor, RawMenuOverlayInfo, Semantics, TapRegion,
    },
};
use std::time::Instant;

fn place(child: Widget, info: &RawMenuOverlayInfo, x: f32, y: f32, width: f32) -> Widget {
    Stack::new([
        Positioned::new(TapRegion::new(child).group_id(info.tap_region_group_id.clone()))
            .left(x)
            .top(y)
            .width(width),
    ])
    .into()
}

fn node(runtime: &Runtime, label: &str) -> Option<Rect> {
    let tree = runtime.tree().semantics();
    let mut todo = tree.roots().to_vec();
    while let Some(id) = todo.pop() {
        let Some(node) = tree.node(id) else { continue };
        if node.label.as_deref() == Some(label) {
            return Some(node.bounds);
        }
        todo.extend(node.children.iter().copied());
    }
    None
}

fn hover_fixture() -> (Runtime, Constraints) {
    let parent = MenuController::new();
    let nested = MenuController::new();
    let submenu = nested.clone();
    let showing = Signal::new(false);
    let root = RawMenuAnchor::new(parent.clone(), move |_, info| {
        let _trigger_fill_is_rebuilt = showing.get();
        let open = submenu.clone();
        let row = Semantics::new(Widget::box_(Size::new(150.0, 28.0), Color::WHITE))
            .label("Commits probe")
            .role(SemanticRole::Button)
            .container(true);
        let trigger = MouseRegion::new(row).opaque(false).on_enter(move |_| {
            if !open.is_open() {
                open.open(None);
            }
        });
        let showing = showing.clone();
        let child = RawMenuAnchor::new(submenu.clone(), move |_, inner| {
            let item = Semantics::new(Widget::box_(Size::new(160.0, 28.0), Color::WHITE))
                .label("Commit probe action")
                .role(SemanticRole::Button)
                .container(true);
            place(
                Container::new()
                    .height(36.0)
                    .padding(EdgeInsets::all(4.0))
                    .child(SingleChildScrollView::new(Column::new([item])))
                    .into(),
                inner,
                (inner.anchor_rect.origin.x - 180.0).max(8.0),
                (inner.anchor_rect.origin.y - 5.0).max(8.0),
                180.0,
            )
        })
        .on_open(move || {
            showing.set(true);
        })
        .child(trigger);
        place(
            Container::new()
                .padding(EdgeInsets::all(4.0))
                .child(Column::new([child]))
                .into(),
            info,
            300.0,
            100.0,
            160.0,
        )
    })
    .child(Widget::box_(Size::new(100.0, 28.0), Color::WHITE));
    let app = Stack::new([Positioned::new(root)
        .left(300.0)
        .top(20.0)
        .width(100.0)
        .height(28.0)]);
    let mut runtime = Runtime::new(app.into()).unwrap();
    let viewport = Constraints::tight(Size::new(480.0, 320.0));
    runtime.run_frame(viewport).unwrap();
    parent.open(None);
    for _ in 0..6 {
        runtime.run_frame(viewport).unwrap();
    }
    let region = node(&runtime, "Commits probe").unwrap();
    let position = region.origin + Offset::new(15.0, 15.0);
    let _ = runtime.handle_input_at(
        InputEvent::PointerWithMetadata {
            pointer: 0,
            device: 0,
            kind: PointerDeviceKind::Mouse,
            buttons: 0,
            button: None,
            sample: PointerSampleMetadata::default(),
            phase: PointerPhase::Move,
            position,
        },
        Instant::now(),
    );
    assert!(
        runtime.frame_requested(),
        "real pointer movement requests a frame"
    );
    for _ in 0..8 {
        if !runtime.frame_requested() {
            break;
        }
        runtime.run_frame(viewport).unwrap();
    }
    assert!(nested.is_open(), "the pointer reached the nested trigger");
    (runtime, viewport)
}

fn expected() -> Rect {
    Rect::from_origin_size(Offset::new(129.0, 103.0), Size::new(160.0, 28.0))
}

#[test]
fn subsequent_frame_puts_the_nested_action_at_its_intended_anchor() {
    let (mut runtime, viewport) = hover_fixture();
    // Diagnostic positive control, not a product redraw policy.
    runtime.run_frame(viewport).unwrap();
    assert_eq!(node(&runtime, "Commit probe action"), Some(expected()));
}

#[test]
#[ignore = "IG-020: opt in to the nested hover scheduling regression"]
fn nested_hover_reaches_its_anchor_using_only_requested_frames() {
    let (runtime, _) = hover_fixture();
    assert_eq!(
        node(&runtime, "Commit probe action"),
        Some(expected()),
        "the host should not need to draw an unrequested frame"
    );
}
