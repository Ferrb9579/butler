//! GitHub.com-only, repository-scoped read requests and validated list receipts.
//! The decoder produces data; it does not follow links or run commands.
use serde_json::{Value, json};
use std::collections::BTreeSet;

const MAX_BYTES: usize = 1_048_576;
const MAX_ROWS: usize = 100;
const PAGE_QUERY: &str = r#"
query ButlerPullRequests($owner:String!,$name:String!,$first:Int!,$after:String) {
  viewer { login }
  repository(owner:$owner,name:$name) {
    nameWithOwner
    pullRequests(states:[OPEN],first:$first,after:$after,orderBy:{field:CREATED_AT,direction:DESC}) {
      pageInfo { hasNextPage endCursor }
      nodes {
        number title url state isDraft headRefName baseRefName updatedAt
        repository { nameWithOwner }
        author { login }
        labels(first:20) { nodes { name } }
      }
    }
  }
}
"#;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Repository {
    owner: String,
    name: String,
}

impl Repository {
    pub fn new(owner: &str, name: &str) -> Option<Self> {
        let valid = |text: &str, max, extra: &[u8]| {
            !text.is_empty()
                && !matches!(text, "." | "..")
                && text.len() <= max
                && text
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || extra.contains(&byte))
        };
        if !valid(owner, 39, b"-") || !valid(name, 100, b"._-") {
            return None;
        }
        Some(Self {
            owner: owner.into(),
            name: name.into(),
        })
    }

    pub fn from_remote(remote: &str) -> Option<Self> {
        let rest = remote
            .strip_prefix("https://github.com/")
            .or_else(|| remote.strip_prefix("git@github.com:"))
            .or_else(|| remote.strip_prefix("ssh://git@github.com/"))?;
        let (owner, name) = rest.split_once('/')?;
        Self::new(owner, name.strip_suffix(".git").unwrap_or(name))
    }

    pub fn owner(&self) -> &str {
        &self.owner
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn slug(&self) -> String {
        format!("{}/{}", self.owner, self.name)
    }

    pub fn list_request(&self, rows: usize, after: Option<&str>) -> Value {
        json!({"query":PAGE_QUERY,"variables":{"owner":self.owner,"name":self.name,
            "first":rows.clamp(1,MAX_ROWS),"after":after.filter(|s| !s.is_empty() && s.len() <= 512)}})
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    TooLarge,
    Invalid,
    RepositoryUnavailable,
    WrongRepository,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Entry {
    pub number: u64,
    pub title: String,
    pub author: Option<String>,
    pub base: Option<String>,
    pub head: String,
    pub labels: Vec<String>,
    pub draft: bool,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Page {
    pub viewer: Option<String>,
    pub entries: Vec<Entry>,
    pub next: Option<String>,
    pub skipped: usize,
}

fn field(row: &Value, key: &str, limit: usize) -> Option<String> {
    let raw = row.get(key)?.as_str()?.trim();
    (!raw.is_empty() && raw.len() <= limit).then(|| raw.to_owned())
}

pub fn decode(bytes: &[u8], repository: &Repository) -> Result<Page, Error> {
    use Error::*;
    if bytes.len() > MAX_BYTES {
        return Err(TooLarge);
    }
    let raw: Value = serde_json::from_slice(bytes).map_err(|_| Invalid)?;
    let repo = raw
        .pointer("/data/repository")
        .filter(|v| !v.is_null())
        .ok_or(RepositoryUnavailable)?;
    let slug = repository.slug();
    let exact = |candidate: &Value| {
        field(candidate, "nameWithOwner", 141).is_some_and(|name| name.eq_ignore_ascii_case(&slug))
    };
    if !exact(repo) {
        return Err(WrongRepository);
    }
    let listing = repo.get("pullRequests").ok_or(Invalid)?;
    let nodes = listing
        .get("nodes")
        .and_then(Value::as_array)
        .ok_or(Invalid)?;
    if nodes.len() > MAX_ROWS {
        return Err(Invalid);
    }
    let info = listing.get("pageInfo").ok_or(Invalid)?;
    let next = match info.get("hasNextPage").and_then(Value::as_bool) {
        Some(false) => None,
        Some(true) => Some(field(info, "endCursor", 512).ok_or(Invalid)?),
        None => return Err(Invalid),
    };
    let viewer = raw
        .pointer("/data/viewer")
        .and_then(|viewer| field(viewer, "login", 200));
    let mut seen = BTreeSet::new();
    let mut entries = Vec::new();
    for node in nodes {
        let row = || -> Option<Entry> {
            let n = node
                .get("number")?
                .as_u64()
                .filter(|n| (1..=i32::MAX as u64).contains(n))?;
            let url = format!("https://github.com/{slug}/pull/{n}");
            if !node.get("repository").is_some_and(exact)
                || !field(node, "url", 4096)?.eq_ignore_ascii_case(&url)
                || node.get("state")?.as_str()? != "OPEN"
            {
                return None;
            }
            Some(Entry {
                number: n,
                title: field(node, "title", 1024)?,
                head: field(node, "headRefName", 1024)?,
                author: node
                    .get("author")
                    .and_then(|actor| field(actor, "login", 200)),
                base: field(node, "baseRefName", 1024),
                labels: node
                    .pointer("/labels/nodes")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .take(20)
                    .filter_map(|label| field(label, "name", 200))
                    .collect(),
                draft: node.get("isDraft")?.as_bool()?,
            })
        };
        if let Some(row) = row()
            && seen.insert(row.number)
        {
            entries.push(row);
        }
    }
    Ok(Page {
        skipped: nodes.len() - entries.len(),
        entries,
        viewer,
        next,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn data() -> Value {
        let row = |name, url| {
            json!({"number":3,"title":"One review","headRefName":"feature",
            "state":"OPEN","isDraft":false,"url":url,"repository":{"nameWithOwner":name}})
        };
        json!({"data":{"repository":{"nameWithOwner":"Owner/Demo","pullRequests":{
            "pageInfo":{"hasNextPage":true,"endCursor":"cursor"},
            "nodes":[row("Owner/Demo","https://github.com/Owner/Demo/pull/3"),
                row("Owner/Demo","https://github.com/Owner/Demo/pull/3"),
                row("Other/Demo","https://github.com/Other/Demo/pull/3")]
        }}}})
    }

    #[test]
    fn exact_repo_read_never_admits_wrong_links_or_duplicates() {
        let r = Repository::from_remote("git@github.com:Owner/Demo.git").unwrap();
        assert!(Repository::from_remote("https://github.com.evil/Owner/Demo").is_none());
        let page = decode(&serde_json::to_vec(&data()).unwrap(), &r).unwrap();
        assert_eq!(page.entries.len(), 1);
        assert_eq!(page.skipped, 2);
        assert_eq!(page.next.as_deref(), Some("cursor"));
        let request = r.list_request(200, Some("cursor"));
        assert_eq!(
            request["variables"],
            json!({"owner":"Owner","name":"Demo","first":100,"after":"cursor"})
        );
    }

    #[test]
    fn identity_and_required_cursor_errors_remain_distinct() {
        let r = Repository::new("Owner", "Demo").unwrap();
        let mut response = data();
        response["data"]["repository"]["nameWithOwner"] = json!("Wrong/Demo");
        assert_eq!(
            decode(&serde_json::to_vec(&response).unwrap(), &r),
            Err(Error::WrongRepository)
        );
        response["data"]["repository"]["nameWithOwner"] = json!("owner/demo");
        response["data"]["repository"]["pullRequests"]["pageInfo"]["endCursor"] = Value::Null;
        assert_eq!(
            decode(&serde_json::to_vec(&response).unwrap(), &r),
            Err(Error::Invalid)
        );
    }
}
