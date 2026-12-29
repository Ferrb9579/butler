//! What is left of a provider's plan, on the Usage page and over the message
//! box. Pinned T3 UsageLimits.tsx, ComposerUsageLimits.tsx and
//! useUsageLimitsPanel.ts.

use crate::{
    diff_panel::Lookup,
    empty_workspace::{ink_color, muted_color, white_color},
    provider_programs::ProviderPrograms,
    settings_icons::icon,
    ui::{Button, ButtonStyle, ButtonVariant},
    usage_page::{block, color, column, row, say, small},
};
use butler::{
    agent::catalog::{self, ModelChoice},
    profile::Provider,
    usage_limits::{self, Limits, LimitsError, Pace, Window},
};
use incular::widgets::internal::ExplicitSemantics;
use incular::{prelude::*, runtime::BuildContext};
use std::{cell::RefCell, rc::Rc};
use uuid::Uuid;

/// One allowance: its name, a bar of what is left with a line where even
/// spending would be, and when it refills.
pub fn limit(window: &Window, provider: Provider, now: i64, width: f32) -> Widget {
    let (left, time_left) = (window.left(), window.time_left(now));
    let resets = window.resets_in(now).unwrap_or_default();
    let name = (width * 0.36).min(208.0);
    let refill = (width * 0.36).min(150.0);
    let bar = (width - name - refill - 32.0).max(1.0);
    #[expect(clippy::cast_precision_loss, reason = "a percent")]
    let at = |percent: u32| bar * percent as f32 / 100.0;
    let mut layers: Vec<Widget> = vec![
        Positioned::new(block(
            bar,
            12.0,
            crate::theme::rgba(244, 244, 245, 255),
            6.0,
        ))
        .left(0.0)
        .top(6.0)
        .into(),
    ];
    if left > 0 {
        layers.push(
            Positioned::new(block(at(left).max(12.0), 12.0, color(provider), 6.0))
                .left(0.0)
                .top(6.0)
                .into(),
        );
    }
    if let Some(time_left) = time_left {
        // A gap on each side keeps the line readable over the bar.
        let place = at(time_left).clamp(3.0, (bar - 3.0).max(3.0));
        layers.push(
            Positioned::new(block(6.0, 14.0, white_color(), 0.0))
                .left(place - 3.0)
                .top(5.0)
                .into(),
        );
        layers.push(
            Positioned::new(block(2.0, 16.0, ink_color(), 1.0))
                .left(place - 1.0)
                .top(4.0)
                .into(),
        );
    }
    let mut words = format!("{}: {left}% left", window.label);
    let mut tip = format!("{left}% left");
    if let Some(time_left) = time_left {
        words += &format!(", {time_left}% of the window left");
        tip += &format!(" · {time_left}% of the window left");
    }
    if !resets.is_empty() {
        words += &format!(", {resets}");
    }
    let mut last = Vec::new();
    if let Some(pace) = window.pace(now) {
        let (glyph, meaning) = match pace {
            Pace::Ahead => (
                "trending-up",
                "Ahead of pace: spending faster than the window elapses",
            ),
            Pace::Even => ("gauge", "On pace with the window"),
            Pace::Under => (
                "trending-down",
                "Under pace: headroom left for the rest of the window",
            ),
        };
        last.push(
            Widget::from(crate::tooltip::tip(
                meaning,
                icon(glyph, 14.0, muted_color()),
            ))
            .semantics(ExplicitSemantics::new(SemanticRole::Image).label(meaning)),
        );
    }
    last.push(Expanded::new(small(&resets)).into());
    row(
        vec![
            SizedBox::new()
                .width(name)
                .child(row(
                    vec![
                        Expanded::new(small(&window.label)).into(),
                        say(
                            &format!("{left}% left"),
                            12.0,
                            FontWeight::W500,
                            ink_color(),
                        ),
                    ],
                    8.0,
                ))
                .into(),
            Widget::from(crate::tooltip::tip(
                &tip,
                SizedBox::new()
                    .width(bar)
                    .height(24.0)
                    .child(Stack::new(layers)),
            ))
            .semantics(ExplicitSemantics::new(SemanticRole::Image).label(words)),
            SizedBox::new().width(refill).child(row(last, 8.0)).into(),
        ],
        16.0,
    )
}

/// The command that opens the panel. It is never sent.
pub const COMMAND: &str = "/usage-limits";
pub const DESCRIPTION: &str = "Show this provider's usage limits";

/// Whether a provider says what is left of its plan.
pub fn offered(provider: Provider) -> bool {
    !provider.speaks_acp()
}

