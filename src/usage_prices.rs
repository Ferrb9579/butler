//! What tokens cost at each maker's list price, from LiteLLM's table.
//! Pinned T3 usagePricing.ts.

use crate::usage::Tokens;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::{
    collections::{BTreeMap, HashMap},
    ops::AddAssign,
};

/// Dollars for each token.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Rates {
    input: f64,
    output: f64,
    cached: f64,
    writes: f64,
    /// A cache entry that is kept for an hour.
    long_writes: f64,
}

impl Rates {
    fn times(self, factor: f64) -> Self {
        Self {
            input: self.input * factor,
            output: self.output * factor,
            cached: self.cached * factor,
            writes: self.writes * factor,
            long_writes: self.long_writes * factor,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Speeds {
    standard: Rates,
    fast: Option<Rates>,
}

#[derive(Clone, Debug, PartialEq)]
struct Rate {
    base: Speeds,
    /// A request with more input than this pays this for every token.
    tiers: Vec<(u64, Speeds)>,
}

/// What one request used, and what decides its price.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Request {
    pub tokens: Tokens,
    /// The part of the cache writes that is kept for an hour.
    pub long_writes: u64,
    pub fast: bool,
    /// Dollars, when the agent wrote them down itself.
    pub reported: Option<f64>,
}

/// Dollars.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Cost {
    pub total: f64,
    pub input: f64,
    pub cached: f64,
    pub writes: f64,
    pub output: f64,
    /// What reading from the cache saved.
    pub saved: f64,
    pub requests: u64,
    /// Requests of models that the table does not list.
    pub unpriced: u64,
}

impl Cost {
    pub fn unknown(&self) -> bool {
        self.requests > 0 && self.unpriced == self.requests
    }
}

impl AddAssign for Cost {
    fn add_assign(&mut self, other: Self) {
        self.total += other.total;
        self.input += other.input;
        self.cached += other.cached;
        self.writes += other.writes;
        self.output += other.output;
        self.saved += other.saved;
        self.requests += other.requests;
        self.unpriced += other.unpriced;
    }
}

/// Dollars for a million tokens, as the user wrote them. The cache costs what
/// new input does unless it has a price of its own.
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OwnPrice {
    #[serde(rename = "inputCostPerMillionTokens")]
    pub input: f64,
    #[serde(rename = "outputCostPerMillionTokens")]
    pub output: f64,
    #[serde(
        rename = "cacheReadCostPerMillionTokens",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub cached: Option<f64>,
    #[serde(
        rename = "cacheWriteCostPerMillionTokens",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub writes: Option<f64>,
}

impl OwnPrice {
    /// From what was typed; none if a needed price is missing or not one.
    pub fn typed(input: &str, output: &str, cached: &str, writes: &str) -> Option<Self> {
        let read = |text: &str| {
            let text = text.trim().trim_start_matches('$');
            let price = text.parse::<f64>().ok()?;
            (price.is_finite() && price >= 0.0).then_some(price)
        };
        let optional = |text: &str| match text.trim() {
            "" => Some(None),
            text => read(text).map(Some),
        };
        Some(Self {
            input: read(input)?,
            output: read(output)?,
            cached: optional(cached)?,
            writes: optional(writes)?,
        })
    }
}

#[derive(Clone, Debug, Default)]
pub struct Prices(HashMap<String, Rate>);

/// Makers whose own price beats a reseller's for a bare name.
const MAKERS: [&str; 7] = [
    "anthropic",
    "deepseek",
    "gemini",
    "meta",
    "mistral",
    "openai",
    "xai",
];

/// Family names say nothing about which generation it was.
const NAMELESS: [&str; 6] = [
    "<synthetic>",
    "synthetic",
    "opus",
    "sonnet",
    "haiku",
    "fable",
];

impl Prices {
    pub fn read(text: &str) -> serde_json::Result<Self> {
        let document = serde_json::from_str::<HashMap<String, Value>>(text)?;
        let mut table = HashMap::new();
        for (name, entry) in &document {
            // The table also has a sample and entries without a price.
            if let Some(rate) = Map::deserialize(entry).ok().and_then(|map| rate(&map)) {
                table.insert(key(name), rate);
            }
        }
        // "openai/gpt-6" also answers to "gpt-6", unless prices disagree.
        let mut aliases: HashMap<String, (Option<Rate>, bool)> = HashMap::new();
        for (name, rate) in &table {
            let (alias, maker) = match name.rsplit_once('/') {
                Some((path, bare)) => {
                    let maker = path.split('/').next().unwrap_or_default();
                    (bare, MAKERS.contains(&maker))
                }
                None => (name.strip_prefix("anthropic.").unwrap_or(name), false),
            };
            if alias.is_empty() || alias == name || table.contains_key(alias) {
                continue;
            }
            match aliases.get_mut(alias) {
                Some((held, held_maker)) if *held_maker == maker => {
                    if held.as_ref() != Some(rate) {
                        *held = None;
                    }
                }
                Some(held) if maker => *held = (Some(rate.clone()), true),
                Some(_) => {}
                None => {
                    aliases.insert(alias.to_owned(), (Some(rate.clone()), maker));
                }
            }
        }
        table.extend(
            aliases
                .into_iter()
                .filter_map(|(alias, (rate, _))| Some((alias, rate?))),
        );
        Ok(Self(table))
    }

