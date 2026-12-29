//! How much of a subscription is left, as the installed agent tells it. The
//! agent is started for the question alone; no message reaches a model.
//! Pinned T3 claudeUsageLimits.ts, codexUsageLimits.ts and usageLimits.ts.

use crate::{
    agent::{AgentError, program::Programs},
    profile::Provider,
};
use jiff::Timestamp;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Write},
    path::Path,
    process::{Child, Command, Stdio},
    sync::mpsc,
    time::{Duration, Instant},
};

const MINUTE: i64 = 60_000;
const SESSION: i64 = 5 * 60 * MINUTE;
const WEEK: i64 = 7 * 24 * 60 * MINUTE;
const MONTH: i64 = 30 * 24 * 60 * MINUTE;
const PATIENCE: Duration = Duration::from_secs(20);

/// One allowance that refills at a set time.
#[derive(Clone, Debug, PartialEq)]
pub struct Window {
    pub label: String,
    /// From 0 to 100.
    pub used: f64,
    pub resets: Option<i64>,
    /// In milliseconds, where the agent tells it.
    length: Option<i64>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Pace {
    Ahead,
    Even,
    Under,
}

impl Window {
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "0 to 100"
    )]
    pub fn left(&self) -> u32 {
        (100.0 - self.used).round() as u32
    }

    /// How much of its time has gone by, from 0 to 1.
    #[expect(clippy::cast_precision_loss, reason = "a share of a month")]
    fn elapsed(&self, now: i64) -> Option<f64> {
        let (resets, length) = (self.resets?, self.length.filter(|length| *length > 0)?);
        Some(((length - (resets - now)) as f64 / length as f64).clamp(0.0, 1.0))
    }

    /// The percent that even spending would have left by now.
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "0 to 100"
    )]
    pub fn time_left(&self, now: i64) -> Option<u32> {
        Some(((1.0 - self.elapsed(now)?) * 100.0).round() as u32)
    }

    pub fn pace(&self, now: i64) -> Option<Pace> {
        let gap = self.used - self.elapsed(now)? * 100.0;
        Some(if gap > 5.0 {
            Pace::Ahead
        } else if gap < -5.0 {
            Pace::Under
        } else {
            Pace::Even
        })
    }

    pub fn resets_in(&self, now: i64) -> Option<String> {
        let left = self.resets? - now;
        if left <= 0 {
            return Some("resets now".into());
        }
        if left < MINUTE {
            return Some("resets momentarily".into());
        }
        let minutes = left / MINUTE;
        let (days, hours, rest) = (minutes / 1_440, minutes % 1_440 / 60, minutes % 60);
        Some(if days > 0 {
            format!("resets in {days}d {hours}h")
        } else if hours > 0 {
            format!("resets in {hours}h {rest}m")
        } else {
            format!("resets in {rest}m")
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Limits {
    pub plan: Option<String>,
    pub windows: Vec<Window>,
}

#[derive(Debug, thiserror::Error)]
pub enum LimitsError {
    #[error(transparent)]
    Agent(#[from] AgentError),
    #[error("could not ask the agent: {0}")]
    Io(#[from] std::io::Error),
    #[error("This account has no subscription limits.")]
    NoPlan,
    #[error("The agent could not read its limits: {0}")]
    Refused(String),
    #[error("The agent did not answer.")]
    Silent,
    #[error("The agent's answer was not readable.")]
    Unreadable,
}

/// Ends the agent however the question ends.
struct Asked(Child);

impl Drop for Asked {
    fn drop(&mut self) {
        #[cfg(unix)]
        if let Some(group) = i32::try_from(self.0.id())
            .ok()
            .and_then(rustix::process::Pid::from_raw)
        {
            let _ = rustix::process::kill_process_group(group, rustix::process::Signal::KILL);
        }
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Slow: starts the agent. The others' programs tell no limits.
pub fn read(
    programs: &Programs,
    provider: Provider,
    chosen: Option<&Path>,
) -> Result<Limits, LimitsError> {
    if provider.speaks_acp() {
        return Err(LimitsError::NoPlan);
    }
    let mut command = Command::new(programs.find(provider, chosen)?);
    command
        .env("PATH", programs.search_path())
        .envs(programs.environment(provider));
    let mut lines = Vec::new();
    match provider {
        Provider::Claude => {
            command
                .args(["--print", "--verbose", "--no-session-persistence"])
                .args(["--output-format", "stream-json"])
                .args(["--input-format", "stream-json"])
                .args(["--setting-sources", "user", "--strict-mcp-config"])
                .args(["--settings", r#"{"disableAllHooks":true}"#])
                .env("CLAUDE_CODE_ENTRYPOINT", "sdk-rs")
                .env("ENABLE_CLAUDEAI_MCP_SERVERS", "false")
                .env("CLAUDE_CODE_AUTO_CONNECT_IDE", "0")
                .env_remove("CLAUDECODE");
            let ask = |id: &str, request: Value| json!({ "type": "control_request", "request_id": id, "request": request });
            lines.push(ask("start", json!({ "subtype": "initialize" })));
            lines.push(ask(
                "limits",
                json!({ "subtype": "get_usage", "skip_behaviors": true }),
            ));
        }
        Provider::Codex => {
            command.arg("app-server");
            lines.push(json!({ "id": 1, "method": "initialize", "params": {
                "clientInfo": { "name": "butler", "title": "Butler", "version": env!("CARGO_PKG_VERSION") },
                "capabilities": { "experimentalApi": true },
            }}));
            lines.push(json!({ "method": "initialized" }));
            lines.push(json!({ "id": 2, "method": "account/rateLimits/read", "params": null }));
        }
        Provider::Cursor | Provider::Grok | Provider::OpenCode | Provider::Kiro => {}
    }
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    let mut agent = Asked(
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?,
    );
    let (told, answers) = mpsc::channel();
    if let Some(output) = agent.0.stdout.take() {
        std::thread::spawn(move || {
            for line in BufReader::new(output).lines().map_while(Result::ok) {
                if told.send(line).is_err() {
                    break;
                }
            }
        });
    }
    // Kept open until the answer: an agent stops when its input ends.
    let mut input = agent.0.stdin.take();
    if let Some(input) = &mut input {
        for line in lines {
            writeln!(input, "{line}")?;
        }
        input.flush()?;
    }
    let deadline = Instant::now() + PATIENCE;
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        let line = answers
            .recv_timeout(left)
            .map_err(|_| LimitsError::Silent)?;
        let Ok(line) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        let answer = match provider {
            Provider::Codex => codex_answer(&line),
            _ => claude_answer(&line),
        };
        if let Some(answer) = answer {
            return answer;
        }
    }
}

fn at(text: Option<&str>) -> Option<i64> {
    Some(text?.parse::<Timestamp>().ok()?.as_millisecond())
}

fn window(label: &str, used: f64, resets: Option<i64>, length: Option<i64>) -> Window {
    Window {
        label: label.into(),
        used: if used.is_finite() {
            used.clamp(0.0, 100.0)
        } else {
            0.0
        },
        resets,
        length,
    }
}

/// `None` for a line that is not the answer.
fn claude_answer(line: &Value) -> Option<Result<Limits, LimitsError>> {
    #[derive(Deserialize)]
    struct Told {
        subscription_type: Option<String>,
        #[serde(default)]
        rate_limits_available: bool,
        rate_limits: Option<Rates>,
    }
    #[derive(Deserialize)]
    struct Rates {
        five_hour: Option<Share>,
        seven_day: Option<Share>,
        #[serde(default)]
        model_scoped: Option<Vec<Scoped>>,
        extra_usage: Option<Extra>,
    }
    #[derive(Deserialize)]
    struct Share {
        utilization: Option<f64>,
        resets_at: Option<String>,
    }
    #[derive(Deserialize)]
    struct Scoped {
        display_name: String,
        utilization: Option<f64>,
        resets_at: Option<String>,
    }
    #[derive(Deserialize)]
    struct Extra {
        #[serde(default)]
        is_enabled: bool,
        used_credits: Option<f64>,
        monthly_limit: Option<f64>,
        utilization: Option<f64>,
    }
    let response = line
        .get("response")
        .filter(|_| line.get("type").and_then(Value::as_str) == Some("control_response"))?;
    if response.get("request_id").and_then(Value::as_str) != Some("limits") {
        return None;
    }
    if let Some(error) = response.get("error").and_then(Value::as_str) {
        return Some(Err(LimitsError::Refused(error.into())));
    }
    let Some(Ok(told)) = response.get("response").map(Told::deserialize) else {
        return Some(Err(LimitsError::Unreadable));
    };
    let rates = match told.rate_limits {
        _ if !told.rate_limits_available => return Some(Err(LimitsError::NoPlan)),
        None => return Some(Err(LimitsError::Unreadable)),
        Some(rates) => rates,
    };
    let mut windows = Vec::new();
    for (label, share, length) in [
        ("Session", rates.five_hour, SESSION),
        ("Weekly", rates.seven_day, WEEK),
    ] {
        if let Some(share) = share
            && let Some(used) = share.utilization
        {
            let resets = at(share.resets_at.as_deref());
            windows.push(window(label, used, resets, Some(length)));
        }
    }
    for scoped in rates.model_scoped.unwrap_or_default() {
        if let Some(used) = scoped.utilization {
            let label = format!("Weekly · {}", scoped.display_name);
            let resets = at(scoped.resets_at.as_deref());
            windows.push(window(&label, used, resets, Some(WEEK)));
        }
    }
    if let Some(extra) = rates.extra_usage.filter(|extra| extra.is_enabled) {
        let share = extra
            .used_credits
            .zip(extra.monthly_limit)
            .filter(|(used, limit)| *used >= 0.0 && *limit > 0.0)
            .map(|(used, limit)| used / limit * 100.0);
        if let Some(used) = share.or(extra.utilization) {
            windows.push(window("Monthly spend", used, None, None));
        }
    }
    Some(Ok(Limits {
        plan: told.subscription_type.map(|plan| capital(&plan)),
        windows,
    }))
}

fn capital(word: &str) -> String {
    let mut letters = word.chars();
    letters
        .next()
        .map(|first| first.to_uppercase().chain(letters).collect())
        .unwrap_or_default()
}

fn codex_answer(line: &Value) -> Option<Result<Limits, LimitsError>> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Told {
        rate_limits: Rates,
        rate_limits_by_limit_id: Option<std::collections::HashMap<String, Rates>>,
    }
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Rates {
        limit_id: Option<String>,
        plan_type: Option<String>,
        primary: Option<Share>,
        secondary: Option<Share>,
        individual_limit: Option<Individual>,
    }
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Share {
        used_percent: f64,
        resets_at: Option<i64>,
        window_duration_mins: Option<i64>,
    }
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Individual {
        remaining_percent: f64,
        resets_at: Option<i64>,
    }
    if line.get("id").and_then(Value::as_i64) != Some(2) {
        return None;
    }
    if let Some(error) = line.get("error") {
        let words = error.get("message").and_then(Value::as_str);
        return Some(Err(LimitsError::Refused(
            words.unwrap_or("no reason given").into(),
        )));
    }
    let Some(Ok(mut told)) = line.get("result").map(Told::deserialize) else {
        return Some(Err(LimitsError::Unreadable));
    };
    let main = told
        .rate_limits_by_limit_id
        .as_mut()
        .and_then(|all| all.remove("codex"));
    let rates = main.unwrap_or(told.rate_limits);
    // A limit of one model alone is not the account's.
    if rates.limit_id.as_deref().is_some_and(|id| id != "codex") {
        return Some(Err(LimitsError::NoPlan));
    }
    let resets = |seconds: Option<i64>| seconds.filter(|at| *at > 0).map(|at| at * 1_000);
    let monthly = matches!(rates.plan_type.as_deref(), Some("free" | "go"));
    let mut windows = Vec::new();
    for (share, usual) in [
        (rates.primary, if monthly { MONTH } else { SESSION }),
        (rates.secondary, WEEK),
    ] {
        let Some(share) = share else { continue };
        let length = share
            .window_duration_mins
            .map_or(usual, |minutes| minutes * MINUTE);
        let label = match length {
            MONTH.. => "Monthly",
            WEEK.. => "Weekly",
            _ => "Session",
        };
        windows.push(window(
            label,
            share.used_percent,
            resets(share.resets_at),
            Some(length),
        ));
    }
    if let Some(own) = rates.individual_limit {
        windows.push(window(
            "Monthly credit limit",
            100.0 - own.remaining_percent,
            resets(own.resets_at),
            None,
        ));
    }
    Some(Ok(Limits {
        plan: rates.plan_type.map(|plan| capital(&plan)),
        windows,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_window_tells_its_pace_and_when_it_resets() {
        let hour = 60 * MINUTE;
        let one = window("Session", 70.0, Some(3 * hour + 5 * MINUTE), Some(5 * hour));
        assert_eq!(one.left(), 30);
        assert_eq!(one.time_left(0), Some(62));
        assert_eq!(one.pace(0), Some(Pace::Ahead));
        assert_eq!(one.resets_in(0).as_deref(), Some("resets in 3h 5m"));
        assert_eq!(one.resets_in(4 * hour).as_deref(), Some("resets now"));
        let weekly = window("Weekly", 10.0, Some(50 * hour), Some(WEEK));
        assert_eq!(weekly.pace(0), Some(Pace::Under));
        assert_eq!(weekly.resets_in(0).as_deref(), Some("resets in 2d 2h"));
        assert_eq!(window("x", 200.0, None, None).left(), 0);
    }

    #[cfg(unix)]
    #[test]
    fn both_agents_are_asked_and_their_answers_read() {
        use std::os::unix::fs::PermissionsExt;
        let folder = tempfile::tempdir().unwrap();
        for (name, script) in [
            (
                "claude",
                r#"read a; read b
echo '{"type":"control_response","response":{"subtype":"success","request_id":"start","response":{}}}'
case "$b" in *get_usage*) ;; *) exit 1 ;; esac
echo '{"type":"control_response","response":{"subtype":"success","request_id":"limits","response":{"subscription_type":"max","rate_limits_available":true,"rate_limits":{"five_hour":{"utilization":20,"resets_at":"2026-12-29T10:00:00Z"},"seven_day":{"utilization":55.4,"resets_at":null},"model_scoped":[{"display_name":"Fable","utilization":5,"resets_at":null}],"extra_usage":{"is_enabled":true,"monthly_limit":50,"used_credits":10,"utilization":null}}}}}'
sleep 60"#,
            ),
            (
                "codex",
                r#"read a; echo '{"id":1,"result":{}}'; read b; read c
echo '{"method":"account/updated","params":{}}'
echo '{"id":2,"result":{"rateLimits":{"planType":"plus","primary":{"usedPercent":12,"resetsAt":1798542000,"windowDurationMins":300},"secondary":{"usedPercent":40}}}}'
sleep 60"#,
            ),
        ] {
            let path = folder.path().join(name);
            std::fs::write(&path, format!("#!/bin/sh\nPATH=/usr/bin:/bin\n{script}\n")).unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
        }
        let programs = Programs::only_in(folder.path());
        let labels = |limits: &Limits| {
            limits
                .windows
                .iter()
                .map(|window| (window.label.clone(), window.left()))
                .collect::<Vec<_>>()
        };
        let started = Instant::now();
        let claude = read(&programs, Provider::Claude, None).unwrap();
        assert_eq!(claude.plan.as_deref(), Some("Max"));
        assert_eq!(
            labels(&claude),
            [
                ("Session".into(), 80),
                ("Weekly".into(), 45),
                ("Weekly · Fable".into(), 95),
                ("Monthly spend".into(), 80)
            ]
        );
        let codex = read(&programs, Provider::Codex, None).unwrap();
        assert_eq!(
            labels(&codex),
            [("Session".into(), 88), ("Weekly".into(), 60)]
        );
        assert!(codex.windows[0].resets.is_some());
        assert!(started.elapsed() < PATIENCE, "the agents are stopped");
        assert!(matches!(
            read(&programs, Provider::Cursor, None),
            Err(LimitsError::NoPlan)
        ));
    }

    #[test]
    fn an_account_without_a_plan_and_a_refusal_are_told_apart() {
        let answer = |response: Value| {
            claude_answer(&json!({ "type": "control_response", "response": response }))
        };
        assert!(matches!(
            answer(
                json!({ "request_id": "limits", "response": { "rate_limits_available": false } })
            ),
            Some(Err(LimitsError::NoPlan))
        ));
        assert!(matches!(
            answer(json!({ "request_id": "limits", "error": "not signed in" })),
            Some(Err(LimitsError::Refused(_)))
        ));
        assert!(answer(json!({ "request_id": "start" })).is_none());
        let refused = json!({ "id": 2, "error": { "code": 1, "message": "no" } });
        assert!(matches!(
            codex_answer(&refused),
            Some(Err(LimitsError::Refused(_)))
        ));
    }
}
