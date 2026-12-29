//! A provider's accounts and environment variables, on its settings page.
//! Pinned T3 ProviderInstanceCard.tsx and ProviderEnvironmentSection.tsx.

use crate::{
    empty_workspace::{ink_color, muted_color, rule_color},
    provider_programs::ProviderPrograms,
    pull_requests_page::{field, plain, problem_line, prose, row_of, say},
    settings_icons::icon,
    thread_details::ClipboardWriter,
    typography,
    ui::{Button, ButtonStyle, ButtonVariant},
};
use butler::{
    accounts::{self, AccountError, Accounts, USUAL},
    profile::Provider,
};
use incular::prelude::*;
use std::rc::Rc;

#[derive(Clone)]
pub struct AccountSettings {
    /// The provider and account whose variables are shown.
    shown: Signal<(Provider, String)>,
    name: TextEditingController,
    variable: TextEditingController,
    problem: Signal<Option<String>>,
}

impl AccountSettings {
    pub fn new() -> Self {
        Self {
            shown: Signal::new((Provider::Codex, USUAL.into())),
            name: TextEditingController::new(),
            variable: TextEditingController::new(),
            problem: Signal::new(None),
        }
    }

    fn settle<T>(&self, done: Result<T, AccountError>) -> Option<T> {
        match done {
            Ok(done) => {
                self.problem.set(None);
                Some(done)
            }
            Err(problem) => {
                self.problem.set(Some(problem.to_string()));
                None
            }
        }
    }

    pub fn view(
        &self,
        provider: Provider,
        programs: &ProviderPrograms,
        clipboard: &ClipboardWriter,
    ) -> Vec<Widget> {
        let accounts = programs.accounts();
        let all = accounts.of(provider);
        let (of, id) = self.shown.get();
        // An account of another provider, or one that is gone, is not shown.
        let current = all
            .iter()
            .find(|account| of == provider && account.id == id)
            .unwrap_or(&all[0]);
        let mut parts = Vec::new();
        if accounts::separable(provider) {
            let chips = all.iter().map(|account| {
                let on = account.id == current.id;
                let (settings, id) = (self.clone(), account.id.clone());
                Button::new(account.name.clone())
                    .style(if on {
                        plain().background(crate::theme::rgba(244, 244, 245, 255))
                    } else {
                        plain()
                    })
                    .on_click(move || {
                        settings.problem.set(None);
                        settings.shown.set((provider, id.clone()));
                    })
                    .into()
            });
            parts.push(row_of(chips.collect()));
            let (settings, programs) = (self.clone(), programs.clone());
            parts.push(entry(
                &self.name,
                "New account's name",
                "Another account, for example Work",
                "Add account",
                move || {
                    let name = settings.name.text();
                    let added = programs.change_accounts(|all| all.add(provider, &name));
                    if let Some(added) = settings.settle(added) {
                        settings.name.clear();
                        settings.shown.set((provider, added.id));
                    }
                },
            ));
        }
        let command = accounts.sign_in(provider, &current.id, ProviderPrograms::sign_in(provider));
        parts.push(prose(&format!(
            "{} keeps its own sign-in. To sign in, run this in a terminal:",
            if current.id == USUAL {
                provider.label().to_owned()
            } else {
                format!("“{}”", current.name)
            }
        )));
        parts.push(self.command(&command, clipboard));
        if current.id != USUAL {
            let (settings, programs, id) = (self.clone(), programs.clone(), current.id.clone());
            parts.push(row_of(vec![
                Button::new("Remove account")
                    .style(plain())
                    .on_click(move || {
                        settings.settle(programs.change_accounts(|all| all.remove(provider, &id)));
                    })
                    .into(),
            ]));
            parts.push(prose(
                "Its sign-in and sessions stay on disk. Threads that used it keep their text.",
            ));
        }
        parts.push(SizedBox::new().height(8.0).into());
        parts.push(say(
            "Environment variables",
            14.0,
            FontWeight::W500,
            ink_color(),
        ));
        parts.extend(self.variables(provider, &current.id, &accounts, programs));
        if let Some(problem) = self.problem.get() {
            parts.push(problem_line(&problem));
        }
        parts
    }