    /// The user's own prices come before the listed ones.
    #[must_use]
    pub fn with_own(mut self, own: &BTreeMap<String, OwnPrice>) -> Self {
        const MILLION: f64 = 1_000_000.0;
        for (model, price) in own {
            let writes = price.writes.unwrap_or(price.input);
            let standard = Rates {
                input: price.input,
                output: price.output,
                cached: price.cached.unwrap_or(price.input),
                writes,
                long_writes: writes,
            };
            let base = Speeds {
                standard: standard.times(1.0 / MILLION),
                fast: None,
            };
            let rate = Rate {
                base,
                tiers: Vec::new(),
            };
            self.0.insert(key(model), rate);
        }
        self
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    fn rate(&self, model: &str) -> Option<&Rate> {
        let name = key(model);
        // "[1m]" only asks for a longer context.
        let name = name.split('[').next().unwrap_or_default();
        let bare = name.rsplit('/').next().unwrap_or_default();
        if bare.is_empty() || NAMELESS.contains(&bare) {
            return None;
        }
        self.0.get(name)
    }

    pub fn knows(&self, model: &str) -> bool {
        self.rate(model).is_some()
    }

    /// Whether a newer table could list a model that this one does not.
    pub fn may_be_old(&self, model: &str) -> bool {
        let name = key(model);
        !name.is_empty()
            && !NAMELESS.contains(&name.as_str())
            && name != "unknown model"
            && !self.knows(model)
    }

    pub fn cost(&self, model: &str, request: &Request) -> Cost {
        let once = Cost {
            requests: 1,
            ..Cost::default()
        };
        let reported = request.reported.filter(|dollars| dollars.is_finite());
        let Some(rate) = self.rate(model) else {
            return Cost {
                total: reported.unwrap_or_default(),
                unpriced: u64::from(reported.is_none()),
                ..once
            };
        };
        let tokens = request.tokens;
        let prompt = tokens.uncached + tokens.cached + tokens.cache_writes;
        let tier = rate.tiers.iter().find(|(above, _)| prompt > *above);
        let speeds = tier.map(|(_, speeds)| speeds);
        let standard = speeds.map_or(rate.base.standard, |speeds| speeds.standard);
        let rates = if request.fast {
            speeds
                .and_then(|speeds| speeds.fast)
                .or(rate.base.fast)
                .unwrap_or(standard)
        } else {
            standard
        };
        #[expect(clippy::cast_precision_loss, reason = "an estimate in dollars")]
        let price = |tokens: u64, rate: f64| tokens as f64 * rate;
        let long = request.long_writes.min(tokens.cache_writes);
        let mut cost = Cost {
            input: price(tokens.uncached, rates.input),
            cached: price(tokens.cached, rates.cached),
            writes: price(tokens.cache_writes - long, rates.writes)
                + price(long, rates.long_writes),
            output: price(tokens.output, rates.output),
            saved: price(tokens.cached, rates.input - rates.cached),
            ..once
        };
        let listed = cost.input + cost.cached + cost.writes + cost.output;
        cost.total = reported.unwrap_or(listed);
        if listed > 0.0 {
            let scale = cost.total / listed;
            for part in [
                &mut cost.input,
                &mut cost.cached,
                &mut cost.writes,
                &mut cost.output,
            ] {
                *part *= scale;
            }
        }
        cost
    }
}

fn key(model: &str) -> String {
    model.trim().to_lowercase()
}

type Entry = Map<String, Value>;

fn number(entry: &Entry, name: &str) -> Option<f64> {
    entry.get(name)?.as_f64().filter(|value| value.is_finite())
}

/// A missing cache price keeps its proportion to the input price, or is the
/// input price itself.
fn rates(
    entry: &Entry,
    suffix: &str,
    standard: Option<Rates>,
    output: Option<f64>,
) -> Option<Rates> {
    let of = |name: &str| number(entry, &format!("{name}{suffix}"));
    let input = of("input_cost_per_token")?;
    let output = of("output_cost_per_token").or(output)?;
    let standard = standard.filter(|standard| standard.input > 0.0);
    let scaled = |pick: fn(Rates) -> f64| standard.map(|base| pick(base) / base.input * input);
    let writes = of("cache_creation_input_token_cost")
        .or(scaled(|base| base.writes))
        .unwrap_or(input);
    Some(Rates {
        input,
        output,
        cached: of("cache_read_input_token_cost")
            .or(scaled(|base| base.cached))
            .unwrap_or(input),
        writes,
        long_writes: of("cache_creation_input_token_cost_above_1hr")
            .or(scaled(|base| base.long_writes))
            .unwrap_or(writes),
    })
}

fn rate(entry: &Entry) -> Option<Rate> {
    let base = rates(entry, "", None, None)?;
    let factor = entry
        .get("provider_specific_entry")
        .and_then(|specific| specific.get("fast")?.as_f64())
        .filter(|factor| *factor > 0.0);
    let speeds = |standard: Rates, suffix: &str| Speeds {
        standard,
        fast: match factor {
            Some(factor) => Some(standard.times(factor)),
            None => rates(entry, &format!("{suffix}_priority"), Some(standard), None),
        },
    };
    let mut above = entry
        .keys()
        .filter_map(|name| {
            let name = name.strip_prefix("input_cost_per_token_above_")?;
            name.split_once("k_tokens")?.0.parse::<u64>().ok()
        })
        .collect::<Vec<_>>();
    above.sort_unstable_by(|a, b| b.cmp(a));
    above.dedup();
    let tiers = above.into_iter().map(|thousands| {
        let suffix = format!("_above_{thousands}k_tokens");
        let standard = rates(entry, &suffix, Some(base), Some(base.output)).unwrap_or(base);
        (thousands * 1_000, speeds(standard, &suffix))
    });
    Some(Rate {
        tiers: tiers.collect(),
        base: speeds(base, ""),
    })
}

/// "$1,234.50", and "$0.0042" where cents would hide it.
pub fn dollars(value: f64) -> String {
    if value != 0.0 && value.abs() < 0.01 {
        return format!("${value:.4}");
    }
    let text = format!("{value:.2}");
    let (whole, cents) = text.split_once('.').unwrap_or((&text, "00"));
    let mut grouped = String::new();
    for (index, digit) in whole.chars().enumerate() {
        if index > 0 && (whole.len() - index).is_multiple_of(3) {
            grouped.push(',');
        }
        grouped.push(digit);
    }
    format!("${grouped}.{cents}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_price_of_ones_own_beats_the_table() {
        assert_eq!(OwnPrice::typed("1", "", "", ""), None);
        assert_eq!(OwnPrice::typed("-1", "2", "", ""), None);
        let own = OwnPrice::typed("$2", "10", "0.5", " ").unwrap();
        let prices = Prices::default().with_own(&BTreeMap::from([("My-Model".into(), own)]));
        let request = Request {
            tokens: Tokens {
                uncached: 1_000_000,
                cached: 2_000_000,
                cache_writes: 1_000_000,
                output: 100_000,
                ..Tokens::default()
            },
            ..Request::default()
        };
        let cost = prices.cost("my-model", &request);
        assert!(
            (cost.total - (2.0 + 1.0 + 2.0 + 1.0)).abs() < 1e-9,
            "{cost:?}"
        );
        assert_eq!(cost.unpriced, 0);
    }

    const TABLE: &str = r#"{
 "sample_spec": {"input_cost_per_token": "a number"},
 "claude-test-9": {"input_cost_per_token": 0.00001, "output_cost_per_token": 0.00005,
  "cache_read_input_token_cost": 0.000001, "cache_creation_input_token_cost": 0.0000125,
  "cache_creation_input_token_cost_above_1hr": 0.00002,
  "input_cost_per_token_above_200k_tokens": 0.00002,
  "provider_specific_entry": {"fast": 2}},
 "openai/gpt-test": {"input_cost_per_token": 0.000002, "output_cost_per_token": 0.00001,
  "input_cost_per_token_priority": 0.000004, "output_cost_per_token_priority": 0.00002},
 "reseller/gpt-test": {"input_cost_per_token": 0.000009, "output_cost_per_token": 0.00001},
 "a/twice": {"input_cost_per_token": 1, "output_cost_per_token": 1},
 "b/twice": {"input_cost_per_token": 2, "output_cost_per_token": 1}}"#;

