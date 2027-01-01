//! Join the exact baseline tree, index and untracked listing. A missing
//! baseline or index entry does not imply the working path was deleted.
use crate::review_index::WorktreeInventory;
use std::collections::BTreeMap;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TreeEntry {
    pub mode: u32,
    pub oid: String,
    pub path: Vec<u8>,
}

pub fn parse_tree(raw: &[u8]) -> Option<Vec<TreeEntry>> {
    if raw.is_empty() {
        return Some(Vec::new());
    }
    let raw = raw.strip_suffix(b"\0")?;
    let mut entries = Vec::new();
    for record in raw.split(|byte| *byte == 0) {
        let i = record.iter().position(|byte| *byte == b'\t')?;
        let path = &record[i + 1..];
        if path
            .split(|byte| *byte == b'/')
            .any(|part| matches!(part, b"" | b"." | b"..") || part.eq_ignore_ascii_case(b".git"))
        {
            return None;
        }
        let mut header = record[..i].split(|byte| *byte == b' ');
        let (mode, object_type) = match header.next()? {
            b"100644" => (0o100644, b"blob".as_slice()),
            b"100755" => (0o100755, b"blob".as_slice()),
            b"120000" => (0o120000, b"blob".as_slice()),
            b"160000" => (0o160000, b"commit".as_slice()),
            _ => return None,
        };
        if header.next()? != object_type {
            return None;
        }
        let oid = std::str::from_utf8(header.next()?).ok()?;
        if !matches!(oid.len(), 40 | 64)
            || !oid.bytes().all(|byte| byte.is_ascii_hexdigit())
            || header.next().is_some()
        {
            return None;
        }
        entries.push(TreeEntry {
            path: path.to_vec(),
            mode,
            oid: oid.to_ascii_lowercase(),
        });
    }
    Some(entries)
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Candidate {
    pub baseline: Option<TreeEntry>,
    pub indexed_mode: Option<u32>,
    /// A set of 1..=3 Git stage numbers. Never choose a side implicitly.
    pub conflict_stages: u8,
    pub untracked: bool,
    pub nested_repository: bool,
}

pub fn review_candidates(
    tree: Vec<TreeEntry>,
    inventory: WorktreeInventory,
) -> Option<BTreeMap<Vec<u8>, Candidate>> {
    let mut result = BTreeMap::<Vec<u8>, Candidate>::new();
    for entry in tree {
        if result
            .entry(entry.path.clone())
            .or_default()
            .baseline
            .replace(entry)
            .is_some()
        {
            return None;
        }
    }
    for entry in inventory.index {
        let row = result.entry(entry.path).or_default();
        if entry.stage == 0 {
            if row.indexed_mode.replace(entry.mode).is_some() || row.conflict_stages != 0 {
                return None;
            }
        } else {
            let bit = 1u8.checked_shl(u32::from(entry.stage))?;
            if entry.stage > 3 || row.indexed_mode.is_some() || row.conflict_stages & bit != 0 {
                return None;
            }
            row.conflict_stages |= bit;
        }
    }
    for path in inventory.untracked {
        let nested = path.ends_with(b"/");
        let row = result
            .entry(if nested {
                path[..path.len() - 1].to_vec()
            } else {
                path
            })
            .or_default();
        if row.untracked || row.indexed_mode.is_some() || row.conflict_stages != 0 {
            return None;
        }
        row.untracked = true;
        row.nested_repository = nested;
    }
    Some(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::review_index::IndexEntry;

    #[test]
    fn union_keeps_removed_base_path_conflicted_path_and_untracked_nested_repository() {
        let oid = "a".repeat(40);
        let tree = parse_tree(format!("100644 blob {oid}\tbase-only\0").as_bytes()).unwrap();
        let inventory = WorktreeInventory {
            index: [1, 3]
                .into_iter()
                .map(|stage| IndexEntry {
                    mode: 0o100644,
                    oid: oid.clone(),
                    stage,
                    path: b"conflict".to_vec(),
                })
                .collect(),
            untracked: vec![b"nested/".to_vec(), b"untracked".to_vec()],
        };
        let result = review_candidates(tree, inventory).unwrap();
        assert!(result[b"base-only".as_slice()].baseline.is_some());
        assert_eq!(result[b"conflict".as_slice()].conflict_stages, 0b1010);
        assert!(result[b"nested".as_slice()].nested_repository);
        assert!(result[b"untracked".as_slice()].untracked);
    }
}
