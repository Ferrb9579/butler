//! What rises over a page: choices at the bottom, and questions in the middle.

use super::{options, terminal};
use crate::{
    look::{Look, stack},
    phone::{Confirm, Phone, Sheet},
};
use incular::{
    material::{AlertDialog, Material, TextButton},
    prelude::*,
};

/// The shade over the page and the sheet on it.
pub fn cover(look: &Look, phone: &Phone, sheet: Sheet) -> [Widget; 2] {
    let closing = phone.clone();
    let shade = Semantics::new(
        GestureDetector::new(Container::new().color(Color::rgba(0, 0, 0, 120)))
            .on_tap(move || closing.close_sheet()),
    )
    .label("Close")
    .motion(|motion| {
        motion
            .enter(|pose| pose.opacity(0.0))
            .exit(|pose| pose.opacity(0.0))
            .transition(Transition::ease(ms(180)))
    })
    .with_key("shade");
    let sheet = match sheet {
        Sheet::Confirm(confirm) => question(look, phone, confirm),
        sheet => bottom(look, phone, sheet),
    };
    [shade, sheet]
}

fn bottom(look: &Look, phone: &Phone, sheet: Sheet) -> Widget {
    let (look, phone) = (look.clone(), phone.clone());
    Builder::new(move |context| {
        phone.changed();
        let content = match &sheet {
            Sheet::Place(chat) => options::places(&look, &phone, *chat),
            Sheet::Options(chat) => options::choices(&look, &phone, *chat),
            Sheet::Terminal(desk, id) => terminal::choices(&look, &phone, *desk, *id),
            Sheet::Confirm(_) => SizedBox::shrink().into(),
        };
        let handle = Padding::new(
            EdgeInsets::only(0.0, 12.0, 0.0, 0.0),
            Center::new(
                Container::new().width(32.0).height(4.0).decoration(
                    BoxDecoration::new()
                        .color(look.colors.outline)
                        .border_radius(BorderRadius::circular(2.0)),
                ),
            )
            .height_factor(1.0),
        );
        let low = context.view_padding().bottom + 16.0;
        let content = Padding::new(EdgeInsets::only(0.0, 0.0, 0.0, low), content);
        let most = Constraints::new(0.0, 640.0, 0.0, context.viewport().height * 0.75);
        let content = ConstrainedBox::new(
            most,
            match sheet {
                // A list that can scroll is as tall as it may be.
                Sheet::Terminal(..) => content.into(),
                _ => Widget::from(SingleChildScrollView::new(content)),
            },
        );
        let panel = Material::new(stack([handle.into(), content.into()], 0.0))
            .color(look.colors.surface_container_low)
            .border_radius(BorderRadius::vertical(
                Radius::circular(28.0),
                Radius::circular(0.0),
            ));
        Align::new(
            Alignment::BOTTOM_CENTER,
            // Taps beside a row must not reach the shade.
            GestureDetector::new(panel).on_tap(|| {}),
        )
        .into()
    })
    .motion(|motion| {
        motion
            .enter(|pose| pose.y(420.0).opacity(0.0))
            .exit(|pose| pose.y(420.0).opacity(0.0))
            .transition(Transition::ease(ms(240)))
    })
    .with_key("sheet")
}

fn question(look: &Look, phone: &Phone, confirm: Confirm) -> Widget {
    let (no, yes) = (phone.clone(), phone.clone());
    let act = confirm.act;
    let dialog = AlertDialog::new()
        .title_text(confirm.title)
        .content(look.muted(confirm.words))
        .actions([
            Widget::from(TextButton::new("Cancel").on_click(move || no.close_sheet())),
            TextButton::with_child(Text::new(confirm.button).style(look.style(
                14.0,
                FontWeight::W600,
                look.colors.error,
            )))
            .on_click(move || {
                yes.close_sheet();
                act();
            })
            .into(),
        ]);
    Widget::from(Center::new(dialog)).with_key("question")
}
