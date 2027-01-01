//! The bounded query contract of pinned T3 Code's pull-request list.
use regex::Regex;
use std::sync::LazyLock;

static TOKENS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?:[^\s"]|"[^"]*")+"#).unwrap());
static LIST: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?:[^,"]|"[^"]*")+"#).unwrap());
static QUALIFIER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(-?)([A-Za-z][A-Za-z0-9_-]*):(.*)$").unwrap());

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Draft {
    Only,
    Hide,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Review {
    Approved,
    ChangesRequested,
    Required,
    None,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Checks {
    Passing,
    Failing,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Filters {
    pub labels: Vec<Vec<String>>,
    pub excluded_labels: Vec<String>,
    pub author: Option<String>,
    pub draft: Option<Draft>,
    pub review: Option<Review>,
    pub checks: Option<Checks>,
}

#[derive(Debug, Default, Eq, PartialEq)]
pub struct Query {
    pub text: String,
    pub filters: Filters,
}

pub fn bound(raw: &str, limit: usize) -> &str {
    let mut units = 0;
    for (i, ch) in raw.char_indices() {
        units += ch.len_utf16();
        if units > limit {
            return &raw[..i];
        }
    }
    raw
}

fn author_key(login: &str) -> String {
    let lower = login.to_lowercase();
    if lower == "@me" { "me".into() } else { lower }
}

pub fn parse(raw: &str) -> Query {
    let mut filters = Filters::default();
    let mut text = Vec::new();
    let mut conflict = false;
    for token in TOKENS.find_iter(raw).map(|item| item.as_str()) {
        let Some(match_) = QUALIFIER.captures(token) else {
            text.push(token);
            continue;
        };
        let negated = &match_[1] == "-";
        let key = &match_[2];
        let value = match_[3].replace('"', "");
        let value = value.trim();
        if value.is_empty() {
            text.push(token);
            continue;
        }
        let lower = value.to_ascii_lowercase();
        match key.to_ascii_lowercase().as_str() {
            "author" if !negated => {
                let name = bound(value, 200).trim();
                if let Some(previous) = &filters.author {
                    conflict |= author_key(previous) != author_key(name);
                } else {
                    filters.author = Some(name.to_owned());
                }
            }
            "draft" if matches!(lower.as_str(), "true" | "false") => {
                filters.draft = Some(if (lower == "true") != negated {
                    Draft::Only
                } else {
                    Draft::Hide
                });
            }
            "review" if !negated => {
                let outcome = match lower.as_str() {
                    "approved" => Review::Approved,
                    "changes_requested" | "changes-requested" => Review::ChangesRequested,
                    "required" | "review-required" => Review::Required,
                    "none" => Review::None,
                    _ => {
                        text.push(token);
                        continue;
                    }
                };
                filters.review = Some(outcome);
            }
            "status" | "checks" if !negated => {
                let status = match lower.as_str() {
                    "success" | "passing" => Checks::Passing,
                    "failure" | "failing" => Checks::Failing,
                    _ => {
                        text.push(token);
                        continue;
                    }
                };
                filters.checks = Some(status);
            }
            "is" | "archived" | "state" | "repo" | "org" | "user" | "sort" => {}
            "author" | "draft" | "review" | "status" | "checks" => text.push(token),
            _ if key.eq_ignore_ascii_case("label") || !value.starts_with('/') => {
                let group: Vec<_> = LIST
                    .find_iter(&match_[3])
                    .map(|part| part.as_str().replace('"', ""))
                    .filter_map(|item| {
                        let name = item.trim();
                        if name.is_empty() {
                            return None;
                        }
                        let name = if key.eq_ignore_ascii_case("label") || name.contains(':') {
                            name.to_owned()
                        } else {
                            format!("{key}:{name}")
                        };
                        Some(bound(&name, 200).trim().to_owned())
                    })
                    .take(10)
                    .collect();
                if group.is_empty() {
                    text.push(token);
                } else if negated {
                    filters.excluded_labels.extend(group);
                } else {
                    filters.labels.push(group);
                }
            }
            _ => text.push(token),
        }
    }
    if conflict {
        filters.author = None;
    }
    filters.labels.truncate(10);
    filters.excluded_labels.truncate(10);
    Query {
        text: bound(&text.join(" "), 200).trim().to_owned(),
        filters,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_or_groups_exclusions_and_reference_search_filters() {
        let q = parse(
            r#"render label:"needs triage",bug -label:stale Area:gui draft:false review:required status:success repo:foreign/project is:open"#,
        );
        assert_eq!(q.text, "render");
        assert_eq!(
            q.filters.labels,
            [vec!["needs triage", "bug"], vec!["Area:gui"]]
        );
        assert_eq!(q.filters.excluded_labels, ["stale"]);
        assert_eq!(q.filters.draft, Some(Draft::Hide));
        assert_eq!(q.filters.review, Some(Review::Required));
        assert_eq!(q.filters.checks, Some(Checks::Passing));
    }

    #[test]
    fn conflicting_authors_and_astral_bound_match_the_client_contract() {
        assert_eq!(
            parse("author:me author:@ME").filters.author.as_deref(),
            Some("me")
        );
        assert_eq!(parse("author:one author:two").filters.author, None);
        assert_eq!(
            bound(&format!("{}🦀suffix", "a".repeat(199)), 200),
            "a".repeat(199)
        );
    }
}
