//! T3-compatible keybinding rule parsing and precedence. This module does not
//! install native keyboard handlers or apply changes to an environment.
//!
//! See T3 v0.1.11 packages/shared/src/keybindings.ts and
//! apps/web/src/keybindings.ts at 59651c1761f6c63e9b6056839067066968e6a406.
//! The corresponding upstream MIT notice ships with Butler.

use incular::core::{Code, KeyboardEvent, Modifiers as NativeModifiers};
use std::collections::HashSet;

#[path = "reference_keybindings_generated.rs"]
mod generated;

pub struct RowData {
    pub group: &'static str,
    pub title: &'static str,
    pub command: &'static str,
    pub key: &'static str,
    pub when: &'static str,
    rank: usize,
}

pub fn catalog() -> &'static [RowData] {
    generated::DEFAULTS
}

/// Selectable pinned commands include entries without a default shortcut.
pub fn command_options() -> &'static [(&'static str, &'static str)] {
    generated::COMMAND_OPTIONS
}

/// The UI groups and sorts commands, but dispatch must keep the T3 definition
/// order so the last matching rule wins on any overlap of conditions.
pub fn defaults() -> Vec<Rule> {
    let mut rows: Vec<_> = catalog().iter().collect();
    rows.sort_unstable_by_key(|row| row.rank);
    rows.into_iter()
        .map(|row| {
            Rule::compile(
                row.command,
                row.key,
                (!row.when.is_empty()).then_some(row.when),
            )
            .expect("the pinned default keybinding catalog compiles")
        })
        .collect()
}

