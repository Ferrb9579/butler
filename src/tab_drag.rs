//! T3 desktop right-panel tab pointer sensor and measured horizontal placement.
use incular::{
    core::PRIMARY_POINTER_BUTTON,
    gestures::{
        DragEndDetails, DragStartDetails, DragUpdateDetails, GestureAction, GestureDecision,
        GestureRecognizer, PointerEvent, RawPointerEvent,
    },
    prelude::*,
};
use std::{any::Any, rc::Rc};

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Phase {
    ClickAt(Offset, Rect),
    StartFrom(Offset, Offset),
    Click,
    Start(Offset),
    Move(Offset),
    Drop(Offset),
    Cancel,
}

struct Sensor {
    origin: Option<(u64, u64, Offset)>,
    last: Offset,
    started: bool,
    suppress_release: bool,
    size: Size,
    hit_rect: Option<Rect>,
    emit: Rc<dyn Fn(Phase)>,
    bounds_at_press: Option<Rc<dyn Fn() -> Option<Rect>>>,
}

impl Sensor {
    fn new(size: Size, emit: Rc<dyn Fn(Phase)>) -> Self {
        Self {
            origin: None,
            last: Offset::ZERO,
            started: false,
            suppress_release: false,
            size,
            hit_rect: None,
            emit,
            bounds_at_press: None,
        }
    }

    fn clear(&mut self) {
        self.origin = None;
        self.started = false;
        self.suppress_release = false;
    }

    fn cancel_lift(&mut self) {
        if self.started {
            self.started = false;
            self.suppress_release = true;
            (self.emit)(Phase::Cancel);
        }
    }
}

impl GestureRecognizer for Sensor {
    fn observe(&mut self, _: PointerEvent) -> GestureDecision {
        GestureDecision::Reject
    }

    fn observe_raw(&mut self, event: RawPointerEvent) -> GestureDecision {
        use GestureDecision::{Accept, Cancelled, Pending, Reject};
        match event.phase {
            PointerPhase::Down if self.origin.is_none() => {
                let primary = event.buttons == PRIMARY_POINTER_BUTTON
                    || (event.buttons == 0 && event.button.is_none());
                if event.kind != PointerDeviceKind::Mouse || !primary {
                    return Reject;
                }
                if let Some(bounds) = &self.bounds_at_press {
                    let Some(bounds) = bounds().filter(|rect| rect.contains(event.position)) else {
                        return Reject;
                    };
                    self.hit_rect = Some(bounds);
                }
                self.origin = Some((event.device, event.pointer, event.position));
                self.last = event.position;
                return Pending;
            }
            _ => {}
        }
        let Some((device, pointer, origin)) = self.origin else {
            return Reject;
        };
        if (event.device, event.pointer) != (device, pointer) {
            return Reject;
        }
        match event.phase {
            PointerPhase::Move if !self.suppress_release => {
                if self.started {
                    let delta = event.position - self.last;
                    self.last = event.position;
                    Accept(GestureAction::Pan(DragUpdateDetails {
                        source_time: Some(event.time),
                        delta,
                        primary_delta: None,
                        global_position: event.position,
                        local_position: event.local_position,
                        kind: event.kind,
                    }))
                } else {
                    let delta = event.position - origin;
                    if delta.x.mul_add(delta.x, delta.y * delta.y) > 36.0 {
                        self.last = event.position;
                        Accept(GestureAction::PanStart(DragStartDetails {
                            source_time: Some(event.time),
                            global_position: event.position,
                            local_position: event.local_position,
                            kind: Some(event.kind),
                        }))
                    } else {
                        Pending
                    }
                }
            }
            PointerPhase::Up => {
                let action = if self.started {
                    Accept(GestureAction::PanEnd(DragEndDetails {
                        global_position: event.position,
                        local_position: event.local_position,
                        ..Default::default()
                    }))
                } else if self.suppress_release
                    || !self.hit_rect.map_or_else(
                        || {
                            Rect::from_origin_size(Offset::ZERO, self.size)
                                .contains(event.local_position)
                        },
                        |bounds| bounds.contains(event.position),
                    )
                {
                    Reject
                } else {
                    Accept(GestureAction::Tap)
                };
                self.clear();
                action
            }
            PointerPhase::Cancel => {
                self.cancel();
                Cancelled
            }
            _ => Pending,
        }
    }

