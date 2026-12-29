//! The Usage page: what is left of each plan, and what the agents on this
//! computer have used and what that costs.
//! Pinned T3 UsagePage.tsx, UsageProviderChart.tsx and UsageLimits.tsx.

use crate::{
    account_settings::entry_box,
    diff_panel::Lookup,
    empty_workspace::{ink_color, muted_color, rule_color, white_color},
    preferences::Preferences,
    provider_programs::ProviderPrograms,
    pull_requests_page::{field, plain, problem_line},
    settings_icons::{icon, provider_brand},
    typography,
    ui::{Button, ButtonStyle, ButtonVariant},
};
use butler::{
    agent::{ModelChoice, catalog},
    online::{self, Shelf},
    profile::Provider,
    usage::{Bucket, Metric, Period, Places, Share, Summary, Tokens, Usage, short_count},
    usage_limits::{self, Limits, LimitsError},
    usage_prices::{Cost, OwnPrice, Prices, dollars},
};
use incular::widgets::internal::ExplicitSemantics;
use incular::{gestures::GestureCallbacks, prelude::*, runtime::BuildContext};
use std::{cell::Cell, rc::Rc, sync::Arc};

/// The providers whose use can be counted.
const COUNTED: [Provider; 2] = [Provider::Codex, Provider::Claude];
const CHART: f32 = 180.0;
const WIDTH: f32 = 960.0;

#[derive(Clone)]
pub struct UsagePage {
    places: Places,
    shelf: Shelf,
    programs: ProviderPrograms,
    preferences: Preferences,
    /// Changes when a list should be read again: the limits, the records.
    revision: (Signal<u64>, Signal<u64>),
    by_day: Signal<bool>,
    own: OwnPrices,
    /// The boxes for a price have the keyboard.
    typing: Rc<Cell<bool>>,
    limits: Lookup<((), u64), Asked>,
    read: Lookup<((), u64), Arc<Read>>,
    summed: Lookup<(Vec<Provider>, u64), Vec<(Period, Summary)>>,
    choosing: MenuController,
}

/// The boxes for a price of the user's own.
#[derive(Clone)]
struct OwnPrices {
    model: TextEditingController,
    input: TextEditingController,
    output: TextEditingController,
    cached: TextEditingController,
    writes: TextEditingController,
    wrong: Signal<bool>,
}

impl Default for OwnPrices {
    fn default() -> Self {
        let input = TextEditingController::new;
        Self {
            model: input(),
            input: input(),
            output: input(),
            cached: input(),
            writes: input(),
            wrong: Signal::new(false),
        }
    }
}

/// The agents' records, what they cost, and a number for this reading.
struct Read {
    usage: Usage,
    prices: Prices,
    revision: u64,
}

/// When the agents were asked, and what each said.
type Asked = (i64, Vec<(Provider, String, Result<Limits, LimitsError>)>);

pub fn say(text: &str, size: f32, weight: FontWeight, color: Color) -> Widget {
    Text::new(text)
        .style(
            typography::interface()
                .font_size(size)
                .line_height_absolute(size + 6.0)
                .font_weight(weight)
                .color(color),
        )
        .max_lines(Some(1))
        .overflow(TextOverflow::Ellipsis)
        .into()
}

pub fn small(text: &str) -> Widget {
    say(text, 12.0, FontWeight::W400, muted_color())
}

fn heading(text: &str) -> Widget {
    say(text, 14.0, FontWeight::W500, ink_color())
}

pub fn color(provider: Provider) -> Color {
    match provider {
        Provider::Claude => crate::theme::rgba(217, 119, 87, 255),
        Provider::Codex => ink_color(),
        Provider::Cursor => muted_color(),
    }
}

pub fn mark(provider: Provider, size: f32) -> Widget {
    let driver = match provider {
        Provider::Claude => "claude",
        Provider::Codex => "codex",
        Provider::Cursor => "cursor",
    };
    provider_brand(driver, size, ink_color(), crate::theme::is_dark())
}

pub fn column(parts: Vec<Widget>, gap: f32) -> Widget {
    Column::new(parts)
        .spacing(gap)
        .main_axis_size(MainAxisSize::Min)
        .cross_axis_alignment(CrossAxisAlignment::Stretch)
        .into()
}

pub fn row(parts: Vec<Widget>, gap: f32) -> Widget {
    Row::new(parts)
        .spacing(gap)
        .cross_axis_alignment(CrossAxisAlignment::Center)
        .into()
}

