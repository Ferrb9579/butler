//! Lets this phone in to a server with an address and a code.

use super::{framed, title};
use crate::{
    look::{Look, stack, wide},
    phone::{Phone, device_name},
};
use incular::{
    material::{FilledButton, InputDecoration, TextField, TextInputAction, TextInputType},
    prelude::*,
};

pub fn view(look: &Look, phone: &Phone) -> Widget {
    framed(
        look,
        phone,
        title(look, "Add a server"),
        Vec::new(),
        SingleChildScrollView::new(form(look, phone)).into(),
    )
}

/// Also what the first page shows while there is no server.
pub fn form(look: &Look, phone: &Phone) -> Widget {
    let pairing = phone.pairing();
    let named = |name: &'static str, field: TextField| {
        stack(
            [look.strong(name).into(), field.semantic_label(name).into()],
            6.0,
        )
    };
    let (typed, sent) = (phone.clone(), phone.clone());
    let mut parts: Vec<Widget> = vec![
        look.text("On the computer that runs Butler's server, make a code for this phone:")
            .into(),
        Container::new()
            .padding(EdgeInsets::symmetric(14.0, 12.0))
            .decoration(
                BoxDecoration::new()
                    .color(look.colors.surface_container)
                    .border_radius(BorderRadius::circular(12.0)),
            )
            .child(Text::new("butler-server pair").style(look.mono(14.0)))
            .into(),
        named(
            "Address",
            TextField::new(phone.address().clone())
                .input_decoration(
                    InputDecoration::new()
                        .hint_text("my-server:4100")
                        .helper_text("Its Tailscale name or address"),
                )
                .keyboard_type(TextInputType::Url)
                .text_input_action(TextInputAction::Next)
                .enabled(!pairing),
        ),
        named(
            "Code",
            TextField::new(phone.code().clone())
                .input_decoration(InputDecoration::new().hint_text("ABCD-2345"))
                .text_input_action(TextInputAction::Done)
                .enabled(!pairing)
                .on_submit(move |_| typed.pair()),
        ),
    ];
    if let Some(problem) = phone.problem() {
        parts.push(
            Text::new(problem)
                .style(look.style(14.0, FontWeight::W500, look.colors.error))
                .into(),
        );
    }
    parts.push(
        SizedBox::new()
            .height(48.0)
            .child(
                FilledButton::with_child(wide(if pairing {
                    "Pairing…"
                } else {
                    "Pair this phone"
                }))
                .enabled(!pairing)
                .on_click(move || sent.pair()),
            )
            .into(),
    );
    parts.push(
        look.muted(format!(
            "The server will list this phone as {}. Whoever holds it can then run commands there.",
            device_name()
        ))
        .into(),
    );
    Padding::new(EdgeInsets::only(20.0, 12.0, 20.0, 32.0), stack(parts, 18.0)).into()
}
