//! Source-first operations of the T3 Keybindings When builder.
//! The raw text and its last valid tree are distinct, including during errors.
use crate::keybindings::{When, defaults};
use std::collections::BTreeSet;

const CORE: &[&str] = &[
    "terminalFocus",
    "terminalOpen",
    "previewOpen",
    "isWeb",
    "isDesktop",
    "true",
    "false",
];

fn collect(node: &When, names: &mut BTreeSet<String>) {
    match node {
        When::Name(name) => {
            names.insert(name.clone());
        }
        When::Not(inner) => collect(inner, names),
        When::And(left, right) | When::Or(left, right) => {
            collect(left, names);
            collect(right, names);
        }
    }
}

pub fn variable_options() -> Vec<String> {
    let mut extra = BTreeSet::new();
    for rule in defaults() {
        if let Some(node) = &rule.when {
            collect(node, &mut extra);
        }
    }
    for core in CORE {
        extra.remove(*core);
    }
    let mut extra: Vec<_> = extra.into_iter().collect();
    extra.sort_by_cached_key(|name| name.to_ascii_lowercase());
    CORE.iter().map(|s| (*s).to_owned()).chain(extra).collect()
}

fn default_condition() -> When {
    When::Name(CORE[0].to_owned())
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Operator {
    And,
    Or,
}

impl Operator {
    fn opposite(self) -> Self {
        match self {
            Self::And => Self::Or,
            Self::Or => Self::And,
        }
    }

    fn join(self, left: When, right: When) -> When {
        match self {
            Self::And => When::And(Box::new(left), Box::new(right)),
            Self::Or => When::Or(Box::new(left), Box::new(right)),
        }
    }

    fn default_group(self) -> When {
        self.join(
            default_condition(),
            When::Not(Box::new(default_condition())),
        )
    }

    fn children(self, node: When, output: &mut Vec<When>) {
        match (self, node) {
            (Self::And, When::And(left, right)) | (Self::Or, When::Or(left, right)) => {
                self.children(*left, output);
                self.children(*right, output);
            }
            (_, node) => output.push(node),
        }
    }

    fn collect(self, children: Vec<When>) -> Option<When> {
        children
            .into_iter()
            .reduce(|left, right| self.join(left, right))
    }
}

fn operator(node: &When) -> Option<Operator> {
    match node {
        When::And(..) => Some(Operator::And),
        When::Or(..) => Some(Operator::Or),
        _ => None,
    }
}

pub fn visible_group(node: &When) -> Option<(Operator, Vec<&When>)> {
    fn flatten<'a>(node: &'a When, mode: Operator, target: &mut Vec<&'a When>) {
        match (mode, node) {
            (Operator::And, When::And(left, right)) | (Operator::Or, When::Or(left, right)) => {
                flatten(left, mode, target);
                flatten(right, mode, target);
            }
            (_, node) => target.push(node),
        }
    }
    let operator = operator(node)?;
    let mut result = Vec::new();
    flatten(node, operator, &mut result);
    Some((operator, result))
}

pub fn visible_leaf(node: &When) -> Option<(&str, bool)> {
    condition(node)
}