#[expect(clippy::cast_precision_loss, reason = "only for lengths on screen")]
fn part(value: u64, whole: u64) -> f32 {
    if whole == 0 {
        0.0
    } else {
        (value as f64 / whole as f64) as f32
    }
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "only for lengths on screen"
)]
fn share_of(value: f64, whole: f64) -> f32 {
    if whole > 0.0 {
        (value / whole) as f32
    } else {
        0.0
    }
}

fn ratio(value: f64, whole: f64) -> String {
    format!("{:.1}%", share_of(value, whole) * 100.0).replace(".0%", "%")
}

fn percent(value: u64, whole: u64) -> String {
    format!("{:.1}%", part(value, whole) * 100.0).replace(".0%", "%")
}

fn sessions(count: usize) -> String {
    format!(
        "{count} {}",
        if count == 1 { "session" } else { "sessions" }
    )
}

pub fn block(width: f32, height: f32, color: Color, radius: f32) -> Widget {
    Container::new()
        .width(width)
        .height(height)
        .decoration(
            BoxDecoration::new()
                .color(color)
                .border_radius(BorderRadius::circular(radius)),
        )
        .into()
}

impl UsagePage {
    pub fn new(
        places: Places,
        shelf: Shelf,
        programs: ProviderPrograms,
        preferences: Preferences,
    ) -> Self {
        Self {
            places,
            shelf,
            programs,
            preferences,
            revision: (Signal::new(0), Signal::new(0)),
            by_day: Signal::new(false),
            own: OwnPrices::default(),
            typing: Rc::default(),
            limits: Lookup::default(),
            read: Lookup::default(),
            summed: Lookup::default(),
            choosing: MenuController::new(),
        }
    }

    pub fn typing(&self) -> bool {
        self.typing.get()
    }

    pub fn show(&self, metric: Metric) {
        self.preferences
            .update(|settings| settings.usage_metric = metric);
    }

    pub fn show_period(&self, period: Period) {
        self.preferences
            .update(|settings| settings.usage_period = period);
    }

    pub fn refresh(&self) {
        let (limits, records) = &self.revision;
        let shown = match self.preferences.get().usage_metric {
            Metric::Limits => limits,
            _ => records,
        };
        shown.update(|revision| *revision = revision.wrapping_add(1));
    }

    fn asked(&self, cx: &BuildContext) -> Option<Rc<Asked>> {
        let accounts = self.programs.accounts();
        let agents = [Provider::Claude, Provider::Codex]
            .into_iter()
            .filter(|provider| self.programs.installed(*provider))
            .flat_map(|provider| {
                let all = accounts.of(provider);
                all.into_iter().map(move |account| (provider, account))
            })
            .filter_map(|(provider, account)| {
                let choice = ModelChoice {
                    account: Some(account.id),
                    ..catalog::default_choice(provider)
                };
                let programs = self.programs.programs_for(&choice).ok()?;
                let chosen = self.programs.chosen(provider);
                Some((provider, account.name, programs, chosen))
            })
            .collect::<Vec<_>>();
        self.limits
            .latest(cx, Some(((), self.revision.0.get())), move || {
                let now = jiff::Timestamp::now().as_millisecond();
                // Each agent takes its time, so they are asked side by side.
                let told = std::thread::scope(|scope| {
                    let asked = agents
                        .into_iter()
                        .map(|(provider, name, programs, chosen)| {
                            let told = scope.spawn(move || {
                                usage_limits::read(&programs, provider, chosen.as_deref())
                            });
                            (provider, name, told)
                        })
                        .collect::<Vec<_>>();
                    asked
                        .into_iter()
                        .map(|(provider, name, told)| {
                            let told = told.join().unwrap_or(Err(LimitsError::Silent));
                            (provider, name, told)
                        })
                        .collect()
                });
                Some((now, told))
            })
    }