const MAX_KEY_LENGTH: usize = 64;
const MAX_WHEN_LENGTH: usize = 256;
const MAX_WHEN_DEPTH: usize = 64;
pub(crate) const MAX_RULES: usize = 256;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Modifiers {
    pub meta: bool,
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Shortcut {
    pub key: String,
    modifiers: Modifiers,
    primary: bool,
}

impl Shortcut {
    pub fn parse(input: &str) -> Option<Self> {
        let input = input.trim();
        if input.is_empty() || input.encode_utf16().count() > MAX_KEY_LENGTH {
            return None;
        }
        let folded = input.to_lowercase();
        let mut tokens: Vec<_> = folded.split('+').map(str::trim).collect();
        let mut literal_plus = false;
        while tokens.last() == Some(&"") {
            literal_plus = true;
            tokens.pop();
        }
        if literal_plus {
            tokens.push("+");
        }

        let mut key = None;
        let mut modifiers = Modifiers::default();
        let mut primary = false;
        for token in tokens {
            match token {
                "" => return None,
                "cmd" | "meta" => modifiers.meta = true,
                "ctrl" | "control" => modifiers.ctrl = true,
                "alt" | "option" => modifiers.alt = true,
                "shift" => modifiers.shift = true,
                "mod" => primary = true,
                _ if key.is_some() => return None,
                _ => {
                    key = Some(match token {
                        "esc" => "escape",
                        "space" => " ",
                        other => other,
                    })
                }
            }
        }
        Some(Self {
            key: key?.into(),
            modifiers,
            primary,
        })
    }

    pub fn resolved_modifiers(&self, mac: bool) -> Modifiers {
        Modifiers {
            meta: self.modifiers.meta || self.primary && mac,
            ctrl: self.modifiers.ctrl || self.primary && !mac,
            ..self.modifiers
        }
    }

    pub fn display(&self, mac: bool) -> String {
        let key = match self.key.as_str() {
            " " => "Space".to_owned(),
            "escape" => "Esc".to_owned(),
            "arrowup" => "Up".to_owned(),
            "arrowdown" => "Down".to_owned(),
            "arrowleft" => "Left".to_owned(),
            "arrowright" => "Right".to_owned(),
            "pageup" => "PageUp".to_owned(),
            "pagedown" => "PageDown".to_owned(),
            input => {
                let mut chars = input.chars();
                chars.next().map_or_else(String::new, |first| {
                    first.to_uppercase().chain(chars).collect()
                })
            }
        };
        let modifiers = self.resolved_modifiers(mac);
        let flags = if mac {
            [
                (modifiers.ctrl, "⌃"),
                (modifiers.alt, "⌥"),
                (modifiers.shift, "⇧"),
                (modifiers.meta, "⌘"),
            ]
        } else {
            [
                (modifiers.ctrl, "Ctrl"),
                (modifiers.alt, "Alt"),
                (modifiers.shift, "Shift"),
                (modifiers.meta, "Meta"),
            ]
        };
        flags
            .into_iter()
            .filter_map(|(on, name)| on.then_some(name))
            .chain(std::iter::once(key.as_str()))
            .collect::<Vec<_>>()
            .join(if mac { "" } else { "+" })
    }

    pub fn input(&self) -> String {
        let mut parts = Vec::new();
        for (enabled, name) in [
            (self.primary, "mod"),
            (self.modifiers.meta, "meta"),
            (self.modifiers.ctrl, "ctrl"),
            (self.modifiers.alt, "alt"),
            (self.modifiers.shift, "shift"),
        ] {
            if enabled {
                parts.push(name);
            }
        }
        parts.push(match self.key.as_str() {
            " " => "space",
            "escape" => "esc",
            key => key,
        });
        parts.join("+")
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum When {
    Name(String),
    Not(Box<Self>),
    And(Box<Self>, Box<Self>),
    Or(Box<Self>, Box<Self>),
}

impl When {
    pub fn parse(input: &str) -> Option<Self> {
        let input = input.trim();
        if input.encode_utf16().count() > MAX_WHEN_LENGTH {
            return None;
        }
        let mut p = WhenParser { rest: input };
        let ast = p.or(0)?;
        p.rest.trim_start().is_empty().then_some(ast)
    }

    pub fn input_expression(&self) -> String {
        fn operand(value: &When) -> String {
            if matches!(value, When::And(..) | When::Or(..)) {
                format!("({})", value.input_expression())
            } else {
                value.input_expression()
            }
        }
        match self {
            Self::Name(name) => name.clone(),
            Self::Not(inner) => format!("!{}", operand(inner)),
            Self::And(a, b) => format!("{} && {}", operand(a), operand(b)),
            Self::Or(a, b) => format!("{} || {}", operand(a), operand(b)),
        }
    }

    pub fn matches(&self, context: &impl Fn(&str) -> bool) -> bool {
        match self {
            Self::Name(name) if name == "true" => true,
            Self::Name(name) if name == "false" => false,
            Self::Name(name) => context(name),
            Self::Not(inner) => !inner.matches(context),
            Self::And(a, b) => a.matches(context) && b.matches(context),
            Self::Or(a, b) => a.matches(context) || b.matches(context),
        }
    }
}

struct WhenParser<'a> {
    rest: &'a str,
}

impl<'a> WhenParser<'a> {
    fn take(&mut self, token: &str) -> bool {
        let Some(rest) = self.rest.trim_start().strip_prefix(token) else {
            return false;
        };
        self.rest = rest;
        true
    }

    fn primary(&mut self, depth: usize) -> Option<When> {
        if depth > MAX_WHEN_DEPTH {
            return None;
        }
        if self.take("(") {
            let child = self.or(depth + 1)?;
            return self.take(")").then_some(child);
        }
        let rest = self.rest.trim_start();
        let first = *rest.as_bytes().first()?;
        if !first.is_ascii_alphabetic() && first != b'_' {
            return None;
        }
        let len = rest
            .bytes()
            .take_while(|byte| byte.is_ascii_alphanumeric() || b"_.-".contains(byte))
            .count();
        let (name, rest) = rest.split_at(len);
        self.rest = rest;
        Some(When::Name(name.into()))
    }

    fn unary(&mut self, depth: usize) -> Option<When> {
        let mut count = 0;
        while self.take("!") {
            count += 1;
            if count > MAX_WHEN_DEPTH {
                return None;
            }
        }
        let mut node = self.primary(depth)?;
        for _ in 0..count {
            node = When::Not(Box::new(node));
        }
        Some(node)
    }

    fn and(&mut self, depth: usize) -> Option<When> {
        let mut left = self.unary(depth)?;
        while self.take("&&") {
            left = When::And(Box::new(left), Box::new(self.unary(depth)?));
        }
        Some(left)
    }

    fn or(&mut self, depth: usize) -> Option<When> {
        let mut left = self.and(depth)?;
        while self.take("||") {
            left = When::Or(Box::new(left), Box::new(self.and(depth)?));
        }
        Some(left)
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Rule {
    pub command: String,
    pub shortcut: Shortcut,
    pub when: Option<When>,
}

impl Rule {
    /// Compile a rule after the command has been validated by the caller's
    /// command catalog. A present but empty condition is not valid config.
    pub fn compile(command: impl Into<String>, key: &str, when: Option<&str>) -> Option<Self> {
        Some(Self {
            command: command.into(),
            shortcut: Shortcut::parse(key)?,
            when: match when {
                Some(when) => Some(When::parse(when)?),
                None => None,
            },
        })
    }
}

/// Any valid custom rule for a command replaces all of that command's
/// defaults, including aliases. A false condition keeps a rule unassigned.
pub fn merge(defaults: &[Rule], custom: &[Rule]) -> Vec<Rule> {
    let replaced: HashSet<_> = custom.iter().map(|rule| rule.command.as_str()).collect();
    let mut merged: Vec<_> = defaults
        .iter()
        .filter(|rule| !replaced.contains(rule.command.as_str()))
        .chain(custom)
        .cloned()
        .collect();
    if merged.len() > MAX_RULES {
        merged.drain(..merged.len() - MAX_RULES);
    }
    merged
}

/// The chord keys here are already normalized alternatives for a platform
/// event. Keeping native key-layout mapping and AltGr handling at its boundary
/// avoids treating a physical key code as the actual text key.
pub fn resolve<'a>(
    rules: &'a [Rule],
    event_keys: &[&str],
    modifiers: Modifiers,
    mac: bool,
    context: &impl Fn(&str) -> bool,
) -> Option<&'a str> {
    rules
        .iter()
        .rev()
        .find(|rule| {
            rule.when.as_ref().is_none_or(|when| when.matches(context))
                && event_keys.contains(&rule.shortcut.key.as_str())
                && expected(rule, mac, context) == modifiers
        })
        .map(|rule| rule.command.as_str())
}

/// Boundary adapter for an Incular desktop event. Mirrors T3's
/// packages/shared/src/keybindingMatching.ts, which distinguishes the
/// logical letter from the physical punctuation position.
pub fn resolve_native<'a>(
    rules: &'a [Rule],
    event: &KeyboardEvent,
    mac: bool,
    context: &impl Fn(&str) -> bool,
) -> Option<&'a str> {
    if !event.state.is_down() || event.is_composing {
        return None;
    }
    let logical = event.key.to_string().to_lowercase();
    let logical = if logical == "esc" { "escape" } else { &logical };
    let letter = matches!(logical.as_bytes(), [b'a'..=b'z']);
    if !mac
        && event.modifiers.contains(NativeModifiers::ALT_GRAPH)
        && !matches!(logical.as_bytes(), [b'a'..=b'z' | b'0'..=b'9'])
    {
        return None;
    }

    let physical = event.code.to_string();
    let position_letter = (!letter)
        .then(|| physical.strip_prefix("Key"))
        .flatten()
        .filter(|s| matches!(s.as_bytes(), [b'A'..=b'Z']))
        .map(str::to_ascii_lowercase);
    let position_key = native_shortcut_key(event, logical, &physical);
    resolve(
        rules,
        &[
            logical,
            position_letter.as_deref().unwrap_or(logical),
            position_key,
        ],
        Modifiers {
            meta: event.modifiers.meta(),
            ctrl: event.modifiers.ctrl(),
            shift: event.modifiers.shift(),
            alt: event.modifiers.alt(),
        },
        mac,
        context,
    )
}

