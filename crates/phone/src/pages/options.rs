//! Where a chat runs, with which model, and what it may do without asking.

use crate::{
    look::{Look, line, named, option, stack},
    phone::{Chat, Phone, Sheet},
};
use butler_agent::{Effort, InteractionMode, RuntimeMode, catalog};
use butler_protocol::TurnOptions;
use incular::{
    material::{ChoiceChip, Icons, InkWell, ListTile, MaterialIcon, SwitchListTile},
    prelude::*,
};

/// What an empty chat shows: where it will run.
pub fn place(look: &Look, phone: &Phone, chat: Chat) -> Widget {
    let name = phone
        .with(chat.server, |known| {
            let project = known.project(chat.project);
            let name = project.map_or("Pick a project", |it| &it.name);
            (name.to_owned(), known.saved.name.clone())
        })
        .unwrap_or_default();
    let spoken = format!("Project: {} on {}", name.0, name.1);
    let opening = phone.clone();
    let pick = named(
        InkWell::new(
            Container::new()
                .padding(EdgeInsets::symmetric(16.0, 12.0))
                .decoration(
                    BoxDecoration::new()
                        .border(Border::new(1.0, look.colors.outline_variant))
                        .border_radius(BorderRadius::circular(16.0)),
                )
                .child(
                    Row::new([
                        look.icon(Icons::FOLDER, 22.0, look.colors.primary),
                        Widget::from(Flexible::new(
                            Column::new([
                                line(look.strong(&name.0)),
                                line(look.muted(format!("on {}", name.1))),
                            ])
                            .main_axis_size(MainAxisSize::Min)
                            .cross_axis_alignment(CrossAxisAlignment::Start),
                        )),
                        look.icon(Icons::EXPAND_MORE, 22.0, look.colors.on_surface_variant),
                    ])
                    .spacing(14.0)
                    .main_axis_size(MainAxisSize::Min)
                    .cross_axis_alignment(CrossAxisAlignment::Center),
                ),
        )
        .border_radius(BorderRadius::circular(16.0))
        .on_tap(move || opening.open_sheet(Sheet::Place(chat))),
        spoken,
    );
    Center::new(Padding::new(
        EdgeInsets::all(24.0),
        Column::new([
            Text::new("What's next?")
                .style(look.style(24.0, FontWeight::W600, look.colors.on_surface))
                .into(),
            pick,
        ])
        .main_axis_size(MainAxisSize::Min)
        .spacing(18.0),
    ))
    .into()
}

fn model_name(options: &TurnOptions) -> String {
    catalog::find(&options.model).map_or_else(
        || options.model.model.clone(),
        |model| model.name.to_owned(),
    )
}

fn mode_icon(mode: RuntimeMode) -> MaterialIcon {
    match mode {
        RuntimeMode::ApprovalRequired => Icons::LOCK,
        RuntimeMode::AutoAcceptEdits => Icons::EDIT,
        RuntimeMode::Auto => Icons::VERIFIED_USER,
        RuntimeMode::FullAccess => Icons::BOLT,
    }
}

/// Under the message: the model and what it may do. Opens the choices.
pub fn summary(look: &Look, phone: &Phone, chat: Chat) -> Widget {
    let Some(options) = phone.options(chat) else {
        return SizedBox::shrink().into();
    };
    let mut words = vec![model_name(&options)];
    if let Some(effort) = options.model.effort {
        words.push(effort.label().to_owned());
    }
    if options.interaction == InteractionMode::Plan {
        words.push("Plan".into());
    }
    let muted = look.colors.on_surface_variant;
    let phone = phone.clone();
    let words = words.join(" · ");
    let spoken = format!("{words}. {}", options.runtime.label());
    named(
        InkWell::new(Padding::new(
            EdgeInsets::symmetric(4.0, 12.0),
            Row::new([
                look.icon(mode_icon(options.runtime), 18.0, muted),
                Widget::from(Flexible::new(line(look.muted(words)))),
                look.icon(Icons::EXPAND_MORE, 18.0, muted),
            ])
            .spacing(6.0)
            .main_axis_size(MainAxisSize::Min)
            .cross_axis_alignment(CrossAxisAlignment::Center),
        ))
        .border_radius(BorderRadius::circular(12.0))
        .on_tap(move || phone.open_sheet(Sheet::Options(chat))),
        spoken,
    )
}

