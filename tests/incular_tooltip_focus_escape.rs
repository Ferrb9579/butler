//! IG-023: Escape dismisses a hovered RawTooltip but can reopen a focused one.
use incular::{
    core::{InputEvent, PointerDeviceKind, PointerPhase, PointerSampleMetadata},
    prelude::*,
    runtime::Runtime,
    widgets::{RawTooltip, RawTooltipController, TooltipTriggerMode, TransientRole},
};
use std::time::{Duration, Instant};

fn tooltip_visible(runtime: &Runtime) -> bool {
    runtime
        .transient_surfaces()
        .into_iter()
        .any(|surface| surface.role == TransientRole::Tooltip)
}

fn settle(runtime: &mut Runtime, constraints: Constraints, duration: Duration) {
    let until = Instant::now() + duration;
    loop {
        let now = Instant::now();
        runtime.process_runtime_work_at(now);
        runtime.run_frame_at(constraints, now).unwrap();
        if now >= until {
            break;
        }
        std::thread::sleep(Duration::from_millis(8));
    }
}

fn fixture(mode: TooltipTriggerMode) -> (Runtime, Constraints, FocusNode, RawTooltipController) {
    let focus = FocusNode::new();
    let tooltip =
        RawTooltip::with_builder(Widget::box_(Size::new(130.0, 30.0), Color::WHITE), || {
            Widget::box_(Size::new(80.0, 25.0), Color::BLACK)
        })
        .semantics_tooltip("Fixture help")
        .focus_node(focus.clone())
        .trigger_mode(mode);
    let controller = tooltip.controller_ref();
    let mut runtime = Runtime::new(
        Stack::new([Positioned::new(tooltip)
            .left(65.0)
            .top(80.0)
            .width(130.0)
            .height(30.0)])
        .into(),
    )
    .unwrap();
    let constraints = Constraints::tight(Size::new(360.0, 220.0));
    settle(&mut runtime, constraints, Duration::from_millis(24));
    (runtime, constraints, focus, controller)
}

fn escape(runtime: &mut Runtime) {
    let key = KeyboardKey::Named(NamedKey::Escape);
    for event in [
        KeyboardEvent::key_down(key.clone(), Code::Escape),
        KeyboardEvent::key_up(key, Code::Escape),
    ] {
        let _ = runtime.handle_input_at(InputEvent::Key(event), Instant::now());
    }
}

#[test]
fn escape_dismisses_hovered_raw_tooltip_without_moving_pointer() {
    let (mut runtime, constraints, _focus, controller) = fixture(TooltipTriggerMode::LongPress);
    let _ = runtime.handle_input_at(
        InputEvent::PointerWithMetadata {
            pointer: 0,
            device: 0,
            kind: PointerDeviceKind::Mouse,
            buttons: 0,
            button: None,
            sample: PointerSampleMetadata::default(),
            phase: PointerPhase::Move,
            position: Offset::new(115.0, 92.0),
        },
        Instant::now(),
    );
    settle(&mut runtime, constraints, Duration::from_millis(220));
    assert!(controller.is_visible() && tooltip_visible(&runtime));
    escape(&mut runtime);
    settle(&mut runtime, constraints, Duration::from_millis(360));
    assert!(!controller.is_visible() && !tooltip_visible(&runtime));
}

#[test]
#[ignore = "IG-023: keyboard-focused tooltips can reopen while focus remains"]
fn escape_dismisses_focused_raw_tooltip_without_moving_focus() {
    let (mut runtime, constraints, focus, controller) = fixture(TooltipTriggerMode::Focus);
    focus.request_focus();
    settle(&mut runtime, constraints, Duration::from_millis(220));
    assert!(focus.has_primary_focus());
    assert!(controller.is_visible() && tooltip_visible(&runtime));
    escape(&mut runtime);
    let immediately_visible = controller.is_visible();
    settle(&mut runtime, constraints, Duration::from_millis(360));
    assert!(focus.has_primary_focus(), "Escape should not move focus");
    assert!(
        !controller.is_visible() && !tooltip_visible(&runtime),
        "focused tooltip still visible after exit duration: immediately_visible={immediately_visible}, settled_controller_visible={}, settled_overlay_visible={}",
        controller.is_visible(),
        tooltip_visible(&runtime)
    );
}
