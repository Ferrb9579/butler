//! What the phone tells while the app is put away.

use super::{framed, title};
use crate::{
    alerts::{self, Link, Wishes, system},
    look::{Look, named, stack},
    phone::Phone,
};
use incular::{
    material::{FilledButton, Icons, OutlinedButton, SwitchListTile, TextButton},
    prelude::*,
};

pub fn view(look: &Look, phone: &Phone) -> Widget {
    let (wishes, allowed) = (alerts::wishes(), alerts::allowed());
    let on = wishes.on == Some(true);
    let wanting = phone.clone();
    let mut rows = vec![switch(
        look,
        "Alerts on this phone",
        "Butler listens to your server while the app is put away. \
         Nothing goes through another company.",
        on,
        move |on| wanting.want_alerts(on),
    )];
    if on && !allowed.alerts {
        rows.push(hint(
            look,
            "Android does not let Butler show alerts.",
            "Open Android's settings",
            system::open_settings,
        ));
    }
    if on && allowed.alerts {
        rows.extend(state(look, phone));
        if !allowed.runs_freely {
            rows.push(hint(
                look,
                "To save battery, Android may stop Butler in the background. \
                 Then alerts are late or do not come.",
                "Let Butler run in the background",
                system::ask_to_run_freely,
            ));
        }
        rows.push(look.label("Tell me when an agent"));
        rows.extend(choices(look, phone, wishes));
        rows.push(look.label("While the phone is locked"));
        let (phone, now) = (phone.clone(), wishes);
        rows.push(switch(
            look,
            "Show which chat it is",
            "Otherwise it only says that an agent needs you.",
            wishes.names_when_locked,
            move |names_when_locked| {
                phone.wish(Wishes {
                    names_when_locked,
                    ..now
                });
            },
        ));
        rows.push(
            Padding::new(
                EdgeInsets::only(16.0, 16.0, 16.0, 32.0),
                OutlinedButton::new("Sounds and more in Android").on_click(system::open_settings),
            )
            .into(),
        );
    }
    framed(
        look,
        phone,
        title(look, "Alerts"),
        Vec::new(),
        SingleChildScrollView::new(stack(rows, 0.0)).into(),
    )
}

/// How it stands with each server.
fn state<'a>(look: &'a Look, phone: &'a Phone) -> impl Iterator<Item = Widget> + 'a {
    alerts::links().into_iter().filter_map(|(server, link)| {
        let name = phone.with(server, |known| known.saved.name.clone())?;
        let (icon, color, words) = match link {
            Link::Listening => (
                Icons::CHECK_CIRCLE,
                look.green(),
                format!("Listening to {name}"),
            ),
            Link::Connecting => (
                Icons::TIMELAPSE,
                look.colors.on_surface_variant,
                format!("Connecting to {name}…"),
            ),
            Link::OutOfReach => (
                Icons::WARNING_AMBER,
                look.amber(),
                format!("Can't reach {name}. Its alerts come when it is back."),
            ),
            Link::TooOld => (
                Icons::WARNING_AMBER,
                look.amber(),
                format!("The server on {name} is too old for alerts. Update it."),
            ),
            Link::Refused => (
                Icons::ERROR_OUTLINE,
                look.colors.error,
                format!("This phone has no access to {name} any more."),
            ),
        };
        let row = Row::new([
            look.icon(icon, 20.0, color),
            Widget::from(Expanded::new(look.muted(words))),
        ]);
        let row = row
            .spacing(12.0)
            .cross_axis_alignment(CrossAxisAlignment::Center);
        Some(Padding::new(EdgeInsets::symmetric(16.0, 8.0), row).into())
    })
}

fn choices(look: &Look, phone: &Phone, now: Wishes) -> [Widget; 4] {
    type Choice = (&'static str, &'static str, bool, fn(Wishes, bool) -> Wishes);
    let choices: [Choice; 4] = [
        (
            "Needs an approval",
            "It waits until you say yes or no.",
            now.approvals,
            |now, approvals| Wishes { approvals, ..now },
        ),
        (
            "Asks a question",
            "It waits for your answer.",
            now.questions,
            |now, questions| Wishes { questions, ..now },
        ),
        (
            "Is done",
            "Not for what you stop yourself.",
            now.finished,
            |now, finished| Wishes { finished, ..now },
        ),
        (
            "Ends with a problem",
            "Also when the server restarted meanwhile.",
            now.problems,
            |now, problems| Wishes { problems, ..now },
        ),
    ];
    choices.map(|(name, under, on, with)| {
        let phone = phone.clone();
        switch(look, name, under, on, move |on| phone.wish(with(now, on)))
    })
}

fn switch(
    look: &Look,
    name: &'static str,
    under: &'static str,
    on: bool,
    change: impl Fn(bool) + 'static,
) -> Widget {
    SwitchListTile::new(on, look.strong(name))
        .subtitle(look.muted(under))
        .semantic_label(name)
        .on_changed(change)
        .into()
}

/// Something that only Android can change.
fn hint(look: &Look, words: &str, button: &'static str, act: fn()) -> Widget {
    let button = OutlinedButton::new(button).on_click(act);
    Padding::new(
        EdgeInsets::symmetric(16.0, 8.0),
        Container::new()
            .padding(EdgeInsets::all(16.0))
            .decoration(
                BoxDecoration::new()
                    .color(look.colors.surface_container)
                    .border_radius(BorderRadius::circular(16.0)),
            )
            .child(stack([look.text(words).into(), button.into()], 12.0)),
    )
    .into()
}

/// Asks once, under a chat in which an agent works. That is when the user is
/// about to put the phone away.
pub fn offer(look: &Look, phone: &Phone) -> Widget {
    let (yes, no) = (phone.clone(), phone.clone());
    let words = stack(
        [
            look.strong("Get an alert when the agent needs you?").into(),
            look.muted("Also when it is done. You can close the app meanwhile.")
                .into(),
        ],
        2.0,
    );
    let buttons = Row::new([
        named(
            TextButton::new("Not now").on_click(move || no.want_alerts(false)),
            "Not now",
        ),
        named(
            FilledButton::new("Turn on alerts").on_click(move || yes.want_alerts(true)),
            "Turn on alerts",
        ),
    ])
    .spacing(8.0)
    .main_axis_alignment(MainAxisAlignment::End);
    Padding::new(
        EdgeInsets::only(10.0, 6.0, 10.0, 0.0),
        Container::new()
            .padding(EdgeInsets::only(16.0, 14.0, 12.0, 8.0))
            .decoration(
                BoxDecoration::new()
                    .color(look.colors.surface_container_low)
                    .border(Border::new(1.0, look.colors.outline_variant))
                    .border_radius(BorderRadius::circular(20.0)),
            )
            .child(stack([words, buttons.into()], 8.0)),
    )
    .into()
}