/// The sheet with every project of every server.
pub fn places(look: &Look, phone: &Phone, chat: Chat) -> Widget {
    let mut rows = vec![look.label("Where should it run?")];
    for known in phone.servers().iter() {
        for project in &known.overview().projects {
            let (server, id) = (known.saved.id, project.id);
            let moving = phone.clone();
            let on = (server, id) == (chat.server, chat.project);
            let under = format!("{} · {}", known.saved.name, project.folder);
            let spoken = format!("{}, {under}", project.name);
            let mut row = ListTile::new(look.strong(&project.name))
                .subtitle(look.muted(under))
                .leading(look.icon(Icons::FOLDER, 22.0, look.colors.on_surface_variant))
                .on_tap(move || {
                    moving.close_sheet();
                    moving.move_chat(chat, server, id);
                });
            if on {
                row = row.trailing(look.icon(Icons::CHECK, 22.0, look.colors.primary));
            }
            rows.push(option(row, spoken, on));
        }
    }
    stack(rows, 0.0)
}

/// The sheet with the models and permissions.
pub fn choices(look: &Look, phone: &Phone, chat: Chat) -> Widget {
    let Some(options) = phone.options(chat) else {
        return SizedBox::shrink().into();
    };
    let pick = |change: &dyn Fn(&mut TurnOptions)| {
        let (phone, mut options) = (phone.clone(), options.clone());
        change(&mut options);
        move || phone.pick(chat, options.clone())
    };
    let tick = |on: bool| on.then(|| look.icon(Icons::CHECK, 22.0, look.colors.primary));
    let mut rows = vec![look.label("What it may do")];
    for mode in RuntimeMode::ALL {
        let mut row = ListTile::new(look.strong(mode.label()))
            .subtitle(look.muted(mode.description()))
            .leading(look.icon(mode_icon(mode), 22.0, look.colors.on_surface_variant))
            .on_tap(pick(&|options| options.runtime = mode));
        if let Some(tick) = tick(mode == options.runtime) {
            row = row.trailing(tick);
        }
        let spoken = format!("{}. {}", mode.label(), mode.description());
        rows.push(option(row, spoken, mode == options.runtime));
    }
    let (planning, plan) = (phone.clone(), options.clone());
    rows.push(
        SwitchListTile::new(
            options.interaction == InteractionMode::Plan,
            look.strong("Plan first"),
        )
        .subtitle(look.muted("It proposes a plan and changes nothing."))
        .on_changed(move |on| {
            let mut plan = plan.clone();
            plan.interaction = if on {
                InteractionMode::Plan
            } else {
                InteractionMode::Default
            };
            planning.pick(chat, plan);
        })
        .into(),
    );
    let current = catalog::find(&options.model);
    if let Some(model) = current.filter(|model| !model.efforts.is_empty()) {
        rows.push(look.label("How hard it thinks"));
        let chips = model.efforts.iter().map(|&effort: &Effort| {
            let act = pick(&|options| options.model.effort = Some(effort));
            ChoiceChip::new(effort.label(), options.model.effort == Some(effort))
                .on_selected(move |_| act())
                .into()
        });
        let chips: Vec<Widget> = chips.collect();
        rows.push(
            Padding::new(
                EdgeInsets::symmetric(16.0, 4.0),
                Wrap::new(chips).spacing(8.0).run_spacing(4.0),
            )
            .into(),
        );
    }
    let providers = phone
        .with(chat.server, |known| known.overview().providers.clone())
        .unwrap_or_default();
    let conversation = phone.conversation(chat);
    let begun = conversation.and_then(|it| Some(it.exchanges.first()?.options.model.provider));
    for provider in providers {
        // A chat stays with the agent that knows it.
        if begun.is_some_and(|begun| begun != provider) {
            continue;
        }
        rows.push(look.label(format!("{} models", provider.label())));
        for model in catalog::models(provider).filter(|model| !model.legacy) {
            let on = options.model.provider == provider && options.model.model == model.id;
            let mut row = ListTile::new(look.strong(model.name)).on_tap(pick(&|options| {
                // The one that is on keeps how hard it thinks.
                if !on {
                    options.model = model.choice();
                }
            }));
            if let Some(tick) = tick(on) {
                row = row.trailing(tick);
            }
            rows.push(option(row, model.name, on));
        }
    }
    stack(rows, 0.0)
}
