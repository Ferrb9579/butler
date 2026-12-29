//! How many tokens the agents on this computer have used, from the records
//! that Claude and Codex keep of their own sessions. Nothing leaves the
//! computer. Pinned T3 claudeUsage.ts, codexUsage.ts and usageAggregation.ts.

use crate::{
    accounts::Accounts,
    profile::Provider,
    usage_prices::{Cost, Prices, Request},
};
use jiff::{Timestamp, tz::TimeZone};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    ffi::OsStr,
    fs::File,
    io::{BufRead, BufReader},
    ops::AddAssign,
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

/// A line this long holds a tool's output, never what a request used.
const LINE_LIMIT: usize = 32 * 1024 * 1024;
const DAY: i64 = 86_400_000;
const HOUR: i64 = 3_600_000;
/// Copied history of a forked Codex session arrives in one burst.
const FORK_GAP: i64 = 1_000;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Tokens {
    pub uncached: u64,
    pub cached: u64,
    pub cache_writes: u64,
    pub output: u64,
}

impl Tokens {
    pub fn total(self) -> u64 {
        self.uncached + self.cached + self.cache_writes + self.output
    }

    fn largest(self, other: Self) -> Self {
        Self {
            uncached: self.uncached.max(other.uncached),
            cached: self.cached.max(other.cached),
            cache_writes: self.cache_writes.max(other.cache_writes),
            output: self.output.max(other.output),
        }
    }
}

impl AddAssign for Tokens {
    fn add_assign(&mut self, other: Self) {
        self.uncached += other.uncached;
        self.cached += other.cached;
        self.cache_writes += other.cache_writes;
        self.output += other.output;
    }
}

#[derive(Clone, Debug, PartialEq)]
struct Record {
    provider: Provider,
    at: i64,
    model: String,
    session: String,
    tokens: Tokens,
    long_writes: u64,
    fast: bool,
    /// Dollars that the agent wrote down itself.
    reported: Option<f64>,
    /// The same request can be written more than once.
    request: Option<String>,
}

/// Where the agents keep their records.
#[derive(Clone, Debug, Default)]
pub struct Places {
    claude: Vec<PathBuf>,
    codex: Vec<PathBuf>,
}

impl Places {
    pub fn of_user() -> Self {
        let home = std::env::home_dir();
        let place = |variable: &str, folder: &str| {
            std::env::var_os(variable)
                .filter(|value| !value.is_empty())
                .map(PathBuf::from)
                .or_else(|| Some(home.as_ref()?.join(folder)))
                .into_iter()
                .collect()
        };
        Self {
            claude: place("CLAUDE_CONFIG_DIR", ".claude"),
            codex: place("CODEX_HOME", ".codex"),
        }
    }

    /// The folders of further accounts count too.
    #[must_use]
    pub fn and(mut self, accounts: &Accounts) -> Self {
        self.claude.extend(accounts.folders(Provider::Claude));
        self.codex.extend(accounts.folders(Provider::Codex));
        self
    }

    pub fn under(home: &Path) -> Self {
        Self {
            claude: vec![home.join(".claude")],
            codex: vec![home.join(".codex")],
        }
    }
}

/// What the page counts in.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Metric {
    #[default]
    Limits,
    Cost,
    Tokens,
}

impl Metric {
    pub const ALL: [Self; 3] = [Self::Limits, Self::Cost, Self::Tokens];

