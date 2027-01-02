//! File names as Git and diff programs write them.

/// A name in quotes at the start of `input`, and how many bytes it took.
/// Escaped bytes come back as they were, whatever text they make.
pub fn quoted_name(input: &[u8]) -> Option<(Vec<u8>, usize)> {
    let mut name = Vec::new();
    let mut at = 1;
    if input.first() != Some(&b'"') {
        return None;
    }
    loop {
        match *input.get(at)? {
            b'"' => return Some((name, at + 1)),
            b'\\' => {
                let (byte, length) = match *input.get(at + 1)? {
                    b'a' => (0x07, 2),
                    b'b' => (0x08, 2),
                    b't' => (b'\t', 2),
                    b'n' => (b'\n', 2),
                    b'v' => (0x0b, 2),
                    b'f' => (0x0c, 2),
                    b'r' => (b'\r', 2),
                    byte @ (b'"' | b'\\') => (byte, 2),
                    _ => (octal(input.get(at + 1..at + 4)?)?, 4),
                };
                name.push(byte);
                at += length;
            }
            byte => {
                name.push(byte);
                at += 1;
            }
        }
    }
}

/// Three digits that fit in a byte, or nothing.
fn octal(digits: &[u8]) -> Option<u8> {
    let digit = |index: usize| digits[index].checked_sub(b'0').filter(|digit| *digit < 8);
    let (first, second, third) = (digit(0)?, digit(1)?, digit(2)?);
    (first < 4).then(|| first * 64 + second * 8 + third)
}

fn trim(bytes: &[u8]) -> &[u8] {
    bytes.trim_ascii()
}

/// A name with quotes undone, and without Git's `a/` or `b/` if asked.
pub(crate) fn decode(raw: &[u8], strip_prefix: bool) -> Vec<u8> {
    let raw = trim(raw);
    let name = quoted_name(raw).map_or_else(|| raw.to_vec(), |(name, _)| name);
    let stripped = name
        .strip_prefix(b"a/")
        .or_else(|| name.strip_prefix(b"b/"))
        .filter(|_| strip_prefix);
    stripped.map(<[u8]>::to_vec).unwrap_or(name)
}

/// Both names of a `diff --git` line. Git puts no quotes around spaces, so a
/// name that holds ` b/` can only be told apart when both are the same.
pub(crate) fn git_header(line: &[u8]) -> Option<(Vec<u8>, Vec<u8>)> {
    let names = trim(line.strip_prefix(b"diff --git ")?);
    let middle = names.len() / 2;
    if names.len() % 2 == 1
        && names[middle] == b' '
        && names.starts_with(b"a/")
        && names[middle + 1..].starts_with(b"b/")
        && names[2..middle] == names[middle + 3..]
    {
        let name = names[2..middle].to_vec();
        return Some((name.clone(), name));
    }
    let split = if names.starts_with(b"\"a/") {
        quoted_name(names)?.1
    } else if names.starts_with(b"a/") {
        let after = |token: &[u8]| {
            names
                .windows(token.len())
                .skip(3)
                .position(|window| window == token)
                .map(|at| at + 3)
        };
        match (after(b" b/"), after(b" \"b/")) {
            (Some(plain), Some(quoted)) => plain.min(quoted),
            (plain, quoted) => plain.or(quoted)?,
        }
    } else {
        return None;
    };
    let (old, new) = names.split_at(split);
    let new = new.strip_prefix(b" ")?;
    (new.starts_with(b"b/") || new.starts_with(b"\"b/"))
        .then(|| (decode(old, true), decode(new, true)))
}

/// The name on a `---` or `+++` line, up to a tab that starts a time stamp.
pub(crate) fn marker_name<'a>(line: &'a [u8], marker: &[u8]) -> Option<&'a [u8]> {
    let rest = line.strip_prefix(marker)?;
    let name = rest.trim_ascii_start();
    (name.len() < rest.len()).then(|| {
        let end = name.iter().position(|byte| matches!(byte, b'\t' | b'\r'));
        &name[..end.unwrap_or(name.len())]
    })
}
