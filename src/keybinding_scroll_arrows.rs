//! Hover-only affordance for the T3 command Select's scroll boundaries.
//! Edge normalization and row stepping mirror Base UI v1.9.0's
//! SelectScrollArrow; the 24px hit area and 48px fade come from T3 select.tsx.
use super::{icon, ink_color};
use incular::{
    animation::scheduler::{
        FrameDeadlineHandle, current_system_frame_time, schedule_frame_deadline,
    },
    prelude::*,
    rendering::{GradientStop, GradientStops, LinearGradient},
    widgets::{ExcludeSemantics, HitTestBehavior, MouseRegion},
};
use std::{
    cell::RefCell,
    rc::{Rc, Weak},
    time::{Duration, Instant},
};

pub(super) const LIST_PADDING: f32 = 4.0;
pub(super) const HEIGHT: f32 = 24.0;
const EDGE_TOLERANCE: f32 = 1.0;
const INTERVAL: Duration = Duration::from_millis(40);

fn normalized(offset: f32, max: f32) -> f32 {
    let offset = offset.clamp(0.0, max);
    let distance_to_end = max - offset;
    if offset <= EDGE_TOLERANCE && offset <= distance_to_end {
        0.0
    } else if distance_to_end <= EDGE_TOLERANCE {
        max
    } else {
        offset
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Direction {
    Up,
    Down,
}

impl Direction {
    pub(super) fn visible(self, offset: f32, max: f32) -> bool {
        let offset = normalized(offset, max);
        match self {
            Self::Up => offset > 0.0,
            Self::Down => offset < max,
        }
    }

    fn target(self, offset: f32, viewport: f32, max: f32, row: f32, count: usize) -> f32 {
        let first = LIST_PADDING;
        let offset = normalized(offset, max);
        let target = match self {
            Self::Up => {
                let top = offset + HEIGHT - EDGE_TOLERANCE;
                let visible = (0..count).find(|i| first + *i as f32 * row >= top);
                visible
                    .and_then(|i| i.checked_sub(1))
                    .map_or(0.0, |i| first + i as f32 * row - HEIGHT)
            }
            Self::Down => {
                let bottom = offset + viewport - HEIGHT + EDGE_TOLERANCE;
                let first_cut = (0..count).find(|i| first + (*i + 1) as f32 * row > bottom);
                first_cut
                    .filter(|i| *i > 0)
                    .map_or(max, |i| first + (i + 1) as f32 * row - viewport + HEIGHT)
            }
        };
        normalized(target, max)
    }

    pub(super) fn positioned(
        self,
        control: ScrollArrows,
        row: f32,
        count: usize,
        compact: bool,
    ) -> [Positioned; 2] {
        let edge = |layer: Widget, inset: f32| match self {
            Self::Up => Positioned::new(layer).left(inset).right(inset).top(inset),
            Self::Down => Positioned::new(layer)
                .left(inset)
                .right(inset)
                .bottom(inset),
        };
        let fade_height = HEIGHT * 2.0;
        let (start, end) = match self {
            Self::Up => (Offset::ZERO, Offset::new(0.0, fade_height)),
            Self::Down => (Offset::new(0.0, fade_height), Offset::ZERO),
        };
        let fade = Container::new().height(fade_height).decoration(
            BoxDecoration::new()
                .border_radius(BorderRadius::circular(7.0))
                .gradient(LinearGradient::new(
                    start,
                    end,
                    GradientStops::new(vec![
                        GradientStop {
                            offset: 0.5,
                            color: Color::WHITE,
                        },
                        GradientStop {
                            offset: 1.0,
                            color: Color::rgba(255, 255, 255, 0),
                        },
                    ]),
                )),
        );
        let name = match self {
            Self::Up => "chevron-up",
            Self::Down => "chevron-down",
        };
        let leave = control.clone();
        let arrow = MouseRegion::new(
            Container::new()
                .height(HEIGHT)
                .alignment(Alignment::CENTER)
                .child(icon(name, if compact { 18.0 } else { 16.0 }, ink_color())),
        )
        .hit_test_behavior(HitTestBehavior::Opaque)
        .on_hover(move |event| {
            if event.kind == PointerDeviceKind::Mouse
                && !event.synthesized
                && event.delta != Offset::ZERO
            {
                control.begin(self, row, count, event.time);
            }
        })
        .on_exit(move |_| leave.stop_direction(self));
        [
            edge(IgnorePointer::new(fade).into(), 1.0),
            edge(ExcludeSemantics::new(arrow).into(), 0.0),
        ]
    }
}

struct State {
    scroll: ScrollController,
    highlighted: Signal<bool>,
    scheduled: RefCell<Option<(Direction, FrameDeadlineHandle)>>,
}

#[derive(Clone)]
pub(super) struct ScrollArrows(Rc<State>);

impl ScrollArrows {
    pub(super) fn new(scroll: ScrollController, highlighted: Signal<bool>) -> Self {
        Self(Rc::new(State {
            scroll,
            highlighted,
            scheduled: RefCell::new(None),
        }))
    }

    pub(super) fn stop(&self) {
        self.0.scheduled.borrow_mut().take();
    }

    fn stop_direction(&self, direction: Direction) {
        let mut scheduled = self.0.scheduled.borrow_mut();
        if scheduled
            .as_ref()
            .is_some_and(|(active, _)| *active == direction)
        {
            scheduled.take();
        }
    }

    fn begin(&self, direction: Direction, row: f32, count: usize, now: Instant) {
        if self
            .0
            .scheduled
            .borrow()
            .as_ref()
            .is_some_and(|(active, _)| *active == direction)
        {
            return;
        }
        self.stop();
        self.0.highlighted.set(false);
        State::schedule(&self.0, direction, row, count, now);
    }
}

impl State {
    fn schedule(state: &Rc<Self>, direction: Direction, row: f32, count: usize, now: Instant) {
        let weak = Rc::downgrade(state);
        let deadline = schedule_frame_deadline(now + INTERVAL, move |_| {
            Self::tick(
                &weak,
                direction,
                row,
                count,
                current_system_frame_time().unwrap_or_else(Instant::now),
            );
        });
        *state.scheduled.borrow_mut() = Some((direction, deadline));
    }

    fn tick(weak: &Weak<Self>, direction: Direction, row: f32, count: usize, frame: Instant) {
        let Some(state) = weak.upgrade() else { return };
        state.scheduled.borrow_mut().take();
        let scroll = &state.scroll;
        if !scroll.has_clients() {
            return;
        }
        let raw = scroll.offset();
        let max = scroll.max_offset();
        let offset = normalized(raw, max);
        if raw != offset {
            scroll.jump_to(offset);
        }
        if !direction.visible(offset, max) {
            return;
        }
        state.highlighted.set(false);
        let next = direction.target(offset, scroll.viewport_extent(), max, row, count);
        if next != offset {
            scroll.jump_to(next);
        }
        if direction.visible(next, max) {
            Self::schedule(&state, direction, row, count, frame);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn source_scroll_arrows_advance_one_fully_visible_row_per_tick() {
        let viewport = 288.0;
        let count = 27;
        let max = count as f32 * 28.0 + 2.0 * LIST_PADDING - viewport;
        assert!(!Direction::Up.visible(0.0, max));
        assert!(Direction::Down.visible(0.0, max));
        assert_eq!(
            Direction::Down.target(0.0, viewport, max, 28.0, count),
            20.0
        );
        assert_eq!(
            Direction::Down.target(20.0, viewport, max, 28.0, count),
            48.0
        );
        assert_eq!(Direction::Up.target(48.0, viewport, max, 28.0, count), 36.0);
        assert_eq!(Direction::Up.target(36.0, viewport, max, 28.0, count), 8.0);
        assert_eq!(Direction::Up.target(8.0, viewport, max, 28.0, count), 0.0);
        assert_eq!(
            Direction::Down.target(max - 2.0, viewport, max, 28.0, count),
            max
        );
        assert!(!Direction::Down.visible(max - 1.0, max));
        assert_eq!(normalized(0.4, 1.5), 0.0);
        assert_eq!(normalized(1.1, 1.5), 1.5);
        assert_eq!(normalized(0.75, 1.5), 0.0);
        assert_eq!(normalized(max - 0.75, max), max);
    }
}