    pub fn label(self) -> &'static str {
        match self {
            Self::Limits => "Limits",
            Self::Cost => "Cost",
            Self::Tokens => "Tokens",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Period {
    Day,
    Week,
    #[default]
    Month,
    Quarter,
}

impl Period {
    pub const ALL: [Self; 4] = [Self::Day, Self::Week, Self::Month, Self::Quarter];

    pub fn label(self) -> &'static str {
        match self {
            Self::Day => "Past 24h",
            Self::Week => "7 days",
            Self::Month => "30 days",
            Self::Quarter => "90 days",
        }
    }

    fn days(self) -> i64 {
        match self {
            Self::Day => 1,
            Self::Week => 7,
            Self::Month => 30,
            Self::Quarter => 90,
        }
    }
}

/// One bar of the chart: an hour or a day.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Bucket {
    pub label: String,
    pub claude: u64,
    pub codex: u64,
    pub claude_cost: f64,
    pub codex_cost: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Share {
    pub provider: Provider,
    pub name: String,
    pub tokens: Tokens,
    pub cost: Cost,
    pub sessions: usize,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Summary {
    pub total: Tokens,
    pub cost: Cost,
    pub sessions: usize,
    pub buckets: Vec<Bucket>,
    pub providers: Vec<Share>,
    pub models: Vec<Share>,
}

type Used<'a> = (Tokens, BTreeSet<&'a str>, Cost);

/// Everything that was used in the longest period.
#[derive(Clone, Debug, Default)]
pub struct Usage {
    records: Vec<Record>,
}

impl Usage {
    /// Slow: reads every session file that changed in the longest period.
    pub fn read(places: &Places) -> Self {
        let oldest = SystemTime::now()
            .checked_sub(Duration::from_secs(91 * 86_400))
            .unwrap_or(SystemTime::UNIX_EPOCH);
        let mut files = Vec::new();
        for claude in &places.claude {
            collect(
                &claude.join("projects"),
                oldest,
                Provider::Claude,
                0,
                &mut files,
            );
        }
        for codex in &places.codex {
            for folder in ["sessions", "archived_sessions"] {
                collect(&codex.join(folder), oldest, Provider::Codex, 0, &mut files);
            }
        }
        files.sort();
        let workers = std::thread::available_parallelism()
            .map_or(4, usize::from)
            .min(8);
        let size = files.len().div_ceil(workers).max(1);
        let records = std::thread::scope(|scope| {
            let parts = files
                .chunks(size)
                .map(|files| {
                    scope.spawn(move || {
                        files
                            .iter()
                            .flat_map(|(_, path, provider)| match provider {
                                Provider::Codex => codex_records(path),
                                _ => claude_records(path),
                            })
                            .collect::<Vec<_>>()
                    })
                })
                .collect::<Vec<_>>();
            parts
                .into_iter()
                .flat_map(|part| part.join().unwrap_or_default())
                .collect::<Vec<_>>()
        });
        Self::from_records(records)
    }

    /// Counts a request once, at the most that any copy of it says.
    fn from_records(records: Vec<Record>) -> Self {
        let mut seen: HashMap<(Provider, String), usize> = HashMap::new();
        let mut once: Vec<Record> = Vec::with_capacity(records.len());
        for record in records {
            if let Some(request) = &record.request {
                let key = (record.provider, request.clone());
                if let Some(&place) = seen.get(&key) {
                    let held = &mut once[place];
                    held.tokens = held.tokens.largest(record.tokens);
                    held.long_writes = held.long_writes.max(record.long_writes);
                    held.reported = held.reported.or(record.reported);
                    continue;
                }
                seen.insert(key, once.len());
            }
            once.push(record);
        }
        Self { records: once }
    }

    /// Whether a newer price table could price more of this.
    pub fn outgrew(&self, prices: &Prices) -> bool {
        let models = self.records.iter().map(|record| record.model.as_str());
        let models = models.collect::<BTreeSet<_>>();
        models.into_iter().any(|model| prices.may_be_old(model))
    }

