//! The hint beside a control that the pointer rests on. Pinned T3 tooltip.tsx.

use incular::{
    prelude::*,
    widgets::{RawTooltip, TooltipTriggerMode},
};
use std::time::Duration;

/// Base UI's own wait before a hint shows.
const DELAY: Duration = Duration::from_millis(600);
const SIDE_OFFSET: f32 = 4.0;
const COLLISION_PADDING: f32 = 5.0;

/// Shows `hint` above `child`, or below it with `prefer_below(true)`. Without
/// a look of its own, RawTooltip paints bare words on top of the control and
/// takes its clicks.
pub(crate) fn tip(hint: impl Into<String>, child: impl Into<Widget>) -> RawTooltip {
    let hint = hint.into();
    let words = hint.clone();
    RawTooltip::new(hint.clone(), child)
        .semantics_tooltip(hint)
        // A press on the control then also takes the hint away.
        .trigger_mode(TooltipTriggerMode::Hover)
        .hover_delay(DELAY)
        .exit_duration(Duration::ZERO)
        .ignore_pointer(true)
        .prefer_below(false)
        .vertical_offset(SIDE_OFFSET)
        .content(move || {
            Container::new()
                .constraints(Constraints::new(0.0, 320.0, 0.0, f32::INFINITY))
                .padding(EdgeInsets::symmetric(8.0, 4.0))
                .decoration(
                    BoxDecoration::new()
                        .color(crate::theme::rgba(255, 255, 255, 255))
                        .border(Border::new(1.0, crate::theme::rgba(228, 228, 231, 255)))
                        .border_radius(BorderRadius::circular(6.0)),
                )
                .child(
                    Text::new(words.clone()).style(
                        crate::typography::interface()
                            .font_size(12.0)
                            .line_height_absolute(16.5)
                            .color(crate::theme::rgba(24, 24, 27, 255)),
                    ),
                )
                .into()
        })
        .position_delegate(|at| {
            let half = at.target_size.height * 0.5 + at.vertical_offset;
            let max =
                |space: f32, size: f32| (space - size - COLLISION_PADDING).max(COLLISION_PADDING);
            let above = at.target.y - half - at.tooltip_size.height;
            let below = at.target.y + half;
            let bottom = max(at.overlay_size.height, at.tooltip_size.height);
            let y = match at.prefer_below {
                true if below <= bottom => below,
                false if above >= COLLISION_PADDING => above,
                true => above,
                false => below,
            };
            Offset::new(
                (at.target.x - at.tooltip_size.width * 0.5).clamp(
                    COLLISION_PADDING,
                    max(at.overlay_size.width, at.tooltip_size.width),
                ),
                y.clamp(COLLISION_PADDING, bottom),
            )
        })
}