    fn records(&self, cx: &BuildContext) -> Option<Rc<Vec<(Period, Summary)>>> {
        let places = self.places.clone().and(&self.programs.accounts());
        let shelf = self.shelf.clone();
        let own = self.preferences.get().model_prices.clone();
        let revision = self.revision.1.get();
        let read = self.read.latest(cx, Some(((), revision)), move || {
            let usage = Usage::read(&places);
            let table = |text: Option<String>| {
                text.and_then(|text| Prices::read(&text).ok())
                    .filter(|prices| !prices.is_empty())
            };
            let mut prices = table(shelf.saved(&online::PRICES));
            // A model that came out since is worth another look.
            let eager = prices
                .as_ref()
                .is_some_and(|prices| usage.outgrew(prices))
                .then_some(std::time::Duration::from_secs(3_600));
            if let Some(Ok(newer)) = shelf.renewed(&online::PRICES, eager) {
                prices = table(Some(newer)).or(prices);
            }
            let prices = prices.unwrap_or_default().with_own(&own);
            Some(Arc::new(Read {
                usage,
                prices,
                revision,
            }))
        })?;
        let read = Arc::clone(&read);
        let hidden = self.preferences.get().usage_hidden.clone();
        let key = (hidden.clone(), read.revision);
        self.summed.latest(cx, Some(key), move || {
            let now = jiff::Timestamp::now();
            let zone = jiff::tz::TimeZone::system();
            Some(
                Period::ALL
                    .map(|period| {
                        let summary = read
                            .usage
                            .summary(period, now, &zone, &read.prices, &hidden);
                        (period, summary)
                    })
                    .to_vec(),
            )
        })
    }

    pub fn view(&self, cx: &BuildContext, inset: f32) -> Widget {
        let settings = self.preferences.get();
        let (metric, period) = (settings.usage_metric, settings.usage_period);
        let mut bar = vec![
            say("Usage", 14.0, FontWeight::W500, ink_color()),
            Expanded::new(SizedBox::shrink()).into(),
        ];
        bar.insert(1, self.provider_filter(&settings.usage_hidden));
        // Limits are always the current ones, so they have no period.
        if metric != Metric::Limits {
            bar.push(self.choices(
                "Usage period",
                period,
                Period::ALL.map(|period| (period, period.label())).to_vec(),
                |settings, period| settings.usage_period = period,
            ));
        }
        bar.push(self.choices(
            "Usage metric",
            metric,
            Metric::ALL.map(|metric| (metric, metric.label())).to_vec(),
            |settings, metric| settings.usage_metric = metric,
        ));
        let page = self.clone();
        bar.push(
            Button::with_child(
                if metric == Metric::Limits {
                    "Refresh limits"
                } else {
                    "Refresh usage"
                },
                icon("refresh-cw", 16.0, muted_color()),
            )
            .style(
                ButtonStyle::new()
                    .variant(ButtonVariant::Ghost)
                    .background(Color::TRANSPARENT)
                    .fixed_size(Size::new(28.0, 28.0))
                    .padding(EdgeInsets::ZERO),
            )
            .on_click(move || page.refresh())
            .into(),
        );
        let shown: Rc<dyn Fn(f32) -> Widget> = if metric == Metric::Limits {
            let asked = self.asked(cx);
            let hidden = settings.usage_hidden.clone();
            Rc::new(move |width| match &asked {
                None => small("Asking the agents…"),
                Some(asked) => limits(asked, &hidden, width),
            })
        } else {
            let summary = self.records(cx).and_then(|read| {
                read.iter()
                    .find(|(of, _)| *of == period)
                    .map(|(_, summary)| summary.clone())
            });
            let own = (metric == Metric::Cost).then(|| self.own_prices());
            let by_day = self.by_day.clone();
            let daily = by_day.get();
            Rc::new(move |width| match &summary {
                None => small("Reading the agents' records…"),
                Some(summary) => {
                    let shown = overview(summary, period, metric, width, daily, &by_day);
                    match &own {
                        Some(own) => column(vec![shown, own.clone()], 32.0),
                        None => shown,
                    }
                }
            })
        };
        let body = LayoutBuilder::new(move |_, room| {
            let width = (room.max_width() - 32.0).clamp(1.0, WIDTH);
            let margin = (room.max_width() - width) / 2.0;
            SingleChildScrollView::new(
                Container::new()
                    .width(room.max_width())
                    .padding(EdgeInsets::symmetric(margin, 20.0))
                    .child(shown(width)),
            )
            .into()
        });
        Column::new([
            Widget::from(
                Container::new()
                    .height(40.0)
                    .padding(EdgeInsets::only(inset, 0.0, 8.0, 0.0))
                    .child(row(bar, 8.0)),
            ),
            Expanded::new(body).into(),
        ])
        .cross_axis_alignment(CrossAxisAlignment::Stretch)
        .into()
    }