    pub fn summary(
        &self,
        period: Period,
        now: Timestamp,
        zone: &TimeZone,
        prices: &Prices,
        hidden: &[Provider],
    ) -> Summary {
        let hourly = period == Period::Day;
        let end = now.as_millisecond();
        let name = |at: i64| {
            Timestamp::from_millisecond(at)
                .map(|at| at.to_zoned(zone.clone()))
                .map(|at| {
                    if hourly {
                        at.strftime("%-I %p").to_string()
                    } else {
                        at.strftime("%b %-d").to_string()
                    }
                })
                .unwrap_or_default()
        };
        let step = if hourly { HOUR } else { DAY };
        let count = if hourly { 24 } else { period.days() };
        // Days begin at local midnight, so the first one is whole.
        let names = (0..count)
            .rev()
            .map(|back| name(end - back * step))
            .collect::<Vec<_>>();
        let mut buckets = names
            .iter()
            .map(|label| Bucket {
                label: label.clone(),
                ..Bucket::default()
            })
            .collect::<Vec<_>>();
        let place = names
            .iter()
            .enumerate()
            .map(|(index, name)| (name.as_str(), index))
            .collect::<HashMap<_, _>>();
        let since = end - count * step - step;
        let mut total = Tokens::default();
        let mut spent = Cost::default();
        let mut sessions = BTreeSet::new();
        let mut providers: BTreeMap<Provider, Used<'_>> = BTreeMap::new();
        let mut models: BTreeMap<(Provider, &str), Used<'_>> = BTreeMap::new();
        for record in &self.records {
            if record.at <= since || record.at > end || hidden.contains(&record.provider) {
                continue;
            }
            if hourly && record.at <= end - count * step {
                continue;
            }
            let Some(&index) = place.get(name(record.at).as_str()) else {
                continue;
            };
            let bucket = &mut buckets[index];
            let cost = prices.cost(
                &record.model,
                &Request {
                    tokens: record.tokens,
                    long_writes: record.long_writes,
                    fast: record.fast,
                    reported: record.reported,
                },
            );
            match record.provider {
                Provider::Codex => {
                    bucket.codex += record.tokens.total();
                    bucket.codex_cost += cost.total;
                }
                _ => {
                    bucket.claude += record.tokens.total();
                    bucket.claude_cost += cost.total;
                }
            }
            total += record.tokens;
            spent += cost;
            sessions.insert((record.provider, record.session.as_str()));
            let provider = providers.entry(record.provider).or_default();
            provider.0 += record.tokens;
            provider.1.insert(&record.session);
            provider.2 += cost;
            let model = models
                .entry((record.provider, record.model.as_str()))
                .or_default();
            model.0 += record.tokens;
            model.1.insert(&record.session);
            model.2 += cost;
        }
        let ranked = |mut shares: Vec<Share>| {
            shares.sort_by_key(|share| std::cmp::Reverse(share.tokens.total()));
            shares
        };
        Summary {
            total,
            cost: spent,
            sessions: sessions.len(),
            buckets,
            providers: ranked(
                providers
                    .into_iter()
                    .map(|(provider, (tokens, sessions, cost))| Share {
                        cost,
                        provider,
                        name: provider.label().into(),
                        tokens,
                        sessions: sessions.len(),
                    })
                    .collect(),
            ),
            models: ranked(
                models
                    .into_iter()
                    .map(|((provider, model), (tokens, sessions, cost))| Share {
                        cost,
                        provider,
                        name: model.into(),
                        tokens,
                        sessions: sessions.len(),
                    })
                    .collect(),
            ),
        }
    }
}

/// "1.23M", as T3 Code writes token counts.
pub fn short_count(value: u64) -> String {
    if value < 1_000 {
        return value.to_string();
    }
    #[expect(clippy::cast_precision_loss, reason = "shown with three digits")]
    let mut scaled = value as f64 / 1_000.0;
    let trim = |scaled: f64| {
        let digits = match scaled {
            100.0.. => 0,
            10.0.. => 1,
            _ => 2,
        };
        let text = format!("{scaled:.digits$}");
        if text.contains('.') {
            text.trim_end_matches('0').trim_end_matches('.').to_owned()
        } else {
            text
        }
    };
    let mut units = ["K", "M", "B", "T"].into_iter();
    let mut unit = units.next().unwrap_or_default();
    while trim(scaled)
        .parse::<f64>()
        .is_ok_and(|shown| shown >= 1_000.0)
    {
        let Some(next) = units.next() else { break };
        unit = next;
        scaled /= 1_000.0;
    }
    format!("{}{unit}", trim(scaled))
}

fn collect(
    folder: &Path,
    oldest: SystemTime,
    provider: Provider,
    depth: usize,
    files: &mut Vec<(SystemTime, PathBuf, Provider)>,
) {
    // Both keep their files a few folders down.
    if depth > 8 {
        return;
    }
    let Ok(entries) = std::fs::read_dir(folder) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_dir() {
            collect(&path, oldest, provider, depth + 1, files);
        } else if kind.is_file()
            && path.extension() == Some(OsStr::new("jsonl"))
            && let Ok(changed) = entry.metadata().and_then(|metadata| metadata.modified())
            && changed >= oldest
        {
            files.push((changed, path, provider));
        }
    }
}

