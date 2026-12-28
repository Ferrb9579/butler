//! The Usage page: tokens that the agents on this computer have used.
//! Pinned T3 UsagePage.tsx and UsageProviderChart.tsx.

use crate::{
    diff_panel::Lookup,
    empty_workspace::{ink_color, muted_color, rule_color, white_color},
    settings_icons::{icon, provider_brand},
    typography,
    ui::{Button, ButtonStyle, ButtonVariant},
};
use butler::{
    profile::Provider,
    usage::{Bucket, Period, Places, Share, Summary, Tokens, Usage, short_count},
};
use incular::widgets::internal::ExplicitSemantics;
use incular::{prelude::*, runtime::BuildContext};
use std::rc::Rc;

const CHART: f32 = 180.0;
const WIDTH: f32 = 960.0;

#[derive(Clone)]
pub struct UsagePage {
    places: Places,
    period: Signal<Period>,
    revision: Signal<u64>,
    read: Lookup<((), u64), Vec<(Period, Summary)>>,
}

fn say(text: &str, size: f32, weight: FontWeight, color: Color) -> Widget {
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

fn small(text: &str) -> Widget {
    say(text, 12.0, FontWeight::W400, muted_color())
}

fn heading(text: &str) -> Widget {
    say(text, 14.0, FontWeight::W500, ink_color())
}

fn color(provider: Provider) -> Color {
    match provider {
        Provider::Claude => crate::theme::rgba(217, 119, 87, 255),
        Provider::Codex => ink_color(),
        Provider::Cursor => muted_color(),
    }
}

fn mark(provider: Provider, size: f32) -> Widget {
    let driver = match provider {
        Provider::Claude => "claude",
        Provider::Codex => "codex",
        Provider::Cursor => "cursor",
    };
    provider_brand(driver, size, ink_color(), crate::theme::is_dark())
}

fn column(parts: Vec<Widget>, gap: f32) -> Widget {
    Column::new(parts)
        .spacing(gap)
        .main_axis_size(MainAxisSize::Min)
        .cross_axis_alignment(CrossAxisAlignment::Stretch)
        .into()
}

fn row(parts: Vec<Widget>, gap: f32) -> Widget {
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

fn percent(value: u64, whole: u64) -> String {
    format!("{:.1}%", part(value, whole) * 100.0).replace(".0%", "%")
}

fn sessions(count: usize) -> String {
    format!(
        "{count} {}",
        if count == 1 { "session" } else { "sessions" }
    )
}

fn block(width: f32, height: f32, color: Color, radius: f32) -> Widget {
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
    pub fn new(places: Places) -> Self {
        Self {
            places,
            period: Signal::new(Period::Month),
            revision: Signal::new(0),
            read: Lookup::default(),
        }
    }

    pub fn refresh(&self) {
        self.revision
            .update(|revision| *revision = revision.wrapping_add(1));
    }

    pub fn view(&self, cx: &BuildContext, inset: f32) -> Widget {
        let places = self.places.clone();
        let read = self
            .read
            .latest(cx, Some(((), self.revision.get())), move || {
                let usage = Usage::read(&places);
                let now = jiff::Timestamp::now();
                let zone = jiff::tz::TimeZone::system();
                Some(
                    Period::ALL
                        .map(|period| (period, usage.summary(period, now, &zone)))
                        .to_vec(),
                )
            });
        let period = self.period.get();
        let mut bar = vec![
            say("Usage", 14.0, FontWeight::W500, ink_color()),
            Expanded::new(SizedBox::shrink()).into(),
        ];
        bar.push(self.periods(period));
        let page = self.clone();
        bar.push(
            Button::with_child("Refresh usage", icon("refresh-cw", 16.0, muted_color()))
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
        let summary = read.and_then(|read| {
            read.iter()
                .find(|(of, _)| *of == period)
                .map(|(_, summary)| Rc::new(summary.clone()))
        });
        let body = LayoutBuilder::new(move |_, room| {
            let width = (room.max_width() - 32.0).clamp(1.0, WIDTH);
            let body = match &summary {
                None => small("Reading the agents' records…"),
                Some(summary) => overview(summary, period, width),
            };
            let margin = (room.max_width() - width) / 2.0;
            SingleChildScrollView::new(
                Container::new()
                    .width(room.max_width())
                    .padding(EdgeInsets::symmetric(margin, 20.0))
                    .child(body),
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

    fn periods(&self, current: Period) -> Widget {
        let choices = Period::ALL.map(|period| {
            let chosen = self.period.clone();
            let on = period == current;
            Widget::from(
                Button::with_child(
                    if on {
                        format!("Usage period: {}", period.label())
                    } else {
                        period.label().into()
                    },
                    say(
                        period.label(),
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
                .on_click(move || {
                    chosen.set(period);
                }),
            )
        });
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
}

fn overview(summary: &Summary, period: Period, width: f32) -> Widget {
    let total = summary.total.total();
    let mut left = vec![column(
        vec![
            say(&short_count(total), 36.0, FontWeight::W600, ink_color()),
            small(&sessions(summary.sessions)),
        ],
        4.0,
    )];
    left.extend(summary.providers.iter().map(|share| {
        column(
            vec![
                row(
                    vec![
                        block(8.0, 8.0, color(share.provider), 4.0),
                        mark(share.provider, 16.0),
                        heading(&share.name),
                        Expanded::new(small(&sessions(share.sessions))).into(),
                        heading(&short_count(share.tokens.total())),
                    ],
                    8.0,
                ),
                small(&format!(
                    "{} of tokens",
                    percent(share.tokens.total(), total)
                )),
            ],
            4.0,
        )
    }));
    let wide = width >= 720.0;
    let chart_width = if wide { width - 288.0 - 24.0 } else { width };
    let chart = column(
        vec![
            heading(if period == Period::Day {
                "Hourly processed tokens"
            } else {
                "Daily processed tokens"
            }),
            chart(&summary.buckets, chart_width),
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
            totals(summary.total),
            types(summary.total),
            models(&summary.models, total),
        ],
        24.0,
    )
}

fn chart(buckets: &[Bucket], width: f32) -> Widget {
    let peak = buckets
        .iter()
        .map(|bucket| bucket.claude + bucket.codex)
        .max()
        .unwrap_or_default();
    #[expect(clippy::cast_precision_loss, reason = "at most ninety bars")]
    let step = width / buckets.len().max(1) as f32;
    let gap = if step > 8.0 { 3.0 } else { 1.0 };
    let bars = buckets.iter().map(|bucket| {
        let total = bucket.claude + bucket.codex;
        let bar = |tokens, provider| {
            block(
                step - gap,
                (CHART * part(tokens, peak)).max(if tokens > 0 { 1.0 } else { 0.0 }),
                color(provider),
                2.0,
            )
        };
        let label = format!("{}: {} tokens", bucket.label, short_count(total));
        Widget::from(RawTooltip::new(
            &label,
            SizedBox::new().width(step).height(CHART).child(
                Column::new([
                    bar(bucket.codex, Provider::Codex),
                    bar(bucket.claude, Provider::Claude),
                ])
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
            small(&short_count(peak)),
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

fn totals(total: Tokens) -> Widget {
    let figures = [
        ("Processed tokens", total.total()),
        ("Cached input", total.cached),
        ("Uncached input", total.uncached + total.cache_writes),
        ("Output", total.output),
    ];
    let figures = figures.map(|(label, value)| {
        Widget::from(Expanded::new(column(
            vec![
                small(label),
                say(&short_count(value), 18.0, FontWeight::W500, ink_color()),
            ],
            2.0,
        )))
    });
    column(vec![heading("Totals"), Row::new(figures).into()], 8.0)
}

fn types(total: Tokens) -> Widget {
    let whole = total.total();
    if whole == 0 {
        return SizedBox::shrink().into();
    }
    let kinds = [
        ("Cached input", total.cached, (147, 197, 253)),
        ("Uncached input", total.uncached, (59, 130, 246)),
        ("Cache writes", total.cache_writes, (167, 139, 250)),
        ("Output", total.output, (16, 185, 129)),
    ];
    let shown = kinds
        .into_iter()
        .filter(|(_, value, _)| *value > 0)
        .map(|(label, value, (r, g, b))| (label, value, crate::theme::rgba(r, g, b, 255)))
        .collect::<Vec<_>>();
    let parts = shown.clone();
    let bar = LayoutBuilder::new(move |_, room| {
        #[expect(clippy::cast_precision_loss, reason = "at most four parts")]
        let width = room.max_width() - 2.0 * (parts.len() - 1) as f32;
        let slivers = parts.iter().map(|(_, value, color)| {
            block((width * part(*value, whole)).max(2.0), 8.0, *color, 2.0)
        });
        ClipRRect::new(4.0, Row::new(slivers.collect::<Vec<_>>()).spacing(2.0)).into()
    });
    let legend = shown.iter().map(|(label, value, color)| {
        Row::new([
            block(8.0, 8.0, *color, 2.0),
            small(label),
            say(&short_count(*value), 12.0, FontWeight::W400, ink_color()),
        ])
        .spacing(6.0)
        .main_axis_size(MainAxisSize::Min)
        .cross_axis_alignment(CrossAxisAlignment::Center)
        .into()
    });
    column(
        vec![
            heading("Tokens by type"),
            SizedBox::new().height(8.0).child(bar).into(),
            Wrap::new(legend.collect::<Vec<Widget>>())
                .spacing(16.0)
                .run_spacing(4.0)
                .into(),
        ],
        10.0,
    )
}

fn models(models: &[Share], total: u64) -> Widget {
    let cell = |child: Widget, width: f32| {
        Widget::from(
            Container::new()
                .width(width)
                .alignment(Alignment::CENTER_RIGHT)
                .child(child),
        )
    };
    let line = || Widget::from(Container::new().height(1.0).color(rule_color()));
    let mut parts = vec![
        heading("Breakdown"),
        row(
            vec![
                Expanded::new(small("Model")).into(),
                cell(small("Share"), 80.0),
                cell(small("Tokens"), 80.0),
            ],
            0.0,
        ),
        line(),
    ];
    if models.is_empty() {
        parts.push(small("No activity in this window."));
    }
    let peak = models.first().map_or(0, |model| model.tokens.total());
    for model in models {
        let tokens = model.tokens.total();
        parts.push(row(
            vec![
                mark(model.provider, 14.0),
                Expanded::new(column(
                    vec![
                        say(&model.name, 14.0, FontWeight::W400, ink_color()),
                        Row::new([block(
                            (192.0 * part(tokens, peak)).max(8.0),
                            2.0,
                            color(model.provider),
                            1.0,
                        )])
                        .into(),
                    ],
                    4.0,
                ))
                .into(),
                cell(small(&percent(tokens, total)), 72.0),
                cell(
                    say(&short_count(tokens), 14.0, FontWeight::W400, ink_color()),
                    72.0,
                ),
            ],
            8.0,
        ));
        parts.push(line());
    }
    column(parts, 8.0)
}