/// When it was asked, and the answer.
type Told = (i64, Result<Limits, LimitsError>);
type Asker = (Option<Uuid>, Provider, Option<String>);

/// The limits of a thread's provider, over its message box until they are
/// dismissed, another thread or provider is chosen, or a message goes out.
#[derive(Clone)]
pub struct LimitsPanel {
    shown: Signal<Option<Asker>>,
    revision: Signal<u64>,
    told: Lookup<(Asker, u64), Told>,
    /// The last answer that `poll` got, for the panel to show.
    current: Rc<RefCell<Option<Rc<Told>>>>,
}

impl Default for LimitsPanel {
    fn default() -> Self {
        Self {
            shown: Signal::new(None),
            revision: Signal::new(0),
            told: Lookup::default(),
            current: Rc::default(),
        }
    }
}

impl LimitsPanel {
    pub fn open(&self, thread: Option<Uuid>, choice: &ModelChoice) {
        self.revision
            .update(|revision| *revision = revision.wrapping_add(1));
        self.shown
            .set(Some((thread, choice.provider, choice.account.clone())));
    }

    pub fn close(&self) {
        if self.shown.get().is_some() {
            self.shown.set(None);
        }
    }

    /// Runs while the window builds, where background work can be started.
    pub fn poll(&self, cx: &BuildContext, programs: &ProviderPrograms) {
        let key = self.shown.get().map(|shown| (shown, self.revision.get()));
        let choice = key.as_ref().map(|((_, provider, account), _)| ModelChoice {
            account: account.clone(),
            ..catalog::default_choice(*provider)
        });
        let asked = choice.map(|choice| {
            let provider = choice.provider;
            (
                programs.programs_for(&choice),
                provider,
                programs.chosen(provider),
            )
        });
        *self.current.borrow_mut() = self.told.latest(cx, key, move || {
            let (agent, provider, chosen) = asked?;
            let told = agent
                .map_err(|_| LimitsError::Silent)
                .and_then(|agent| usage_limits::read(&agent, provider, chosen.as_deref()));
            Some((jiff::Timestamp::now().as_millisecond(), told))
        });
    }

    pub fn view(
        &self,
        thread: Option<Uuid>,
        choice: &ModelChoice,
        programs: &ProviderPrograms,
    ) -> Option<Widget> {
        let provider = choice.provider;
        let asker = (thread, provider, choice.account.clone());
        self.shown.get().filter(|shown| *shown == asker)?;
        let told = self.current.borrow().clone();
        let accounts = programs.accounts().of(provider);
        let mut summary = provider.label().to_owned();
        if accounts.len() > 1
            && let Some(account) = accounts.iter().find(|account| {
                account.id == choice.account.as_deref().unwrap_or(butler::accounts::USUAL)
            })
        {
            summary += &format!(" · {}", account.name);
        }
        if let Some(plan) = told
            .as_ref()
            .and_then(|told| told.1.as_ref().ok()?.plan.clone())
        {
            summary += &format!(" · {plan}");
        }
        let panel = self.clone();
        let head = row(
            vec![
                icon("gauge", 14.0, muted_color()),
                say("Usage limits", 12.0, FontWeight::W500, ink_color()),
                Expanded::new(small(&summary)).into(),
                Button::with_child("Dismiss usage limits", icon("x", 14.0, muted_color()))
                    .style(
                        ButtonStyle::new()
                            .variant(ButtonVariant::Ghost)
                            .background(Color::TRANSPARENT)
                            .fixed_size(Size::new(24.0, 24.0))
                            .padding(EdgeInsets::ZERO)
                            .border_radius(6.0),
                    )
                    .on_click(move || panel.close())
                    .into(),
            ],
            8.0,
        );
        let body = LayoutBuilder::new(move |_, room| {
            let width = room.max_width();
            match told.as_deref() {
                None => small("Asking the agent…"),
                Some((_, Err(problem))) => small(&problem.to_string()),
                Some((_, Ok(told))) if told.windows.is_empty() => small("No limits reported."),
                Some((now, Ok(told))) => column(
                    told.windows
                        .iter()
                        .map(|window| limit(window, provider, *now, width))
                        .collect(),
                    2.0,
                ),
            }
        });
        Some(
            Container::new()
                .padding(EdgeInsets::from_ltrb(12.0, 6.0, 8.0, 10.0))
                .decoration(
                    BoxDecoration::new()
                        .color(white_color())
                        .border(Border::new(1.0, crate::empty_workspace::rule_color()))
                        .border_radius(BorderRadius::circular(12.0)),
                )
                .child(column(vec![head, body.into()], 4.0))
                .into(),
        )
    }
}