    fn command(&self, command: &str, clipboard: &ClipboardWriter) -> Widget {
        let (clipboard, text) = (clipboard.clone(), command.to_owned());
        Container::new()
            .padding(EdgeInsets::from_ltrb(12.0, 6.0, 6.0, 6.0))
            .decoration(
                BoxDecoration::new()
                    .color(crate::theme::rgba(250, 250, 250, 255))
                    .border(Border::new(1.0, rule_color()))
                    .border_radius(BorderRadius::circular(8.0)),
            )
            .child(
                Row::new([
                    Widget::from(Expanded::new(
                        Text::new(command).style(
                            typography::monospace()
                                .font_size(12.0)
                                .line_height_absolute(18.0)
                                .color(ink_color()),
                        ),
                    )),
                    square("Copy sign-in command", "copy", move || {
                        clipboard.write(text.clone());
                    }),
                ])
                .spacing(8.0)
                .cross_axis_alignment(CrossAxisAlignment::Center),
            )
            .into()
    }

    fn variables(
        &self,
        provider: Provider,
        id: &str,
        accounts: &Accounts,
        programs: &ProviderPrograms,
    ) -> Vec<Widget> {
        let mut parts = Vec::new();
        if let Ok(account) = accounts.find(provider, id) {
            for name in account.variables.into_keys() {
                let (settings, programs) = (self.clone(), programs.clone());
                let (id, gone) = (id.to_owned(), name.clone());
                parts.push(
                    Row::new([
                        Widget::from(Expanded::new(say(
                            &name,
                            13.0,
                            FontWeight::W400,
                            ink_color(),
                        ))),
                        // A value can be a key, so it is never shown again.
                        say("••••••", 13.0, FontWeight::W400, muted_color()),
                        square(&format!("Remove {name}"), "x", move || {
                            settings.settle(
                                programs.change_accounts(|all| {
                                    all.remove_variable(provider, &id, &gone)
                                }),
                            );
                        }),
                    ])
                    .spacing(8.0)
                    .cross_axis_alignment(CrossAxisAlignment::Center)
                    .into(),
                );
            }
        }
        let (settings, programs, id) = (self.clone(), programs.clone(), id.to_owned());
        parts.push(entry(
            &self.variable,
            "New variable",
            "NAME=value",
            "Add variable",
            move || {
                let typed = settings.variable.text();
                let added = programs.change_accounts(|all| all.set_variable(provider, &id, &typed));
                if settings.settle(added).is_some() {
                    settings.variable.clear();
                }
            },
        ));
        parts.push(prose(
            "New sessions of this agent start with them. They are kept on this computer in a file that only you can read.",
        ));
        parts
    }
}

fn square(label: &str, glyph: &'static str, press: impl Fn() + 'static) -> Widget {
    Button::with_child(label, icon(glyph, 14.0, muted_color()))
        .style(
            ButtonStyle::new()
                .variant(ButtonVariant::Ghost)
                .fixed_size(Size::new(24.0, 24.0))
                .padding(EdgeInsets::ZERO),
        )
        .on_click(press)
        .into()
}

/// A field of a set width.
pub fn entry_box(
    input: &TextEditingController,
    label: &'static str,
    placeholder: &'static str,
    width: f32,
) -> Widget {
    SizedBox::new()
        .width(width)
        .child(field(input, label, placeholder, 28.0, None))
        .into()
}

fn entry(
    input: &TextEditingController,
    label: &'static str,
    placeholder: &'static str,
    action: &'static str,
    press: impl Fn() + 'static,
) -> Widget {
    let press = Rc::new(press);
    Row::new([
        Widget::from(Expanded::new(field(input, label, placeholder, 28.0, None))),
        Button::new(action)
            .style(plain())
            .on_click(move || press())
            .into(),
    ])
    .spacing(8.0)
    .cross_axis_alignment(CrossAxisAlignment::Center)
    .into()
}