    fn near(left: f64, right: f64) -> bool {
        (left - right).abs() < 1e-9
    }

    #[test]
    fn a_request_costs_what_its_model_tier_and_speed_say() {
        let prices = Prices::read(TABLE).unwrap();
        let mut request = Request {
            tokens: Tokens {
                uncached: 1_000,
                cached: 10_000,
                cache_writes: 2_000,
                output: 100,
            },
            long_writes: 1_000,
            ..Request::default()
        };
        let cost = prices.cost("Claude-Test-9[1m]", &request);
        assert!(near(cost.input, 0.01) && near(cost.cached, 0.01));
        assert!(near(cost.writes, 0.0125 + 0.02) && near(cost.output, 0.005));
        assert!(near(cost.total, 0.0575) && near(cost.saved, 0.09));
        request.fast = true;
        assert!(near(prices.cost("claude-test-9", &request).total, 0.115));
        request.fast = false;
        // The agent's own figure wins and is split the same way.
        request.reported = Some(0.115);
        let cost = prices.cost("claude-test-9", &request);
        assert!(near(cost.total, 0.115) && near(cost.input, 0.02));
        request.reported = None;
        request.tokens.cached = 300_000;
        // Twice the input price above the limit; the output price stays.
        let cost = prices.cost("claude-test-9", &request);
        assert!(near(cost.cached, 0.6) && near(cost.output, 0.005));
    }

    #[test]
    fn bare_names_use_the_makers_price_and_unclear_ones_have_none() {
        let prices = Prices::read(TABLE).unwrap();
        let request = Request {
            tokens: Tokens {
                uncached: 1_000,
                ..Tokens::default()
            },
            fast: true,
            ..Request::default()
        };
        assert!(near(prices.cost("gpt-test", &request).total, 0.004));
        assert!(!prices.knows("twice") && prices.may_be_old("twice"));
        assert!(!prices.may_be_old("opus") && !prices.may_be_old("gpt-test"));
        let cost = prices.cost("twice", &request);
        assert!(cost.unknown() && cost.total == 0.0);
    }

    #[test]
    fn dollars_are_grouped() {
        for (value, text) in [
            (0.0, "$0.00"),
            (0.0042, "$0.0042"),
            (12.5, "$12.50"),
            (999.999, "$1,000.00"),
            (1_234_567.0, "$1,234,567.00"),
        ] {
            assert_eq!(dollars(value), text);
        }
    }
}