fn native_shortcut_key<'a>(event: &KeyboardEvent, logical: &'a str, code: &str) -> &'a str {
    let letter = matches!(logical.as_bytes(), [b'a'..=b'z']);
    let zoom_plus = logical == "+" && !event.modifiers.shift() && !event.modifiers.alt();
    if letter || zoom_plus && !code.starts_with("Digit") {
        logical
    } else {
        punctuation(event.code).unwrap_or(logical)
    }
}

/// Recorder used by the Keybindings editor, which records layout punctuation
/// except for Alt and US shifted glyphs at their own unshifted position.
pub fn record_input(event: &KeyboardEvent, mac: bool, layout_character: bool) -> Option<String> {
    if !event.state.is_down() || event.is_composing {
        return None;
    }
    let logical = event.key.to_string().to_lowercase();
    let logical = if logical == "esc" { "escape" } else { &logical };
    let native = native_shortcut_key(event, logical, &event.code.to_string());
    let recorded =
        if layout_character && !event.modifiers.alt() && logical.encode_utf16().count() == 1 {
            if event.modifiers.shift() && unshifted_us_key(logical) == Some(native) {
                native
            } else {
                logical
            }
        } else {
            native
        };
    if !supported_recorded_token(recorded) {
        return None;
    }
    let modifiers = event.modifiers;
    Some(
        Shortcut {
            key: recorded.to_owned(),
            modifiers: Modifiers {
                meta: !mac && modifiers.meta(),
                ctrl: mac && modifiers.ctrl(),
                shift: modifiers.shift(),
                alt: modifiers.alt(),
            },
            primary: if mac {
                modifiers.meta()
            } else {
                modifiers.ctrl()
            },
        }
        .input(),
    )
}