/// Each line that holds one of these words.
fn lines(path: &Path, words: &[&str], mut each: impl FnMut(&str)) {
    let Ok(file) = File::open(path) else { return };
    let mut reader = BufReader::with_capacity(256 * 1024, file);
    let mut line = Vec::new();
    loop {
        line.clear();
        match reader.read_until(b'\n', &mut line) {
            Ok(0) | Err(_) => return,
            Ok(length) if length > LINE_LIMIT => {}
            Ok(_) => {
                if let Ok(text) = std::str::from_utf8(&line)
                    && words.iter().any(|word| text.contains(word))
                {
                    each(text);
                }
            }
        }
    }
}

fn time(at: Option<&str>) -> Option<i64> {
    Some(at?.parse::<Timestamp>().ok()?.as_millisecond())
}

fn claude_records(path: &Path) -> Vec<Record> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Line {
        #[serde(rename = "type")]
        kind: String,
        timestamp: Option<String>,
        #[serde(default)]
        session_id: String,
        request_id: Option<String>,
        #[serde(rename = "costUSD")]
        cost: Option<f64>,
        message: Option<Message>,
    }
    #[derive(Deserialize)]
    struct Message {
        id: Option<String>,
        #[serde(default)]
        model: String,
        usage: Option<Used>,
    }
    #[derive(Default, Deserialize)]
    #[serde(default)]
    struct Used {
        input_tokens: u64,
        cache_read_input_tokens: u64,
        cache_creation_input_tokens: u64,
        output_tokens: u64,
        cache_creation: Option<Written>,
        speed: Option<String>,
        iterations: Vec<Iteration>,
    }
    #[derive(Default, Deserialize)]
    #[serde(default)]
    struct Written {
        ephemeral_1h_input_tokens: u64,
    }
    /// An advisor's calls run on another model and stand only here.
    #[derive(Default, Deserialize)]
    #[serde(default)]
    struct Iteration {
        #[serde(rename = "type")]
        kind: String,
        model: String,
        input_tokens: u64,
        cache_read_input_tokens: u64,
        cache_creation_input_tokens: u64,
        output_tokens: u64,
        cache_creation: Option<Written>,
    }
    let long =
        |written: Option<Written>| written.map_or(0, |written| written.ephemeral_1h_input_tokens);
    let mut records = Vec::new();
    lines(path, &["\"usage\""], |text| {
        let record = || {
            let line = serde_json::from_str::<Line>(text).ok()?;
            let message = line.message.filter(|_| line.kind == "assistant")?;
            let used = message.usage?;
            // Notes that Claude Code writes itself name no real model.
            if message.model.is_empty() || message.model == "<synthetic>" {
                return None;
            }
            let request = match (message.id, line.request_id) {
                (None, None) => None,
                (id, request) => Some(format!(
                    "{}:{}",
                    id.unwrap_or_default(),
                    request.unwrap_or_default()
                )),
            };
            let at = time(line.timestamp.as_deref())?;
            let fast = used.speed.as_deref() == Some("fast");
            let advice = used
                .iterations
                .into_iter()
                .enumerate()
                .filter(|(_, call)| {
                    call.kind == "advisor_message"
                        && !call.model.is_empty()
                        && call.model != "<synthetic>"
                })
                .map(|(index, call)| Record {
                    provider: Provider::Claude,
                    at,
                    model: call.model,
                    session: line.session_id.clone(),
                    tokens: Tokens {
                        uncached: call.input_tokens,
                        cached: call.cache_read_input_tokens,
                        cache_writes: call.cache_creation_input_tokens,
                        output: call.output_tokens,
                    },
                    long_writes: long(call.cache_creation),
                    fast,
                    reported: None,
                    request: request
                        .as_ref()
                        .map(|request| format!("{request}:advisor:{index}")),
                })
                .collect::<Vec<_>>();
            let own = Record {
                provider: Provider::Claude,
                at,
                model: message.model,
                session: line.session_id,
                tokens: Tokens {
                    uncached: used.input_tokens,
                    cached: used.cache_read_input_tokens,
                    cache_writes: used.cache_creation_input_tokens,
                    output: used.output_tokens,
                },
                long_writes: long(used.cache_creation),
                fast,
                reported: line.cost,
                request,
            };
            Some(std::iter::once(own).chain(advice))
        };
        records.extend(record().into_iter().flatten());
    });
    records
}