fn condition(node: &When) -> Option<(&str, bool)> {
    match node {
        When::Name(name) => Some((name, false)),
        When::Not(inner) => match inner.as_ref() {
            When::Name(name) => Some((name, true)),
            _ => None,
        },
        _ => None,
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Change {
    Remove,
    ChangeName(String),
    Negate(bool),
    SetOperator(Operator),
    AddCondition,
    AddGroup,
}

fn apply(node: When, path: &[usize], change: &Change) -> Option<Option<When>> {
    if let Some((&index, tail)) = path.split_first() {
        if let Some(operator) = operator(&node) {
            let mut clauses = Vec::new();
            operator.children(node, &mut clauses);
            if index >= clauses.len() {
                return None;
            }
            match apply(clauses[index].clone(), tail, change)? {
                Some(edit) => clauses[index] = edit,
                None => {
                    clauses.remove(index);
                }
            }
            return Some(Some(
                operator.collect(clauses).unwrap_or_else(default_condition),
            ));
        }
        if let When::Not(inner) = node
            && index == 0
            && !matches!(*inner, When::Name(_))
        {
            return Some(apply(*inner, tail, change)?.map(|edit| When::Not(Box::new(edit))));
        }
        return None;
    }
    if *change == Change::Remove {
        return Some(None);
    }
    if let Some((name, negated)) = condition(&node) {
        let (name, negated) = match change {
            Change::ChangeName(next) if matches!(When::parse(next), Some(When::Name(ref parsed)) if parsed == next) => {
                (next.as_str(), negated)
            }
            Change::Negate(next) => (name, *next),
            _ => return None,
        };
        let leaf = When::Name(name.to_owned());
        return Some(Some(if negated {
            When::Not(Box::new(leaf))
        } else {
            leaf
        }));
    }
    if let Some(old) = operator(&node) {
        let mut clauses = Vec::new();
        old.children(node, &mut clauses);
        let next = match change {
            Change::SetOperator(next) => *next,
            Change::AddCondition => {
                clauses.push(default_condition());
                old
            }
            Change::AddGroup => {
                clauses.push(old.opposite().default_group());
                old
            }
            _ => return None,
        };
        return Some(next.collect(clauses));
    }
    if let (When::Not(inner), Change::Negate(value)) = (node, change) {
        return Some(Some(if *value { When::Not(inner) } else { *inner }));
    }
    None
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ConditionBuilder {
    raw: String,
    ast: Option<When>,
    valid: bool,
}

impl ConditionBuilder {
    pub fn new(ast: Option<When>) -> Self {
        let raw = ast.as_ref().map(When::input_expression).unwrap_or_default();
        Self {
            raw,
            ast,
            valid: true,
        }
    }

    pub fn source(&self) -> &str {
        &self.raw
    }

    pub fn value(&self) -> Option<&When> {
        self.ast.as_ref()
    }

    pub fn is_valid(&self) -> bool {
        self.valid
    }

    pub fn set_source(&mut self, raw: String) {
        let expression = raw.trim();
        if expression.is_empty() {
            self.ast = None;
            self.valid = true;
        } else if let Some(ast) = When::parse(expression) {
            self.ast = Some(ast);
            self.valid = true;
        } else {
            self.valid = false;
        }
        self.raw = raw;
    }

    pub fn unknown_names(&self) -> Vec<String> {
        let mut names = BTreeSet::new();
        if self.valid
            && let Some(ast) = &self.ast
        {
            collect(ast, &mut names);
        }
        let known = variable_options();
        names
            .into_iter()
            .filter(|name| !known.contains(name))
            .collect()
    }

    /// Root toolbar Add appends via AND, even if the old root is an OR group.
    pub fn append_at_root(&mut self, group: bool) -> bool {
        let append = if group {
            Operator::Or.default_group()
        } else {
            default_condition()
        };
        let next = match self.ast.clone() {
            Some(left) => Operator::And.join(left, append),
            None => append,
        };
        self.commit(Some(next))
    }

    /// A child address uses the visually flattened operator group order. The
    /// owned edit snapshot keeps identical sibling clauses distinct by index.
    pub fn edit(&mut self, path: &[usize], change: Change) -> bool {
        let Some(next) = self.ast.clone().and_then(|node| apply(node, path, &change)) else {
            return false;
        };
        self.commit(next)
    }

    fn commit(&mut self, next: Option<When>) -> bool {
        if !self.valid {
            return false;
        }
        let next = Self::new(next);
        // Preserve the same grammar and size bounds as typed input.
        if !next.raw.is_empty() && When::parse(&next.raw).is_none() {
            return false;
        }
        *self = next;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typing_an_error_keeps_the_last_valid_tree_and_blocks_visual_edits() {
        let mut builder = ConditionBuilder::new(When::parse("isDesktop && !terminalFocus"));
        builder.set_source("isDesktop &&".into());
        assert!(!builder.is_valid());
        assert_eq!(builder.source(), "isDesktop &&");
        assert_eq!(
            builder.value(),
            When::parse("isDesktop && !terminalFocus").as_ref()
        );
        assert!(!builder.append_at_root(true));
        assert!(!builder.edit(&[], Change::Remove));
        builder.set_source("  isDesktop && unknownExtension  ".into());
        assert!(builder.is_valid());
        assert_eq!(builder.unknown_names(), ["unknownExtension"]);
        assert_eq!(builder.source(), "  isDesktop && unknownExtension  ");
        assert!(builder.edit(&[1], Change::ChangeName("previewOpen".into())));
        assert_eq!(builder.source(), "isDesktop && previewOpen");
        assert!(builder.unknown_names().is_empty());
    }

    #[test]
    fn root_group_and_nested_changes_follow_visual_flattening_without_losing_duplicates() {
        let mut builder = ConditionBuilder::new(None);
        assert!(builder.append_at_root(true));
        assert_eq!(builder.source(), "terminalFocus || !terminalFocus");
        assert!(builder.append_at_root(false));
        assert_eq!(
            builder.source(),
            "(terminalFocus || !terminalFocus) && terminalFocus"
        );
        assert!(builder.edit(&[0], Change::SetOperator(Operator::And)));
        assert!(builder.edit(&[1], Change::ChangeName("isWeb".into())));
        assert_eq!(
            builder.source(),
            "(terminalFocus && !isWeb) && terminalFocus"
        );
        assert!(builder.edit(&[0], Change::Remove));
        assert_eq!(builder.source(), "!isWeb && terminalFocus");
        assert!(builder.edit(&[], Change::AddGroup));
        assert_eq!(
            builder.source(),
            "(!isWeb && terminalFocus) && (terminalFocus || !terminalFocus)"
        );
        assert!(builder.edit(&[], Change::Remove));
        assert_eq!(builder.source(), "");
        assert!(builder.value().is_none());
    }
}