    /// "All providers", "Claude": opens a list to leave some of them out.
    fn provider_filter(&self, hidden: &[Provider]) -> Widget {
        let visible = COUNTED
            .into_iter()
            .filter(|provider| !hidden.contains(provider))
            .collect::<Vec<_>>();
        let label = match visible.as_slice() {
            [] => "No providers",
            [one] => one.label(),
            _ => "All providers",
        };
        let anchor = Button::with_child(
            format!("Usage providers: {label}"),
            Row::new([
                say(label, 14.0, FontWeight::W500, ink_color()),
                icon("chevron-down", 14.0, muted_color()),
            ])
            .spacing(4.0)
            .main_axis_size(MainAxisSize::Min)
            .into(),
        )
        .style(
            ButtonStyle::new()
                .variant(ButtonVariant::Ghost)
                .background(Color::TRANSPARENT)
                .height(28.0)
                .border_radius(8.0)
                .padding(EdgeInsets::symmetric(8.0, 0.0)),
        )
        .on_click(crate::popover::toggle(&self.choosing));
        let page = self.clone();
        crate::popover::panel(
            &self.choosing,
            Size::new(184.0, 8.0 + 32.0 * 3.0 + 9.0 + 2.0),
            anchor.into(),
            move || {
                let hidden = page.preferences.get().usage_hidden.clone();
                let entry = |name: &str, picture: Option<Widget>, on: bool, next: Vec<Provider>| {
                    let preferences = page.preferences.clone();
                    let mut line = vec![
                        SizedBox::new()
                            .width(16.0)
                            .child(if on {
                                icon("check", 14.0, ink_color())
                            } else {
                                SizedBox::shrink().into()
                            })
                            .into(),
                    ];
                    let picture_less = picture.is_none();
                    line.extend(picture);
                    let shown = if picture_less { "All providers" } else { name };
                    line.push(say(shown, 13.0, FontWeight::W400, ink_color()));
                    Widget::from(
                        Button::with_child(
                            format!("{} {name}", if on { "Hide" } else { "Show" }),
                            row(line, 8.0),
                        )
                        .style(
                            ButtonStyle::new()
                                .variant(ButtonVariant::Ghost)
                                .background(Color::TRANSPARENT)
                                .height(32.0)
                                .border_radius(6.0)
                                .padding(EdgeInsets::symmetric(8.0, 0.0)),
                        )
                        .on_click(move || {
                            let next = next.clone();
                            preferences.update(|settings| settings.usage_hidden = next);
                        }),
                    )
                };
                let everything = hidden.is_empty();
                let mut entries = vec![
                    entry(
                        "all providers",
                        None,
                        everything,
                        if everything {
                            COUNTED.to_vec()
                        } else {
                            Vec::new()
                        },
                    ),
                    Container::new()
                        .padding(EdgeInsets::symmetric(0.0, 4.0))
                        .child(line())
                        .into(),
                ];
                entries.extend(COUNTED.map(|provider| {
                    let on = !hidden.contains(&provider);
                    let next = COUNTED
                        .into_iter()
                        .filter(|other| {
                            if *other == provider {
                                on
                            } else {
                                hidden.contains(other)
                            }
                        })
                        .collect();
                    entry(provider.label(), Some(mark(provider, 14.0)), on, next)
                }));
                Container::new()
                    .padding(EdgeInsets::all(4.0))
                    .child(column(entries, 0.0))
                    .into()
            },
        )
    }