fn supported_recorded_token(token: &str) -> bool {
    matches!(
        token,
        "escape"
            | "arrowup"
            | "arrowdown"
            | "arrowleft"
            | "arrowright"
            | "enter"
            | "tab"
            | "backspace"
            | "delete"
            | "home"
            | "end"
            | "pageup"
            | "pagedown"
    ) || token.encode_utf16().count() == 1
        || token.strip_prefix('f').is_some_and(|digits| {
            matches!(digits.len(), 1 | 2) && digits.bytes().all(|digit| digit.is_ascii_digit())
        })
}

fn unshifted_us_key(value: &str) -> Option<&'static str> {
    Some(match value {
        "!" => "1",
        "@" => "2",
        "#" => "3",
        "$" => "4",
        "%" => "5",
        "^" => "6",
        "&" => "7",
        "*" => "8",
        "(" => "9",
        ")" => "0",
        "~" => "\x60",
        "_" => "-",
        "+" => "=",
        "{" => "[",
        "}" => "]",
        "|" => "\\",
        ":" => ";",
        "\"" => "'",
        "<" => ",",
        ">" => ".",
        "?" => "/",
        _ => return None,
    })
}

fn punctuation(code: Code) -> Option<&'static str> {
    Some(match code {
        Code::Backquote => "`",
        Code::Backslash => "\\",
        Code::BracketLeft => "[",
        Code::BracketRight => "]",
        Code::Comma => ",",
        Code::Digit0 => "0",
        Code::Digit1 => "1",
        Code::Digit2 => "2",
        Code::Digit3 => "3",
        Code::Digit4 => "4",
        Code::Digit5 => "5",
        Code::Digit6 => "6",
        Code::Digit7 => "7",
        Code::Digit8 => "8",
        Code::Digit9 => "9",
        Code::Equal => "=",
        Code::Minus => "-",
        Code::Period => ".",
        Code::Quote => "'",
        Code::Semicolon => ";",
        Code::Slash => "/",
        _ => return None,
    })
}

fn expected(rule: &Rule, mac: bool, context: &impl Fn(&str) -> bool) -> Modifiers {
    let shortcut = &rule.shortcut;
    let mut modifiers = shortcut.resolved_modifiers(mac);
    if context("composerRequiresModifier")
        && matches!(
            rule.command.as_str(),
            "composer.sendAlternate" | "composer.sendBackground"
        )
        && shortcut.key == "enter"
        && shortcut.primary
        && shortcut.modifiers == Modifiers::default()
    {
        modifiers.shift = true;
    }
    modifiers
}

