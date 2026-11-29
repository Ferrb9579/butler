//! Focused regression fixture for IG-018 (see INCULAR-GAPS.md).
use incular::{
    config::Constraints,
    core::{
        Color, InputEvent, Offset, PRIMARY_POINTER_BUTTON, PointerDeviceKind, PointerPhase,
        PointerSampleMetadata, Rect, Size,
    },
    prelude::SemanticRole,
    runtime::Runtime,
    semantics::{SemanticAction, SemanticNodeId},
    widgets::{
        Align, Alignment, ClipRRect, GestureDetector, MenuController, Positioned, RawMenuAnchor,
        Semantics, SizedBox, Stack, Widget,
    },
};
use std::{cell::Cell, rc::Rc, time::Instant};

const VIEW: Size = Size {
    width: 480.0,
    height: 320.0,
};
const ACTION: &str = "Menu action outside the clipped card";

fn action_node(runtime: &Runtime) -> Option<(SemanticNodeId, Rect)> {
    let semantics = runtime.tree().semantics();
    let mut pending = semantics.roots().to_vec();
    while let Some(id) = pending.pop() {
        let Some(node) = semantics.node(id) else {
            continue;
        };
        if node.label.as_deref() == Some(ACTION) {
            return Some((id, node.bounds));
        }
        pending.extend(node.children.iter().copied());
    }
    None
}

fn opened_fixture() -> (Runtime, Rc<Cell<usize>>) {
    let controller = MenuController::new();
    let activations = Rc::new(Cell::new(0));
    let capture = activations.clone();
    let menu = RawMenuAnchor::new(controller.clone(), move |_, info| {
        let called = capture.clone();
        let semantic = capture.clone();
        let action = GestureDetector::new(Widget::box_(Size::new(140.0, 30.0), Color::WHITE))
            .on_tap(move || called.set(called.get() + 1));
        let action = Semantics::new(action)
            .container(true)
            .role(SemanticRole::Button)
            .label(ACTION)
            .on_tap(move || semantic.set(semantic.get() + 1));
        Stack::new([Positioned::new(action)
            .left(info.anchor_rect.origin.x)
            .top(info.anchor_rect.origin.y + info.anchor_rect.size.height + 8.0)
            .width(140.0)
            .height(30.0)])
        .into()
    })
    .child(Widget::box_(Size::new(140.0, 24.0), Color::WHITE))
    .use_root_overlay(true);
    let card = ClipRRect::new(
        8.0,
        SizedBox::new()
            .width(140.0)
            .height(48.0)
            .child(Align::new(Alignment::BOTTOM_LEFT, menu)),
    );
    let root = Stack::new([Positioned::new(card)
        .left(30.0)
        .top(30.0)
        .width(140.0)
        .height(48.0)]);
    let mut runtime = Runtime::new(root.into()).unwrap();
    runtime.run_frame(Constraints::tight(VIEW)).unwrap();
    assert!(action_node(&runtime).is_none(), "closed menu has no action");
    controller.open(None);
    for _ in 0..2 {
        runtime.run_frame(Constraints::tight(VIEW)).unwrap();
    }
    assert!(controller.is_open(), "predicate must exercise an open menu");
    (runtime, activations)
}

#[test]
fn raw_menu_pointer_can_activate_the_action_outside_the_anchor_clip() {
    let (mut runtime, activations) = opened_fixture();
    for (phase, buttons) in [
        (PointerPhase::Down, PRIMARY_POINTER_BUTTON),
        (PointerPhase::Up, 0),
    ] {
        let _ = runtime.handle_input_at(
            InputEvent::PointerWithMetadata {
                pointer: 1,
                device: 0,
                kind: PointerDeviceKind::Touch,
                buttons,
                button: Some(PRIMARY_POINTER_BUTTON),
                sample: PointerSampleMetadata::default(),
                phase,
                position: Offset::new(85.0, 100.0),
            },
            Instant::now(),
        );
    }
    runtime.run_frame(Constraints::tight(VIEW)).unwrap();
    assert_eq!(activations.get(), 1);
}

#[test]
#[ignore = "IG-018: known framework gap, opt in to verify a future Incular fix"]
fn visible_raw_menu_keeps_the_overlay_clip_for_action_semantics() {
    let (mut runtime, activations) = opened_fixture();
    let (action, bounds) =
        action_node(&runtime).expect("visible popup action must be discoverable");
    assert_eq!(bounds.origin.y, 86.0);
    assert_eq!(bounds.size, Size::new(140.0, 30.0));
    assert!(runtime.dispatch_semantic_action(action, SemanticAction::Activate));
    assert_eq!(activations.get(), 1);
}