    /// Prices for models that the list does not have, or has wrong.
    fn own_prices(&self) -> Widget {
        let mut parts = vec![
            heading("Your own prices"),
            small("Dollars for a million tokens. They come before the listed prices."),
        ];
        for (model, price) in &self.preferences.get().model_prices {
            let mut words = format!(
                "{} in · {} out",
                dollars(price.input),
                dollars(price.output)
            );
            if let Some(cached) = price.cached {
                words += &format!(" · {} cached", dollars(cached));
            }
            if let Some(writes) = price.writes {
                words += &format!(" · {} cache writes", dollars(writes));
            }
            let (page, gone) = (self.clone(), model.clone());
            parts.push(row(
                vec![
                    say(model, 14.0, FontWeight::W400, ink_color()),
                    Expanded::new(small(&words)).into(),
                    Button::with_child(
                        format!("Remove the price of {model}"),
                        icon("trash-2", 14.0, muted_color()),
                    )
                    .style(
                        ButtonStyle::new()
                            .variant(ButtonVariant::Ghost)
                            .fixed_size(Size::new(28.0, 28.0))
                            .padding(EdgeInsets::ZERO),
                    )
                    .on_click(move || {
                        page.preferences.update(|settings| {
                            settings.model_prices.remove(&gone);
                        });
                        page.refresh();
                    })
                    .into(),
                ],
                12.0,
            ));
        }
        let own = &self.own;
        parts.push(row(
            vec![
                Expanded::new(field(&own.model, "Model id", "Model id", 28.0, None)).into(),
                entry_box(&own.input, "Input price", "Input", 80.0),
                entry_box(&own.output, "Output price", "Output", 80.0),
                entry_box(&own.cached, "Cached input price", "Cached", 80.0),
                entry_box(&own.writes, "Cache write price", "Writes", 80.0),
                {
                    let page = self.clone();
                    Button::new("Set price")
                        .style(plain())
                        .on_click(move || page.set_price())
                        .into()
                },
            ],
            8.0,
        ));
        if own.wrong.get() {
            parts.push(problem_line(
                "Enter a model id, and its input and output prices as numbers.",
            ));
        }
        let typing = self.typing.clone();
        GestureDetector::new(column(parts, 10.0))
            .callbacks(GestureCallbacks {
                on_focus_within: Some(Rc::new(move |focused| typing.set(focused))),
                ..GestureCallbacks::default()
            })
            .into()
    }

    fn set_price(&self) {
        let own = &self.own;
        let model = own.model.text().trim().to_owned();
        let price = OwnPrice::typed(
            &own.input.text(),
            &own.output.text(),
            &own.cached.text(),
            &own.writes.text(),
        )
        .filter(|_| !model.is_empty());
        own.wrong.set(price.is_none());
        if let Some(price) = price {
            self.preferences.update(|settings| {
                settings.model_prices.insert(model.clone(), price);
            });
            for input in [
                &own.model,
                &own.input,
                &own.output,
                &own.cached,
                &own.writes,
            ] {
                input.clear();
            }
            self.refresh();
        }
    }

    /// A row of choices that is remembered in the settings.
    fn choices<T: Copy + PartialEq + 'static>(
        &self,
        name: &str,
        current: T,
        all: Vec<(T, &'static str)>,
        keep: fn(&mut butler::settings::Settings, T),
    ) -> Widget {
        let choices = all.into_iter().map(|(value, label)| {
            let preferences = self.preferences.clone();
            choice(name, label, value == current, move || {
                preferences.update(|settings| keep(settings, value));
            })
        });
        segmented(choices.collect())
    }
}

fn choice(name: &str, label: &str, on: bool, press: impl Fn() + 'static) -> Widget {
    Button::with_child(
        if on {
            format!("{name}: {label}")
        } else {
            label.into()
        },
        say(
            label,
            12.0,
            FontWeight::W500,
            if on { ink_color() } else { muted_color() },
        ),
    )
    .style(
        ButtonStyle::new()
            .variant(ButtonVariant::Ghost)
            .background(if on {
                white_color()
            } else {
                Color::TRANSPARENT
            })
            .height(24.0)
            .border_radius(6.0)
            .padding(EdgeInsets::symmetric(8.0, 0.0)),
    )
    .on_click(press)
    .into()
}

fn segmented(choices: Vec<Widget>) -> Widget {
    Container::new()
        .padding(EdgeInsets::all(2.0))
        .decoration(
            BoxDecoration::new()
                .color(crate::theme::rgba(244, 244, 245, 255))
                .border_radius(BorderRadius::circular(8.0)),
        )
        .child(Row::new(choices).main_axis_size(MainAxisSize::Min))
        .into()
}

fn limits((now, asked): &Asked, hidden: &[Provider], width: f32) -> Widget {
    if asked.is_empty() {
        return small("Install Claude Code or Codex to see what is left of your plan.");
    }
    let several = |provider: Provider| asked.iter().filter(|(of, ..)| *of == provider).count() > 1;
    let shown = asked.iter().filter(|(of, ..)| !hidden.contains(of));
    let accounts = shown.map(|(provider, name, told)| {
        let mut title = vec![mark(*provider, 16.0), heading(provider.label())];
        if several(*provider) {
            title.push(heading(name));
        }
        if let Ok(Limits {
            plan: Some(plan), ..
        }) = told
        {
            title.push(small(plan));
        }
        let mut parts = vec![row(title, 8.0)];
        match told {
            Err(problem) => parts.push(small(&problem.to_string())),
            Ok(told) if told.windows.is_empty() => parts.push(small("No limits reported.")),
            Ok(told) => parts.extend(
                told.windows
                    .iter()
                    .map(|window| crate::limits_panel::limit(window, *provider, *now, width)),
            ),
        }
        column(parts, 8.0)
    });
    column(accounts.collect(), 28.0)
}