/// Same test as the reference warning: different non-empty conditions don't
/// warn, even if they can overlap at runtime. "false" is always unassigned.
pub fn conflicts(
    left: &Shortcut,
    left_when: &str,
    right: &Shortcut,
    right_when: &str,
    mac: bool,
) -> bool {
    left_when != "false"
        && right_when != "false"
        && (left_when.is_empty() || right_when.is_empty() || left_when == right_when)
        && left.key == right.key
        && left.resolved_modifiers(mac) == right.resolved_modifiers(mac)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_options_include_unbound_contract_commands_without_fabricating_a_default() {
        let choices = command_options();
        assert!(choices.contains(&(
            "rightPanel.toggleMaximized",
            "Right Panel: Toggle Maximized"
        )));
        assert!(
            !catalog()
                .iter()
                .any(|row| row.command == "rightPanel.toggleMaximized")
        );
        assert!(choices.contains(&("composer.cycleHost", "Composer: Cycle Host")));
        assert!(choices.iter().any(|(id, _)| *id == "thread.jump.9"));
        let usage: Vec<_> = choices
            .iter()
            .filter(|(id, _)| id.starts_with("usage."))
            .map(|(id, _)| *id)
            .collect();
        assert_eq!(
            usage,
            [
                "usage.open",
                "usage.cost",
                "usage.tokens",
                "usage.limits",
                "usage.period.day",
                "usage.period.week",
                "usage.period.month",
                "usage.period.quarter",
            ]
        );
    }

    #[test]
    fn default_resolver_uses_source_order_not_settings_table_order() {
        use incular::core::NamedKey;
        let rules = defaults();
        assert_eq!(rules.len(), 88);
        assert_eq!(rules[0].command, "sidebar.toggle");
        assert_eq!(rules[63].command, "thread.jump.1");
        assert_eq!(rules.last().unwrap().command, "usage.period.quarter");
        let mut enter = KeyboardEvent::key_down(NamedKey::Enter, Code::Enter);
        enter.modifiers = NativeModifiers::CONTROL;
        let ctx = |condition: &str| {
            matches!(
                condition,
                "composerFocus" | "draftThreadRoute" | "turnRunning"
            )
        };
        assert_eq!(
            resolve_native(&rules, &enter, false, &ctx),
            Some("composer.sendBackground")
        );
    }

    #[test]
    fn native_key_input_respects_logical_letters_and_physical_punctuation() {
        use incular::core::KeyboardKey;
        let rule = |id, key| Rule::compile(id, key, None).unwrap();
        let rules = [
            rule("logical.a", "mod+a"),
            rule("physical.b", "mod+b"),
            rule("physical.bracket", "mod+["),
            rule("literal.plus", "mod++"),
            rule("physical.equal", "mod+="),
            rule("physical.digit", "mod+1"),
            rule("shifted.digit", "mod+shift+1"),
        ];
        let ctx = |_: &str| false;
        let press = |logical: &str, physical, modifiers| KeyboardEvent {
            modifiers,
            ..KeyboardEvent::key_down(KeyboardKey::Character(logical.into()), physical)
        };
        let ctrl = NativeModifiers::CONTROL;
        for (event, expected) in [
            (press("A", Code::KeyB, ctrl), "logical.a"),
            (press("β", Code::KeyB, ctrl), "physical.b"),
            (press("å", Code::BracketLeft, ctrl), "physical.bracket"),
            (press("+", Code::Equal, ctrl), "literal.plus"),
            (press("+", Code::NumpadAdd, ctrl), "literal.plus"),
            (press("+", Code::Digit1, ctrl), "physical.digit"),
            (
                press("!", Code::Digit1, ctrl | NativeModifiers::SHIFT),
                "shifted.digit",
            ),
        ] {
            assert_eq!(
                resolve_native(&rules, &event, false, &ctx),
                Some(expected),
                "{event:?}"
            );
        }
        let mut alt_gr = press("+", Code::Equal, ctrl | NativeModifiers::ALT_GRAPH);
        assert_eq!(resolve_native(&rules, &alt_gr, false, &ctx), None);
        alt_gr.key = KeyboardKey::Character("A".into());
        assert_eq!(
            resolve_native(&rules, &alt_gr, false, &ctx),
            Some("logical.a")
        );
        alt_gr.is_composing = true;
        assert_eq!(resolve_native(&rules, &alt_gr, false, &ctx), None);
    }

    #[test]
    fn recorder_round_trips_layout_punctuation_alt_and_platform_mod() {
        use incular::core::{KeyboardKey, NamedKey};

        let press = |logical: &str, code, modifiers| KeyboardEvent {
            modifiers,
            ..KeyboardEvent::key_down(KeyboardKey::Character(logical.into()), code)
        };
        let ctrl = NativeModifiers::CONTROL;
        let mac = NativeModifiers::META;
        let shift = NativeModifiers::SHIFT;
        let alt = NativeModifiers::ALT;
        for (event, is_mac, layout, expected) in [
            (
                press("K", Code::KeyK, mac | shift),
                true,
                false,
                "mod+shift+k",
            ),
            (
                press("K", Code::KeyK, ctrl | shift),
                false,
                false,
                "mod+shift+k",
            ),
            (
                press("@", Code::Digit2, mac | shift),
                true,
                false,
                "mod+shift+2",
            ),
            (
                press("@", Code::Digit2, mac | shift),
                true,
                true,
                "mod+shift+2",
            ),
            (
                press("@", Code::Quote, mac | shift),
                true,
                true,
                "mod+shift+@",
            ),
            (press("#", Code::Backslash, mac), true, true, "mod+#"),
            (press("'", Code::Backslash, shift), true, true, "shift+'"),
            (press("¡", Code::Digit1, alt), true, true, "alt+1"),
            (press("+", Code::NumpadAdd, ctrl), false, true, "mod++"),
        ] {
            let input = record_input(&event, is_mac, layout).unwrap();
            assert_eq!(input, expected);
            let rule = Rule::compile("fixture", &input, None).unwrap();
            assert_eq!(
                resolve_native(&[rule], &event, is_mac, &|_| false),
                Some("fixture")
            );
        }
        let alone = KeyboardEvent {
            modifiers: mac,
            ..KeyboardEvent::key_down(NamedKey::Meta, Code::MetaLeft)
        };
        assert_eq!(record_input(&alone, true, true), None);
        let cancel = KeyboardEvent::key_down(NamedKey::Escape, Code::Escape);
        assert_eq!(record_input(&cancel, true, true).as_deref(), Some("esc"));
        let composing = KeyboardEvent {
            is_composing: true,
            ..cancel
        };
        assert_eq!(record_input(&composing, true, true), None);
    }

    #[test]
    fn aliases_literal_plus_and_modifier_order_match_reference() {
        assert_eq!(
            Shortcut::parse(" Shift + Option + Control + Cmd + Mod + Esc ")
                .unwrap()
                .input(),
            "mod+meta+ctrl+alt+shift+esc"
        );
        assert_eq!(Shortcut::parse("mod++").unwrap().key, "+");
        assert_eq!(Shortcut::parse("+").unwrap().input(), "+");
        assert_eq!(Shortcut::parse("SPACE").unwrap().key, " ");
        for invalid in ["", "mod", "ctrl+shift", "mod++X", "mod+x+y"] {
            assert!(Shortcut::parse(invalid).is_none(), "{invalid}");
        }
        assert!(Shortcut::parse(&"x".repeat(MAX_KEY_LENGTH + 1)).is_none());
    }

    #[test]
    fn conditions_honor_precedence_negation_literals_and_unknown_names() {
        let ctx = |key: &str| key == "preview.focus-active";
        assert!(
            When::parse("true || false && _missing")
                .unwrap()
                .matches(&ctx)
        );
        assert!(
            !When::parse("(true || false) && _missing")
                .unwrap()
                .matches(&ctx)
        );
        assert!(
            When::parse("!(terminalFocus || !preview.focus-active)")
                .unwrap()
                .matches(&ctx)
        );
        assert!(!When::parse("False").unwrap().matches(&ctx));
        for invalid in ["", "a & b", "a ||", "(a", "a b", "7active", "a || )", "x#"] {
            assert!(When::parse(invalid).is_none(), "{invalid}");
        }
        assert!(When::parse(&format!("{}x", "!".repeat(64))).is_some());
        assert!(When::parse(&format!("{}x", "!".repeat(65))).is_none());
        assert!(When::parse(&format!("{}x{}", "(".repeat(64), ")".repeat(64))).is_some());
        assert!(When::parse(&format!("{}x{}", "(".repeat(65), ")".repeat(65))).is_none());
        assert!(Rule::compile("chat.new", "mod+n", Some("")).is_none());
    }

    #[test]
    fn later_matching_custom_rule_wins_and_overrides_every_default_alias() {
        let rule = |command, key, when| Rule::compile(command, key, when).unwrap();
        let defaults = [
            rule("chat.new", "mod+n", Some("!terminalFocus")),
            rule("chat.new", "mod+shift+o", Some("!terminalFocus")),
            rule("terminal.new", "mod+n", Some("terminalFocus")),
        ];
        let custom = [
            rule("chat.new", "mod+t", None),
            rule("preview.new", "ctrl+t", Some("previewFocus")),
        ];
        let rules = merge(&defaults, &custom);
        let ctrl = Modifiers {
            ctrl: true,
            ..Modifiers::default()
        };
        assert_eq!(rules.len(), 3);
        assert_eq!(
            resolve(&rules, &["t"], ctrl, false, &|_| false),
            Some("chat.new")
        );
        assert_eq!(resolve(&rules, &["n"], ctrl, false, &|_| false), None);
        assert_eq!(
            resolve(&rules, &["t"], ctrl, false, &|name| name == "previewFocus"),
            Some("preview.new")
        );
        assert_eq!(
            resolve(&rules, &["n"], ctrl, false, &|name| name == "terminalFocus"),
            Some("terminal.new")
        );
        let unassigned = merge(&defaults, &[rule("chat.new", "mod+n", Some("false"))]);
        assert_eq!(resolve(&unassigned, &["n"], ctrl, false, &|_| false), None);
        assert_eq!(
            merge(&defaults, &vec![custom[0].clone(); MAX_RULES]).len(),
            MAX_RULES
        );
    }

    #[test]
    fn conflict_warnings_resolve_primary_modifiers_but_not_distinct_conditions() {
        let primary = Shortcut::parse("mod+k").unwrap();
        let ctrl = Shortcut::parse("ctrl+k").unwrap();
        let meta = Shortcut::parse("cmd+k").unwrap();
        assert!(conflicts(&primary, "previewFocus", &ctrl, "", false));
        assert!(!conflicts(&primary, "previewFocus", &ctrl, "", true));
        assert!(conflicts(
            &primary,
            "previewFocus",
            &meta,
            "previewFocus",
            true
        ));
        assert!(!conflicts(
            &primary,
            "previewFocus",
            &meta,
            "isDesktop",
            true
        ));
        assert!(!conflicts(&primary, "false", &meta, "", true));
    }

    #[test]
    fn composer_preference_resolves_implicit_shift_without_rewriting_saved_key() {
        let rule = Rule::compile(
            "composer.sendBackground",
            "mod+enter",
            Some("draftThreadRoute"),
        )
        .unwrap();
        let base = Modifiers {
            meta: true,
            ..Modifiers::default()
        };
        let shift = Modifiers {
            shift: true,
            ..base
        };
        let ctx = |key: &str| matches!(key, "composerRequiresModifier" | "draftThreadRoute");
        assert_eq!(
            resolve(std::slice::from_ref(&rule), &["enter"], base, true, &ctx),
            None
        );
        assert_eq!(
            resolve(std::slice::from_ref(&rule), &["enter"], shift, true, &ctx),
            Some("composer.sendBackground")
        );
        assert_eq!(rule.shortcut.input(), "mod+enter");
    }
}
