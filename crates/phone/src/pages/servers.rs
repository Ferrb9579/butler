//! The servers this phone is paired with, and who else has access to them.

use super::{framed, strip, title, trouble};
use crate::{
    look::{Look, stack},
    phone::{Confirm, Page, Phone, Sheet, ago},
};
use butler_protocol::{ServerId, client::Status};
use incular::{
    material::{FilledButton, Icons, ListTile, OutlinedButton},
    prelude::*,
};
use std::rc::Rc;

pub fn all(look: &Look, phone: &Phone) -> Widget {
    let mut rows: Vec<Widget> = phone
        .servers()
        .iter()
        .map(|known| {
            let (phone, id) = (phone.clone(), known.saved.id);
            let connected = known.status == Status::Connected;
            let color = if connected {
                look.green()
            } else {
                look.colors.on_surface_variant
            };
            ListTile::new(look.strong(&known.saved.name))
                .subtitle(look.muted(known.saved.address.to_string()))
                .leading(look.icon(Icons::DNS, 24.0, color))
                .trailing(look.muted(if connected {
                    "Connected"
                } else {
                    "Not connected"
                }))
                .on_tap(move || {
                    phone.ask_for_devices(id);
                    phone.show(Page::Server(id));
                })
                .into()
        })
        .collect();
    let adding = phone.clone();
    rows.push(
        ListTile::new(look.strong("Add a server"))
            .leading(look.icon(Icons::ADD, 24.0, look.colors.primary))
            .on_tap(move || adding.ask_to_pair(None))
            .into(),
    );
    framed(
        look,
        phone,
        title(look, "Servers"),
        Vec::new(),
        SingleChildScrollView::new(stack(rows, 0.0)).into(),
    )
}

pub fn one(look: &Look, phone: &Phone, id: ServerId) -> Widget {
    let servers = phone.servers();
    let Some(known) = servers.iter().find(|known| known.saved.id == id) else {
        return SizedBox::shrink().into();
    };
    let mut rows = Vec::new();
    if let Some(words) = trouble(&known.saved.name, &known.status) {
        rows.push(strip(
            look,
            &words,
            matches!(known.status, Status::Refused(_)),
        ));
    }
    let fact = |label: &str, value: String| -> Widget {
        ListTile::new(look.text(value))
            .subtitle(look.muted(label))
            .into()
    };
    rows.push(fact("Address", known.saved.address.to_string()));
    let agents = known.overview().providers.iter();
    let agents: Vec<_> = agents.map(|provider| provider.label()).collect();
    if !agents.is_empty() {
        rows.push(fact("Agents", agents.join(", ")));
    }
    if matches!(known.status, Status::Refused(_)) {
        let phone = phone.clone();
        rows.push(
            Padding::new(
                EdgeInsets::symmetric(16.0, 8.0),
                FilledButton::new("Pair again").on_click(move || phone.ask_to_pair(Some(id))),
            )
            .into(),
        );
    }
    if !known.devices.is_empty() {
        rows.push(look.label("Devices with access"));
    }
    for device in &known.devices {
        let own = device.id == known.saved.device;
        let seen = ago(device.seen_at_millis).unwrap_or_default();
        let mut row = ListTile::new(look.text(&device.name)).subtitle(look.muted(if own {
            "This phone".to_owned()
        } else {
            format!("Last connected {seen}")
        }));
        if !own {
            let (phone, dialog) = (phone.clone(), device.clone());
            row = row.trailing(asking(
                look,
                &phone.clone(),
                "Remove",
                format!("Remove {}?", dialog.name),
                "It is disconnected at once and needs a new code to come back.",
                move || phone.revoke(id, dialog.id),
            ));
        }
        rows.push(row.into());
    }
    let forgetting = phone.clone();
    rows.push(
        Padding::new(
            EdgeInsets::only(16.0, 28.0, 16.0, 32.0),
            asking(
                look,
                phone,
                "Forget this server",
                format!("Forget {}?", known.saved.name),
                "This phone loses its access. The chats stay on the server.",
                move || forgetting.forget(id),
            ),
        )
        .into(),
    );
    framed(
        look,
        phone,
        title(look, &known.saved.name),
        Vec::new(),
        SingleChildScrollView::new(stack(rows, 0.0)).into(),
    )
}

/// A button that asks first.
fn asking(
    look: &Look,
    phone: &Phone,
    button: &'static str,
    title: String,
    words: &'static str,
    act: impl Fn() + 'static,
) -> Widget {
    let (phone, act) = (phone.clone(), Rc::new(act));
    OutlinedButton::with_child(Text::new(button).style(look.style(
        14.0,
        FontWeight::W500,
        look.colors.error,
    )))
    .on_click(move || {
        phone.open_sheet(Sheet::Confirm(Confirm {
            title: title.clone(),
            words,
            button,
            act: act.clone(),
        }));
    })
    .into()
}