fn overview(
    summary: &Summary,
    period: Period,
    metric: Metric,
    width: f32,
    daily: bool,
    by_day: &Signal<bool>,
) -> Widget {
    let total = summary.total.total();
    let cost = metric == Metric::Cost;
    let mut under = sessions(summary.sessions);
    if cost {
        under += " · API estimate";
    }
    let mut left = vec![column(
        vec![
            say(
                &if cost {
                    dollars(summary.cost.total)
                } else {
                    short_count(total)
                },
                36.0,
                FontWeight::W600,
                ink_color(),
            ),
            small(&under),
            small(&if cost && summary.cost.unpriced > 0 {
                format!(
                    "Excludes {} unpriced requests",
                    percent(summary.cost.unpriced, summary.cost.requests)
                )
            } else {
                String::new()
            }),
        ],
        4.0,
    )];
    let mut providers = summary.providers.iter().collect::<Vec<_>>();
    if cost {
        providers.sort_by(|a, b| b.cost.total.total_cmp(&a.cost.total));
    }
    left.extend(providers.into_iter().map(|share| {
        column(
            vec![
                row(
                    vec![
                        block(8.0, 8.0, color(share.provider), 4.0),
                        mark(share.provider, 16.0),
                        heading(&share.name),
                        Expanded::new(small(&sessions(share.sessions))).into(),
                        heading(&if cost {
                            dollars(share.cost.total)
                        } else {
                            short_count(share.tokens.total())
                        }),
                    ],
                    8.0,
                ),
                small(&if cost {
                    format!(
                        "{} of cost · {} tokens",
                        ratio(share.cost.total, summary.cost.total),
                        short_count(share.tokens.total())
                    )
                } else {
                    format!(
                        "{} of tokens · {}",
                        percent(share.tokens.total(), total),
                        dollars(share.cost.total)
                    )
                }),
            ],
            4.0,
        )
    }));
    let wide = width >= 720.0;
    let chart_width = if wide { width - 288.0 - 24.0 } else { width };
    let chart = column(
        vec![
            heading(match (period, cost) {
                (Period::Day, false) => "Hourly processed tokens",
                (Period::Day, true) => "Hourly cost",
                (_, false) => "Daily processed tokens",
                (_, true) => "Daily cost",
            }),
            chart(&summary.buckets, cost, chart_width),
        ],
        12.0,
    );
    let top = if wide {
        Row::new([
            SizedBox::new()
                .width(288.0)
                .child(column(left, 20.0))
                .into(),
            Widget::from(SizedBox::new().width(chart_width).child(chart)),
        ])
        .spacing(24.0)
        .cross_axis_alignment(CrossAxisAlignment::Start)
        .into()
    } else {
        column(vec![column(left, 20.0), chart], 24.0)
    };
    column(
        vec![
            top,
            totals(summary),
            types(summary, cost),
            breakdown(summary, period, cost, daily, by_day),
        ],
        24.0,
    )
}

#[expect(clippy::cast_precision_loss, reason = "only for lengths on screen")]
fn heights(bucket: &Bucket, cost: bool) -> (f64, f64) {
    if cost {
        (bucket.claude_cost, bucket.codex_cost)
    } else {
        (bucket.claude as f64, bucket.codex as f64)
    }
}

fn figure(value: f64, cost: bool) -> String {
    if cost {
        dollars(value)
    } else {
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "a count"
        )]
        short_count(value as u64)
    }
}