    fn dispatch(&mut self, action: GestureAction) {
        match action {
            GestureAction::Tap => (self.emit)(if self.bounds_at_press.is_some() {
                Phase::ClickAt(
                    self.last,
                    self.hit_rect.expect("mounted short click has press bounds"),
                )
            } else {
                Phase::Click
            }),
            GestureAction::PanStart(details) => {
                self.started = true;
                (self.emit)(if self.bounds_at_press.is_some() {
                    Phase::StartFrom(self.origin.unwrap().2, details.global_position)
                } else {
                    Phase::Start(details.global_position)
                });
            }
            GestureAction::Pan(details) => (self.emit)(Phase::Move(details.global_position)),
            GestureAction::PanEnd(details) => (self.emit)(Phase::Drop(details.global_position)),
            _ => {}
        }
    }

    fn cancel(&mut self) {
        self.cancel_lift();
        self.clear();
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

pub(crate) fn surface(
    child: Widget,
    bounds_at_press: Rc<dyn Fn() -> Option<Rect>>,
    emit: Rc<dyn Fn(Phase)>,
) -> Widget {
    use incular::gestures::GestureRecognizerFactoryWithHandlers;
    use incular::widgets::RawGestureDetector;
    let factory_size = bounds_at_press.clone();
    let factory_emit = emit.clone();
    RawGestureDetector::new(child)
        .exclude_from_semantics(true)
        .gesture(GestureRecognizerFactoryWithHandlers::new(
            move || {
                let mut sensor = Sensor::new(Size::ZERO, factory_emit.clone());
                sensor.bounds_at_press = Some(factory_size.clone());
                sensor
            },
            move |sensor: &mut Sensor| {
                sensor.bounds_at_press = Some(bounds_at_press.clone());
                sensor.emit = emit.clone();
            },
        ))
        .into()
}

#[test]
fn custom_tab_sensor_keeps_short_clicks_and_cancels_an_active_drag() {
    use incular::gestures::GestureRecognizerFactoryWithHandlers;
    use incular::widgets::{RawGestureDetector, internal::WidgetTree};
    let events = Rc::new(std::cell::RefCell::new(Vec::new()));
    let record = events.clone();
    let size = Size::new(120.0, 24.0);
    let widget = RawGestureDetector::new(Widget::box_(size, Color::WHITE)).gesture(
        GestureRecognizerFactoryWithHandlers::new(
            move || {
                let record = record.clone();
                Sensor::new(size, Rc::new(move |phase| record.borrow_mut().push(phase)))
            },
            |_| {},
        ),
    );
    let mut tree = WidgetTree::new();
    tree.mount(widget.into()).unwrap();
    tree.layout(Constraints::tight(size)).unwrap();
    let time = std::time::Instant::now();
    let mut send = |pointer, phase, x, y| {
        let pressed = matches!(phase, PointerPhase::Down | PointerPhase::Move);
        tree.dispatch_raw_pointer(RawPointerEvent::new(
            pointer,
            1,
            PointerDeviceKind::Mouse,
            if pressed { PRIMARY_POINTER_BUTTON } else { 0 },
            Offset::new(x, y),
            phase,
            time,
        ));
    };
    use PointerPhase::{Cancel, Down, Move, Up};
    send(1, Down, 20.0, 10.0);
    send(1, Move, 24.0, 10.0);
    send(1, Move, 26.0, 10.0);
    assert!(events.borrow().is_empty());
    send(1, Up, 26.0, 10.0);
    assert_eq!(events.borrow().as_slice(), &[Phase::Click]);
    events.borrow_mut().clear();
    send(2, Down, 20.0, 10.0);
    send(2, Move, 28.0, 10.0);
    send(2, Move, 65.0, 11.0);
    send(2, Up, 65.0, 11.0);
    assert_eq!(
        events.borrow().as_slice(),
        &[
            Phase::Start(Offset::new(28.0, 10.0)),
            Phase::Move(Offset::new(65.0, 11.0)),
            Phase::Drop(Offset::new(65.0, 11.0))
        ]
    );
    events.borrow_mut().clear();
    send(3, Down, 20.0, 10.0);
    send(3, Move, 30.0, 10.0);
    send(3, Cancel, 40.0, 10.0);
    send(3, Up, 50.0, 10.0);
    assert_eq!(
        events.borrow().as_slice(),
        &[Phase::Start(Offset::new(30.0, 10.0)), Phase::Cancel]
    );
}

// Same axis modifier and nearest translated tab center as the pinned T3
// dnd-kit setup. Inputs are untransformed, measured strip coordinates.
fn destination(slots: &[(f32, f32)], active: usize, dx: f32, clip: (f32, f32)) -> Option<usize> {
    let &(left, right) = slots.get(active)?;
    if !dx.is_finite()
        || !clip.0.is_finite()
        || !clip.1.is_finite()
        || clip.0 >= clip.1
        || !slots
            .iter()
            .all(|&(start, end)| start.is_finite() && end.is_finite() && start < end)
    {
        return None;
    }
    let dx = if left + dx <= clip.0 {
        clip.0 - left
    } else if right + dx >= clip.1 {
        clip.1 - right
    } else {
        dx
    };
    let center = left + (right - left) * 0.5 + dx;
    let mut best = None::<(usize, f32)>;
    for (index, &(start, end)) in slots.iter().enumerate() {
        let distance = (start + (end - start) * 0.5 - center).abs();
        if best.is_none_or(|(_, old)| distance < old) {
            best = Some((index, distance));
        }
    }
    best.map(|(index, _)| index)
}

#[test]
fn closest_tab_uses_the_translated_center_and_scroll_clip() {
    let slots = [(100.0, 220.0), (224.0, 264.0), (268.0, 390.0)];
    assert_eq!(destination(&slots, 0, 41.0, (0.0, 500.0)), Some(0));
    // Midpoint 202 between centers 160 and 244; tie keeps the earlier slot.
    assert_eq!(destination(&slots, 0, 42.0, (0.0, 500.0)), Some(0));
    assert_eq!(destination(&slots, 0, 43.0, (0.0, 500.0)), Some(1));
    assert_eq!(destination(&slots, 0, 400.0, (0.0, 500.0)), Some(2));
    assert_eq!(destination(&slots, 0, 400.0, (0.0, 280.0)), Some(1));
    assert_eq!(destination(&slots, 2, -900.0, (100.0, 390.0)), Some(0));
    assert_eq!(destination(&slots, 3, 43.0, (0.0, 500.0)), None);
    assert_eq!(destination(&slots, 0, f32::NAN, (0.0, 500.0)), None);
}

#[test]
fn cancelling_drag_while_button_is_held_never_clicks_or_drops_on_release() {
    let events = Rc::new(std::cell::RefCell::new(Vec::new()));
    let trace = events.clone();
    let mut sensor = Sensor::new(
        Size::new(120.0, 24.0),
        Rc::new(move |phase| trace.borrow_mut().push(phase)),
    );
    let now = std::time::Instant::now();
    let event = |phase, x, buttons| {
        RawPointerEvent::new(
            1,
            1,
            PointerDeviceKind::Mouse,
            buttons,
            Offset::new(x, 10.0),
            phase,
            now,
        )
    };
    assert_eq!(
        sensor.observe_raw(event(PointerPhase::Down, 15.0, 1)),
        GestureDecision::Pending
    );
    let GestureDecision::Accept(action) = sensor.observe_raw(event(PointerPhase::Move, 25.0, 1))
    else {
        panic!("large enough to drag");
    };
    sensor.dispatch(action);
    sensor.cancel_lift();
    assert_eq!(
        sensor.observe_raw(event(PointerPhase::Move, 40.0, 1)),
        GestureDecision::Pending
    );
    assert_eq!(
        sensor.observe_raw(event(PointerPhase::Up, 40.0, 0)),
        GestureDecision::Reject
    );
    assert_eq!(
        events.borrow().as_slice(),
        &[Phase::Start(Offset::new(25.0, 10.0)), Phase::Cancel]
    );
}

#[test]
fn raw_tab_sensor_and_existing_button_emit_only_one_click() {
    use incular::gestures::GestureRecognizerFactoryWithHandlers;
    use incular::widgets::{
        RawGestureDetector,
        internal::{ActionSurface, WidgetTree},
    };
    let size = Size::new(120.0, 24.0);
    let trace = Rc::new(std::cell::RefCell::new(Vec::new()));
    let from_button = trace.clone();
    let inner = ActionSurface::with_child(Widget::box_(size, Color::WHITE))
        .label("Existing title button")
        .on_press(move || from_button.borrow_mut().push(Phase::Click));
    let from_gesture = trace.clone();
    let widget = RawGestureDetector::new(inner).gesture(GestureRecognizerFactoryWithHandlers::new(
        move || {
            let from_gesture = from_gesture.clone();
            Sensor::new(
                size,
                Rc::new(move |phase| from_gesture.borrow_mut().push(phase)),
            )
        },
        |_| {},
    ));
    let mut tree = WidgetTree::new();
    tree.mount(widget.into()).unwrap();
    tree.layout(Constraints::tight(size)).unwrap();
    let now = std::time::Instant::now();
    let mut send = |id, phase, x| {
        let pressed = matches!(phase, PointerPhase::Down | PointerPhase::Move);
        tree.dispatch_raw_pointer(RawPointerEvent::new(
            id,
            1,
            PointerDeviceKind::Mouse,
            if pressed { PRIMARY_POINTER_BUTTON } else { 0 },
            Offset::new(x, 10.0),
            phase,
            now,
        ));
    };
    send(1, PointerPhase::Down, 20.0);
    send(1, PointerPhase::Up, 20.0);
    assert_eq!(
        &*trace.borrow(),
        &[Phase::Click],
        "zero motion must click once"
    );
    trace.borrow_mut().clear();
    send(2, PointerPhase::Down, 20.0);
    send(2, PointerPhase::Move, 24.0);
    send(2, PointerPhase::Up, 24.0);
    assert_eq!(
        &*trace.borrow(),
        &[Phase::Click],
        "short motion must click once"
    );
    trace.borrow_mut().clear();
    send(3, PointerPhase::Down, 20.0);
    send(3, PointerPhase::Move, 30.0);
    send(3, PointerPhase::Up, 30.0);
    assert_eq!(
        &*trace.borrow(),
        &[
            Phase::Start(Offset::new(30., 10.)),
            Phase::Drop(Offset::new(30., 10.))
        ],
        "a drag must not click the underlying button"
    );
}

/// T3 uses pointer-activated dnd-kit scrolling: a 20% edge zone, up to
/// ten logical pixels per 5 ms at the edge, and per-direction intent.
pub(crate) const SCROLL_INTERVAL: std::time::Duration = std::time::Duration::from_millis(5);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct ScrollIntent {
    backward: bool,
    forward: bool,
}

impl ScrollIntent {
    pub(crate) fn observe(&mut self, dx: f32) {
        self.backward |= dx < 0.0;
        self.forward |= dx > 0.0;
    }
}

pub(crate) fn edge_scroll_step(
    clip: Rect,
    pointer: Offset,
    offset: f32,
    min: f32,
    max: f32,
    intent: ScrollIntent,
) -> f32 {
    let left = clip.origin.x;
    let right = left + clip.size.width;
    let threshold = clip.size.width * 0.20;
    if threshold <= 0.0 || !threshold.is_finite() || !pointer.x.is_finite() {
        return 0.0;
    }
    if offset < max && pointer.x >= right - threshold && intent.forward {
        (10.0 * (pointer.x - (right - threshold)) / threshold).min(max - offset)
    } else if offset > min && pointer.x <= left + threshold && intent.backward {
        (-10.0 * ((left + threshold) - pointer.x) / threshold).max(min - offset)
    } else {
        0.0
    }
}

#[test]
fn edge_scroll_uses_pointer_intent_reference_width_and_live_bounds() {
    let clip = Rect::from_origin_size(Offset::new(100.0, 8.0), Size::new(200.0, 24.0));
    let mut intent = ScrollIntent::default();
    let near = Offset::new(280.0, 20.0);
    assert_eq!(edge_scroll_step(clip, near, 10.0, 0.0, 80.0, intent), 0.0);
    intent.observe(6.0);
    assert_eq!(edge_scroll_step(clip, near, 10.0, 0.0, 80.0, intent), 5.0);
    assert_eq!(edge_scroll_step(clip, near, 78.0, 0.0, 80.0, intent), 2.0);
    assert_eq!(edge_scroll_step(clip, near, 80.0, 0.0, 80.0, intent), 0.0);
    let other = Offset::new(120.0, 20.0);
    assert_eq!(edge_scroll_step(clip, other, 10.0, 0.0, 80.0, intent), 0.0);
    intent.observe(-3.0);
    assert_eq!(edge_scroll_step(clip, other, 10.0, 0.0, 80.0, intent), -5.0);
    assert_eq!(edge_scroll_step(clip, other, 1.0, 0.0, 80.0, intent), -1.0);
    assert_eq!(
        edge_scroll_step(clip, Offset::new(200.0, 20.0), 10.0, 0.0, 80.0, intent),
        0.0
    );
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct MeasuredStrip {
    pub(crate) revision: u64,
    pub(crate) keys: Vec<incular::widgets::GlobalKey>,
    pub(crate) scroll: f32,
    pub(crate) clip: Rect,
    pub(crate) tabs: Vec<Rect>,
}

impl MeasuredStrip {
    pub(crate) fn at_scroll(&self, scroll: f32) -> Self {
        let mut frame = self.clone();
        let dx = self.scroll - scroll;
        for bounds in &mut frame.tabs {
            bounds.origin.x += dx;
        }
        frame.scroll = scroll;
        frame
    }

    pub(crate) fn preview(
        &self,
        from: usize,
        pointer_delta: Offset,
        scroll: f32,
    ) -> Option<SortPreview> {
        let shifted = self.at_scroll(scroll);
        let requested = pointer_delta + Offset::new(scroll - self.scroll, 0.0);
        sort_preview(&shifted, from, requested)
    }
}

pub(crate) fn queue_measured_strip(
    cx: &incular::runtime::BuildContext,
    clip: incular::widgets::GlobalKey,
    tabs: Vec<incular::widgets::GlobalKey>,
    sink: std::sync::Arc<std::sync::Mutex<Option<MeasuredStrip>>>,
    revision: u64,
    scroll: f32,
) {
    cx.dispatch(move |runtime| {
        let owner = runtime.dispatcher();
        incular::animation::add_post_frame_callback(move |_| {
            owner.dispatch(move |runtime| {
                let bounds = |key: incular::widgets::GlobalKey| {
                    let id = runtime.tree().element_with_key(&key.into())?;
                    runtime.tree().element_bounds(id)
                };
                let sample =
                    bounds(clip).zip(tabs.iter().copied().map(bounds).collect::<Option<Vec<_>>>());
                let mut latest = sink.lock().unwrap();
                if latest.as_ref().is_none_or(|old| old.revision <= revision) {
                    *latest = sample.map(|(clip, measured_tabs)| MeasuredStrip {
                        revision,
                        keys: tabs,
                        scroll,
                        clip,
                        tabs: measured_tabs,
                    });
                }
            });
        });
        runtime.request_frame();
    });
}

#[test]
fn measured_strip_reads_actual_unclipped_tab_geometry_after_layout() {
    use incular::runtime::Application;
    use incular::widgets::GlobalKey;
    let clip = GlobalKey::new();
    let tabs = [GlobalKey::new(), GlobalKey::new(), GlobalKey::new()];
    let measured = std::sync::Arc::new(std::sync::Mutex::new(None::<MeasuredStrip>));
    let receiver = measured.clone();
    let mut app = Application::new(move |cx| {
        queue_measured_strip(cx, clip, tabs.to_vec(), measured.clone(), 1, 0.0);
        let children = tabs
            .into_iter()
            .zip([52.0, 118.0, 84.0])
            .map(|(key, width)| Widget::box_(Size::new(width, 24.0), Color::WHITE).with_key(key));
        let row = Row::new(children)
            .spacing(4.0)
            .main_axis_size(MainAxisSize::Min);
        incular::widgets::Directionality::new(
            incular::widgets::TextDirection::Ltr,
            Widget::from(SingleChildScrollView::new(row).scroll_direction(Axis::Horizontal))
                .with_key(clip),
        )
        .into()
    })
    .unwrap();
    let viewport = Constraints::tight(Size::new(180.0, 24.0));
    let window = app.primary_window();
    for _ in 0..10 {
        app.process_runtime_work();
        app.run_window_frame_at(window, viewport, std::time::Instant::now())
            .unwrap();
        app.process_runtime_work();
        if receiver.lock().unwrap().is_some() {
            break;
        }
    }
    let geometry = receiver
        .lock()
        .unwrap()
        .take()
        .expect("bounds were collected");
    assert_eq!(geometry.clip.size, Size::new(180.0, 24.0));
    assert_eq!(
        geometry
            .tabs
            .iter()
            .map(|rect| rect.origin.x)
            .collect::<Vec<_>>(),
        vec![0.0, 56.0, 178.0]
    );
    assert_eq!(
        geometry.tabs[2].size.width, 84.0,
        "the last tab is measured even when most of it is clipped"
    );
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SortPreview {
    pub(crate) target: usize,
    pub(crate) active_shift: f32,
    pub(crate) sibling_shifts: Vec<f32>,
}

pub(crate) fn sort_preview(
    strip: &MeasuredStrip,
    from: usize,
    pointer_delta: Offset,
) -> Option<SortPreview> {
    let slots = strip
        .tabs
        .iter()
        .map(|rect| (rect.origin.x, rect.origin.x + rect.size.width))
        .collect::<Vec<_>>();
    let clip = (
        strip.clip.origin.x,
        strip.clip.origin.x + strip.clip.size.width,
    );
    let target = destination(&slots, from, pointer_delta.x, clip)?;
    let (left, right) = slots[from];
    let requested = pointer_delta.x;
    let active_shift = if left + requested <= clip.0 {
        clip.0 - left
    } else if right + requested >= clip.1 {
        clip.1 - right
    } else {
        requested
    };
    let width = right - left;
    let sibling_shifts = slots
        .iter()
        .enumerate()
        .map(|(index, &(left, right))| {
            if from < index && index <= target {
                -width - (left - slots[index - 1].1)
            } else if target <= index && index < from {
                width + (slots[index + 1].0 - right)
            } else {
                0.0
            }
        })
        .collect();
    Some(SortPreview {
        target,
        active_shift,
        sibling_shifts,
    })
}

#[test]
fn drag_preview_shifts_only_intervening_tabs_and_clips_the_dragged_surface() {
    let rect = |x, width| Rect::from_origin_size(Offset::new(x, 0.0), Size::new(width, 24.0));
    let strip = MeasuredStrip {
        revision: 42,
        keys: Vec::new(),
        scroll: 0.0,
        clip: rect(100.0, 350.0),
        tabs: vec![
            rect(100.0, 110.0),
            rect(214.0, 52.0),
            rect(270.0, 94.0),
            rect(368.0, 58.0),
        ],
    };
    assert_eq!(
        sort_preview(&strip, 0, Offset::new(130.0, 300.0)),
        Some(SortPreview {
            target: 2,
            active_shift: 130.0,
            sibling_shifts: vec![0.0, -114.0, -114.0, 0.0],
        })
    );
    assert_eq!(
        sort_preview(&strip, 2, Offset::new(-900.0, -900.0)),
        Some(SortPreview {
            target: 0,
            active_shift: -170.0,
            sibling_shifts: vec![98.0, 98.0, 0.0, 0.0],
        })
    );
    assert_eq!(
        sort_preview(&strip, 1, Offset::new(900.0, 4.0)),
        Some(SortPreview {
            target: 3,
            active_shift: 184.0,
            sibling_shifts: vec![0.0, 0.0, -56.0, -56.0],
        })
    );
    let (delta, scroll) = (Offset::new(10.0, 0.0), 95.0);
    let shifted = strip.at_scroll(scroll);
    assert_eq!(shifted.tabs[1].origin.x, 119.0);
    assert_eq!(shifted.clip, strip.clip);
    assert_eq!(
        strip.preview(1, delta, scroll),
        Some(SortPreview {
            target: 2,
            active_shift: 105.0,
            sibling_shifts: vec![0.0, 0.0, -56.0, 0.0],
        })
    );
}
