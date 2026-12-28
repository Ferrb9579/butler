//! A floating panel anchored to a control. It prefers the space above, since
//! Butler's controls sit in the composer at the bottom of the window.

use crate::empty_workspace::{RULE, WHITE};
use incular::{
    prelude::*,
    widgets::{MenuController, RawMenuAnchor},
};

const GAP: f32 = 6.0;
const MARGIN: f32 = 8.0;

/// `size` is the panel's fixed size; the content fills it.
pub fn above(
    menu: &MenuController,
    size: Size,
    anchor: Widget,
    content: impl Fn() -> Widget + 'static,
) -> Widget {
    let dismiss = menu.clone();
    RawMenuAnchor::new(menu.clone(), move |_, info| {
        let width = size.width.min(info.overlay_size.width - 2.0 * MARGIN);
        let height = size.height.min(info.overlay_size.height - 2.0 * MARGIN);
        let anchor = info.anchor_rect;
        let x = anchor
            .origin
            .x
            .min(info.overlay_size.width - width - MARGIN)
            .max(MARGIN);
        let over = anchor.origin.y - GAP - height;
        let y = if over >= MARGIN {
            over
        } else {
            (anchor.origin.y + anchor.size.height + GAP)
                .min(info.overlay_size.height - height - MARGIN)
                .max(MARGIN)
        };
        let panel = Container::new()
            .width(width)
            .height(height)
            .decoration(
                BoxDecoration::new()
                    .color(WHITE)
                    .border(Border::new(1.0, RULE))
                    .border_radius(BorderRadius::circular(10.0))
                    .box_shadow([BoxShadow::new(
                        Color::rgba(0, 0, 0, 26),
                        Offset::new(0.0, 8.0),
                        24.0,
                        -4.0,
                    )]),
            )
            .child(ClipRRect::new(10.0, content()));
        let outside = dismiss.clone();
        let escape = dismiss.clone();
        let panel = Focus::new(panel)
            .can_request_focus(false)
            .on_key_event(move |_, event| {
                if event.state.is_down() && event.code == Code::Escape {
                    escape.close();
                    KeyEventResult::Handled
                } else {
                    KeyEventResult::Ignored
                }
            });
        let region = TapRegion::new(panel)
            .group_id(info.tap_region_group_id.clone())
            .on_tap_outside(move |_| outside.close());
        Stack::new([Positioned::new(region).left(x).top(y).width(width)]).into()
    })
    .child(anchor)
    .into()
}

pub fn toggle(menu: &MenuController) -> impl Fn() + 'static {
    let menu = menu.clone();
    move || {
        if menu.is_open() {
            menu.close();
        } else {
            menu.open(None);
        }
    }
}