fn chart(buckets: &[Bucket], cost: bool, width: f32) -> Widget {
    let peak = buckets
        .iter()
        .map(|bucket| heights(bucket, cost))
        .map(|(claude, codex)| claude + codex)
        .fold(0.0, f64::max);
    #[expect(clippy::cast_precision_loss, reason = "at most ninety bars")]
    let step = width / buckets.len().max(1) as f32;
    let gap = if step > 8.0 { 3.0 } else { 1.0 };
    let bars = buckets.iter().map(|bucket| {
        let (claude, codex) = heights(bucket, cost);
        let bar = |value: f64, provider| {
            block(
                step - gap,
                (CHART * share_of(value, peak)).max(if value > 0.0 { 1.0 } else { 0.0 }),
                color(provider),
                2.0,
            )
        };
        let label = format!(
            "{}: {}{}",
            bucket.label,
            figure(claude + codex, cost),
            if cost { "" } else { " tokens" }
        );
        Widget::from(RawTooltip::new(
            &label,
            SizedBox::new().width(step).height(CHART).child(
                Column::new([bar(codex, Provider::Codex), bar(claude, Provider::Claude)])
                    .main_axis_alignment(MainAxisAlignment::End),
            ),
        ))
        .semantics(ExplicitSemantics::new(SemanticRole::Text).label(label))
    });
    let ends = |index: usize| {
        buckets
            .get(index)
            .map_or_else(|| small(""), |bucket| small(&bucket.label))
    };
    column(
        vec![
            small(&figure(peak, cost)),
            Row::new(bars.collect::<Vec<_>>()).into(),
            Container::new().height(1.0).color(rule_color()).into(),
            Row::new([
                ends(0),
                ends(buckets.len() / 2),
                ends(buckets.len().saturating_sub(1)),
            ])
            .main_axis_alignment(MainAxisAlignment::SpaceBetween)
            .into(),
        ],
        4.0,
    )
}

fn totals(summary: &Summary) -> Widget {
    let total = summary.total;
    let figures = [
        ("Processed tokens", short_count(total.total())),
        ("Cached input", short_count(total.cached)),
        (
            "Uncached input",
            short_count(total.uncached + total.cache_writes),
        ),
        ("Output", short_count(total.output)),
        ("Cache savings", dollars(summary.cost.saved)),
    ];
    let figures = figures.map(|(label, value)| {
        Widget::from(Expanded::new(column(
            vec![
                small(label),
                say(&value, 18.0, FontWeight::W500, ink_color()),
            ],
            2.0,
        )))
    });
    column(vec![heading("Totals"), Row::new(figures).into()], 8.0)
}

fn types(summary: &Summary, cost: bool) -> Widget {
    let Tokens {
        uncached,
        cached,
        cache_writes,
        output,
    } = summary.total;
    let Cost {
        input,
        cached: cached_cost,
        writes,
        output: output_cost,
        ..
    } = summary.cost;
    #[expect(clippy::cast_precision_loss, reason = "only for lengths on screen")]
    let of = |tokens: u64, dollars: f64| if cost { dollars } else { tokens as f64 };
    let kinds = [
        ("Cache read", of(cached, cached_cost), (147, 197, 253)),
        ("Input", of(uncached, input), (59, 130, 246)),
        ("Cache write", of(cache_writes, writes), (167, 139, 250)),
        ("Output", of(output, output_cost), (16, 185, 129)),
    ];
    let whole = kinds.iter().map(|(_, value, _)| value).sum::<f64>();
    if whole <= 0.0 {
        return SizedBox::shrink().into();
    }
    let shown = kinds
        .into_iter()
        .filter(|(_, value, _)| *value > 0.0)
        .map(|(label, value, (r, g, b))| (label, value, crate::theme::rgba(r, g, b, 255)))
        .collect::<Vec<_>>();
    let parts = shown.clone();
    let bar = LayoutBuilder::new(move |_, room| {
        #[expect(clippy::cast_precision_loss, reason = "at most four parts")]
        let width = room.max_width() - 2.0 * (parts.len() - 1) as f32;
        let slivers = parts.iter().map(|(_, value, color)| {
            block((width * share_of(*value, whole)).max(2.0), 8.0, *color, 2.0)
        });
        ClipRRect::new(4.0, Row::new(slivers.collect::<Vec<_>>()).spacing(2.0)).into()
    });
    let legend = shown.iter().map(|(label, value, color)| {
        Row::new([
            block(8.0, 8.0, *color, 2.0),
            small(label),
            say(&figure(*value, cost), 12.0, FontWeight::W400, ink_color()),
        ])
        .spacing(6.0)
        .main_axis_size(MainAxisSize::Min)
        .cross_axis_alignment(CrossAxisAlignment::Center)
        .into()
    });
    column(
        vec![
            heading(if cost {
                "Cost by type"
            } else {
                "Tokens by type"
            }),
            SizedBox::new().height(8.0).child(bar).into(),
            Wrap::new(legend.collect::<Vec<Widget>>())
                .spacing(16.0)
                .run_spacing(4.0)
                .into(),
        ],
        10.0,
    )
}

