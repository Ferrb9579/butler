//! Two-row retained fixture for IG-019 (see INCULAR-GAPS.md); not an OS popup test.
use incular::{
    config::Constraints,
    core::{
        Color, InputEvent, KeyboardEvent, KeyboardKey, NamedKey, Offset, PRIMARY_POINTER_BUTTON,
        PointerDeviceKind, PointerPhase, PointerSampleMetadata, Rect, SECONDARY_POINTER_BUTTON,
        Size,
    },
    prelude::*,
    runtime::Runtime,
    semantics::{SemanticAction, SemanticNodeId},
    widgets::{
        ClipRRect, ContextMenuController, GestureDetector, HitTestBehavior, Positioned, Semantics,
        Stack, Widget,
    },
};
use std::{cell::RefCell, rc::Rc, time::Instant};

const VIEW: Size = Size {
    width: 480.0,
    height: 320.0,
};
type Calls = Rc<RefCell<Vec<(&'static str, &'static str)>>>;

fn frame(runtime: &mut Runtime) {
    for _ in 0..3 {
        runtime.run_frame(Constraints::tight(VIEW)).unwrap();
    }
}

fn click(runtime: &mut Runtime, button: u32, position: Offset) {
    for (phase, buttons) in [(PointerPhase::Down, button), (PointerPhase::Up, 0)] {
        let _ = runtime.handle_input_at(
            InputEvent::PointerWithMetadata {
                pointer: 1,
                device: 2,
                kind: PointerDeviceKind::Mouse,
                buttons,
                button: Some(button),
                sample: PointerSampleMetadata::default(),
                phase,
                position,
            },
            Instant::now(),
        );
    }
    frame(runtime);
}

fn find(runtime: &Runtime, text: &str) -> Option<(SemanticNodeId, Rect)> {
    let tree = runtime.tree().semantics();
    let mut nodes = tree.roots().to_vec();
    while let Some(id) = nodes.pop() {
        let Some(node) = tree.node(id) else { continue };
        if node.label.as_deref() == Some(text) && node.role == SemanticRole::MenuItem {
            return Some((id, node.bounds));
        }
        nodes.extend(node.children.iter().copied());
    }
    None
}

fn fixture(positioned: bool) -> (Runtime, ContextMenuController, Calls) {
    let controller = ContextMenuController::new();
    let calls: Calls = Rc::default();
    let row = |id: &'static str| {
        let controller = controller.clone();
        let calls = calls.clone();
        GestureDetector::new(Widget::box_(Size::new(180.0, 30.0), Color::WHITE))
            .behavior(HitTestBehavior::Opaque)
            .on_secondary_tap_up(move |tap| {
                let origin = tap.global_position;
                let calls = calls.clone();
                let focus = FocusNode::new();
                focus.request_focus();
                controller.show(move |_| {
                    let action = |label: &'static str| {
                        let pointer = calls.clone();
                        let accessible = calls.clone();
                        let target = GestureDetector::new(Widget::box_(
                            Size::new(160.0, 28.0),
                            Color::WHITE,
                        ))
                        .on_tap(move || pointer.borrow_mut().push((id, label)));
                        Semantics::new(target)
                            .container(true)
                            .role(SemanticRole::MenuItem)
                            .label(label)
                            .on_tap(move || accessible.borrow_mut().push((id, label)))
                    };
                    let menu = Focus::new(
                        Semantics::new(Column::new([
                            Widget::from(action("Unarchive")),
                            Widget::from(action("Delete")),
                        ]))
                        .role(SemanticRole::Menu)
                        .container(true)
                        .explicit_child_nodes(true),
                    )
                    .node(focus.clone())
                    .include_semantics(false);
                    if positioned {
                        Stack::new([Positioned::new(menu)
                            .left(origin.x)
                            .top(origin.y)
                            .width(160.0)
                            .height(56.0)])
                        .fit(incular::widgets::StackFit::Expand)
                        .into()
                    } else {
                        SizedBox::new().width(160.0).height(56.0).child(menu).into()
                    }
                });
            })
    };
    let rows = Stack::new([Positioned::new(ClipRRect::new(
        8.0,
        Column::new([row("alpha"), row("beta")]),
    ))
    .left(30.0)
    .top(30.0)
    .width(180.0)
    .height(60.0)]);
    let mut runtime = Runtime::new(controller.host(rows)).unwrap();
    frame(&mut runtime);
    (runtime, controller, calls)
}

#[test]
fn secondary_row_menu_is_discoverable_and_accepts_each_action_path() {
    let (mut runtime, controller, calls) = fixture(false);
    let pos = Offset::new(125.0, 75.0);
    click(&mut runtime, SECONDARY_POINTER_BUTTON, pos);
    assert!(controller.is_shown());
    let (delete, bounds) = find(&runtime, "Delete").expect("item beyond row card is accessible");
    assert_eq!(bounds.size, Size::new(160.0, 28.0));
    assert!(runtime.dispatch_semantic_action(delete, SemanticAction::Activate));
    assert_eq!(*calls.borrow(), [("beta", "Delete")]);
    let (_, unarchive) = find(&runtime, "Unarchive").unwrap();
    click(
        &mut runtime,
        PRIMARY_POINTER_BUTTON,
        Offset::new(unarchive.origin.x + 15.0, unarchive.origin.y + 12.0),
    );
    assert_eq!(*calls.borrow(), [("beta", "Delete"), ("beta", "Unarchive")]);
}

#[test]
fn escape_cancels_without_acting_and_next_open_targets_the_exact_row() {
    let (mut runtime, controller, calls) = fixture(false);
    click(
        &mut runtime,
        SECONDARY_POINTER_BUTTON,
        Offset::new(125.0, 75.0),
    );
    assert!(controller.is_shown());
    let key = KeyboardKey::Named(NamedKey::Escape);
    for evt in [
        KeyboardEvent::key_down(key.clone(), Code::Escape),
        KeyboardEvent::key_up(key, Code::Escape),
    ] {
        let _ = runtime.handle_input_at(InputEvent::Key(evt), Instant::now());
    }
    frame(&mut runtime);
    assert!(!controller.is_shown());
    assert!(find(&runtime, "Delete").is_none());
    assert!(calls.borrow().is_empty());
    click(
        &mut runtime,
        SECONDARY_POINTER_BUTTON,
        Offset::new(125.0, 45.0),
    );
    let (delete, _) = find(&runtime, "Delete").unwrap();
    assert!(runtime.dispatch_semantic_action(delete, SemanticAction::Activate));
    assert_eq!(*calls.borrow(), [("alpha", "Delete")]);
}

#[test]
#[ignore = "IG-019: known stock controller geometry gap, opt in to check a future fix"]
fn cursor_positioned_menu_places_actions_in_the_root_overlay() {
    let (mut runtime, controller, calls) = fixture(true);
    let pos = Offset::new(125.0, 75.0);
    click(&mut runtime, SECONDARY_POINTER_BUTTON, pos);
    assert!(controller.is_shown());
    let (delete, bounds) =
        find(&runtime, "Delete").expect("an action in the root overlay must be discoverable");
    assert_eq!(
        bounds,
        Rect::from_origin_size(Offset::new(125.0, 103.0), Size::new(160.0, 28.0))
    );
    assert!(runtime.dispatch_semantic_action(delete, SemanticAction::Activate));
    assert_eq!(*calls.borrow(), [("beta", "Delete")]);
}