fn codex_records(path: &Path) -> Vec<Record> {
    #[derive(Deserialize)]
    struct Line {
        timestamp: Option<String>,
        #[serde(rename = "type")]
        kind: String,
        #[serde(default)]
        payload: serde_json::Value,
    }
    #[derive(Clone, Copy, Default, Deserialize, Eq, PartialEq)]
    #[serde(default)]
    struct Used {
        input_tokens: u64,
        cached_input_tokens: u64,
        cache_write_input_tokens: u64,
        output_tokens: u64,
    }
    #[derive(Deserialize)]
    struct Info {
        last_token_usage: Option<Used>,
        total_token_usage: Option<Used>,
    }
    let mut records = Vec::new();
    let (mut model, mut session) = (String::new(), String::new());
    let mut before: Option<Used> = None;
    let mut copying: Option<i64> = None;
    let (mut opened, mut fast) = (false, false);
    let words = [
        "\"thread_settings_applied\"",
        "\"session_meta\"",
        "\"turn_context\"",
        "\"token_count\"",
    ];
    lines(path, &words, |text| {
        let Ok(line) = serde_json::from_str::<Line>(text) else {
            return;
        };
        let payload = &line.payload;
        let word = |key: &str| payload.get(key).and_then(serde_json::Value::as_str);
        match line.kind.as_str() {
            "session_meta" if !opened => {
                opened = true;
                session = word("id").or(word("session_id")).unwrap_or_default().into();
                let forked = word("forked_from_id").is_some()
                    || payload
                        .pointer("/source/subagent/thread_spawn/parent_thread_id")
                        .is_some();
                copying = time(line.timestamp.as_deref()).filter(|_| forked);
            }
            "turn_context" => {
                if let Some(named) = word("model") {
                    model = named.to_owned();
                }
            }
            "event_msg" if word("type") == Some("thread_settings_applied") => {
                let tier = payload
                    .pointer("/thread_settings/service_tier")
                    .and_then(serde_json::Value::as_str);
                fast = matches!(tier, Some("fast" | "priority"));
            }
            "event_msg" if word("type") == Some("token_count") => {
                let Some(at) = time(line.timestamp.as_deref()) else {
                    return;
                };
                let info = payload
                    .get("info")
                    .and_then(|info| Info::deserialize(info).ok());
                let Some(info) = info else { return };
                // The same total again reports nothing new.
                let repeated = info.total_token_usage.is_some() && info.total_token_usage == before;
                before = info.total_token_usage.or(before);
                if let Some(last) = copying {
                    if at - last < FORK_GAP {
                        copying = Some(at);
                        return;
                    }
                    copying = None;
                }
                let Some(used) = info.last_token_usage.filter(|_| !repeated) else {
                    return;
                };
                let held = used.cached_input_tokens + used.cache_write_input_tokens;
                records.push(Record {
                    provider: Provider::Codex,
                    at,
                    model: if model.is_empty() {
                        "Unknown model".into()
                    } else {
                        model.clone()
                    },
                    session: session.clone(),
                    tokens: Tokens {
                        uncached: used.input_tokens.saturating_sub(held),
                        cached: used.cached_input_tokens,
                        cache_writes: used.cache_write_input_tokens,
                        output: used.output_tokens,
                    },
                    long_writes: 0,
                    fast,
                    reported: None,
                    request: None,
                });
            }
            _ => {}
        }
    });
    records
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn counts_are_short() {
        for (value, text) in [
            (999, "999"),
            (1_000, "1K"),
            (12_340, "12.3K"),
            (999_999, "1M"),
            (1_234_567, "1.23M"),
            (250_000_000, "250M"),
        ] {
            assert_eq!(short_count(value), text);
        }
    }

    #[test]
    fn both_agents_records_are_counted_once_and_split_by_day_and_model() {
        let home = tempfile::tempdir().unwrap();
        let claude = home.path().join(".claude/projects/-work");
        let codex = home.path().join(".codex/sessions/2026/12/28");
        fs::create_dir_all(&claude).unwrap();
        fs::create_dir_all(&codex).unwrap();
        let said = |id: &str, at: &str, output: u32| {
            format!(
                r#"{{"type":"assistant","timestamp":"{at}","sessionId":"s1","requestId":"r","message":{{"id":"{id}","model":"claude-opus-5-5","usage":{{"input_tokens":10,"cache_read_input_tokens":100,"cache_creation_input_tokens":5,"output_tokens":{output}}}}}}}"#
            )
        };
        fs::write(
            claude.join("a.jsonl"),
            [
                said("m1", "2026-12-28T10:00:00Z", 1),
                said("m1", "2026-12-28T10:00:01Z", 20),
                said("m2", "2026-12-26T10:00:00Z", 7),
                said("old", "2026-10-26T10:00:00Z", 7),
                r#"{"type":"assistant","timestamp":"2026-12-28T10:00:00Z","message":{"model":"<synthetic>","usage":{"input_tokens":9}}}"#.into(),
                "not json with \"usage\"".into(),
            ]
            .join("\n"),
        )
        .unwrap();
        let used = |at: &str, last: u32, total: u32| {
            format!(
                r#"{{"timestamp":"{at}","type":"event_msg","payload":{{"type":"token_count","info":{{"last_token_usage":{{"input_tokens":{last},"cached_input_tokens":30,"output_tokens":4}},"total_token_usage":{{"input_tokens":{total},"cached_input_tokens":30,"output_tokens":4}}}}}}}}"#
            )
        };
        fs::write(
            codex.join("b.jsonl"),
            [
                r#"{"timestamp":"2026-12-28T09:00:00Z","type":"session_meta","payload":{"id":"c1","forked_from_id":"c0"}}"#.to_owned(),
                used("2026-12-28T09:00:00.030Z", 500, 500),
                r#"{"timestamp":"2026-12-28T09:00:05Z","type":"turn_context","payload":{"model":"gpt-6-codex"}}"#.to_owned(),
                used("2026-12-28T09:00:09Z", 40, 540),
                used("2026-12-28T09:00:09.500Z", 40, 540),
                r#"{"timestamp":"2026-12-28T09:01:00Z","type":"event_msg","payload":{"type":"token_count","info":null}}"#.to_owned(),
            ]
            .join("\n"),
        )
        .unwrap();
        let usage = Usage::read(&Places::under(home.path()));
        let now = "2026-12-28T12:00:00Z".parse().unwrap();
        let prices = Prices::read(
            r#"{"claude-opus-5-5":{"input_cost_per_token":0.01,"output_cost_per_token":1}}"#,
        )
        .unwrap();
        assert!(usage.outgrew(&prices));
        let week = usage.summary(Period::Week, now, &TimeZone::UTC, &prices, &[]);
        assert_eq!(week.sessions, 2);
        assert_eq!(week.buckets.len(), 7);
        assert_eq!(week.buckets[6].label, "Dec 28");
        assert_eq!((week.buckets[6].claude, week.buckets[6].codex), (135, 44));
        assert_eq!(week.buckets[4].claude, 122);
        assert_eq!(week.models[0].name, "claude-opus-5-5");
        // Both requests: 115 tokens of input, then 20 and 7 of output.
        assert!((week.models[0].cost.total - 29.3).abs() < 1e-9);
        assert!((week.buckets[6].claude_cost - 21.15).abs() < 1e-9);
        assert!(week.models[1].cost.unknown() && !week.cost.unknown());
        assert_eq!(
            week.models[1].tokens,
            Tokens {
                uncached: 10,
                cached: 30,
                cache_writes: 0,
                output: 4
            }
        );
        assert_eq!(week.providers.len(), 2);
        let day = usage.summary(Period::Day, now, &TimeZone::UTC, &prices, &[]);
        assert_eq!(day.total.total(), 179);
        assert_eq!(day.buckets[20].label, "9 AM");
        assert_eq!(day.buckets[20].codex, 44);
        let quarter = usage.summary(Period::Quarter, now, &TimeZone::UTC, &prices, &[]);
        assert_eq!(quarter.total.total(), 179 + 122 + 122);
    }
}