fn cell(child: Widget, width: f32) -> Widget {
    Container::new()
        .width(width)
        .alignment(Alignment::CENTER_RIGHT)
        .child(child)
        .into()
}

fn line() -> Widget {
    Container::new().height(1.0).color(rule_color()).into()
}

fn breakdown(
    summary: &Summary,
    period: Period,
    cost: bool,
    daily: bool,
    by_day: &Signal<bool>,
) -> Widget {
    let time = if period == Period::Day { "Hour" } else { "Day" };
    let choices = [("Model", false), (time, true)].map(|(label, value)| {
        let by_day = by_day.clone();
        choice("Usage breakdown", label, daily == value, move || {
            by_day.set(value);
        })
    });
    let mut parts = vec![row(
        vec![
            heading("Breakdown"),
            Expanded::new(SizedBox::shrink()).into(),
            segmented(choices.into()),
        ],
        8.0,
    )];
    if daily {
        parts.extend(times(&summary.buckets, time));
    } else {
        parts.extend(models(summary, cost));
    }
    column(parts, 8.0)
}

/// The newest first, each with what either agent cost.
fn times(buckets: &[Bucket], time: &str) -> Vec<Widget> {
    let mut parts = vec![
        row(
            vec![
                Expanded::new(small(time)).into(),
                cell(small(Provider::Claude.label()), 104.0),
                cell(small(Provider::Codex.label()), 104.0),
                cell(small("Cost"), 104.0),
                cell(small("Tokens"), 80.0),
            ],
            0.0,
        ),
        line(),
    ];
    let used = buckets
        .iter()
        .rev()
        .filter(|bucket| bucket.claude + bucket.codex > 0);
    for bucket in used {
        let money =
            |value: f64, color| cell(say(&dollars(value), 14.0, FontWeight::W400, color), 104.0);
        parts.push(row(
            vec![
                Expanded::new(say(&bucket.label, 14.0, FontWeight::W400, ink_color())).into(),
                money(bucket.claude_cost, muted_color()),
                money(bucket.codex_cost, muted_color()),
                money(bucket.claude_cost + bucket.codex_cost, ink_color()),
                cell(small(&short_count(bucket.claude + bucket.codex)), 80.0),
            ],
            0.0,
        ));
        parts.push(line());
    }
    if parts.len() == 2 {
        parts.push(small("No activity in this window."));
    }
    parts
}

fn models(summary: &Summary, cost: bool) -> Vec<Widget> {
    let mut parts = vec![
        row(
            vec![
                Expanded::new(small("Model")).into(),
                cell(small("Cost"), 104.0),
                cell(small("Share"), 80.0),
                cell(small("Tokens"), 80.0),
            ],
            0.0,
        ),
        line(),
    ];
    if summary.models.is_empty() {
        parts.push(small("No activity in this window."));
    }
    let mut models = summary.models.iter().collect::<Vec<&Share>>();
    if cost {
        models.sort_by(|a, b| b.cost.total.total_cmp(&a.cost.total));
    }
    #[expect(clippy::cast_precision_loss, reason = "only for lengths on screen")]
    let value = |model: &Share| {
        if cost {
            model.cost.total
        } else {
            model.tokens.total() as f64
        }
    };
    let whole = models.iter().map(|model| value(model)).sum::<f64>();
    let peak = models.first().map_or(0.0, |model| value(model));
    for model in models {
        let unknown = model.cost.unknown();
        parts.push(row(
            vec![
                mark(model.provider, 14.0),
                Expanded::new(column(
                    vec![
                        say(&model.name, 14.0, FontWeight::W400, ink_color()),
                        Row::new([block(
                            if value(model) > 0.0 {
                                (192.0 * share_of(value(model), peak)).max(8.0)
                            } else {
                                0.0
                            },
                            2.0,
                            color(model.provider),
                            1.0,
                        )])
                        .into(),
                    ],
                    4.0,
                ))
                .into(),
                cell(
                    if unknown {
                        small("Unpriced")
                    } else {
                        let dollars = dollars(model.cost.total);
                        say(&dollars, 14.0, FontWeight::W400, ink_color())
                    },
                    96.0,
                ),
                cell(
                    small(&if cost && unknown {
                        String::new()
                    } else {
                        ratio(value(model), whole)
                    }),
                    72.0,
                ),
                cell(small(&short_count(model.tokens.total())), 72.0),
            ],
            8.0,
        ));
        parts.push(line());
    }
    parts
}
