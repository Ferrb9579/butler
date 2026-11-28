// Pinned T3 Code: packages/shared/src/path.ts:177-210.
// Decode copied path syntax as text. Never execute or expand it as a shell command.

pub fn resolve_pasted_folder_query(previous: &str, next: &str) -> String {
    let extends_text = next.starts_with(previous);
    let one_code_unit = || next[previous.len()..].encode_utf16().take(2).count() == 1;
    if (extends_text && one_code_unit()) || previous.starts_with(next) {
        return next.to_owned();
    }

    let trimmed = next.trim_end();
    for (index, quote) in trimmed
        .char_indices()
        .filter(|(_, c)| matches!(c, '\'' | '"'))
    {
        if !previous.starts_with(trimmed[..index].trim_end()) {
            break;
        }
        let Some(quoted) = trimmed[index + 1..].strip_suffix(quote) else {
            continue;
        };
        let decoded = if quote == '\'' {
            let decoded = quoted.replace("'\\''", "'");
            // Only the copied shell-apostrophe form may appear inside.
            if quoted.replace("'\\''", "").contains('\'') {
                continue;
            }
            decoded
        } else if !quoted.contains('"') {
            quoted.to_owned()
        } else {
            continue;
        };
        if is_pasted_folder_path(&decoded) {
            return decoded;
        }
    }

    let tail = if extends_text && previous.ends_with(['/', '\\']) {
        &next[previous.len()..]
    } else {
        next
    };
    if !is_pasted_folder_path(tail) {
        return next.to_owned();
    }
    if is_windows_absolute(tail) {
        return tail.to_owned();
    }
    let mut result = String::with_capacity(tail.len());
    let mut chars = tail.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\\'
            && let Some(&escaped) = chars.peek()
            && (escaped.is_whitespace() || "'\"\\()[]{}<>|&;$`!*?#~^=".contains(escaped))
        {
            result.push(chars.next().unwrap());
        } else {
            result.push(c);
        }
    }
    result
}

fn is_pasted_folder_path(value: &str) -> bool {
    value.starts_with('/') || value.starts_with("~/") || is_windows_absolute(value)
}

fn is_windows_absolute(value: &str) -> bool {
    let b = value.as_bytes();
    matches!(b, [drive, b':', b'/' | b'\\', ..] if drive.is_ascii_alphabetic())
        || value.starts_with("\\\\")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn copied_paths_replace_the_query_without_shell_expansion() {
        for (before, after, expected) in [
            ("~/", "~/'/tmp/A B'", "/tmp/A B"),
            ("~/", r#"~/"C:\A B""#, r"C:\A B"),
            ("~/", r"~//tmp/A\'s\ B", "/tmp/A's B"),
            ("~/", r"~/'/tmp/A'\''s B'", "/tmp/A's B"),
            ("", r"C:\a\b", r"C:\a\b"),
            ("~/", "~/alpha", "~/alpha"),
            ("~/al", "~/alp", "~/alp"),
            ("~/alp", "~/al", "~/al"),
            ("/a", "/a/b", "/a/b"),
            ("hello", "search '/tmp/A B'", "search '/tmp/A B'"),
            ("~/", r"~/~\A", r"~/~\A"),
            ("~/", r"~/~/Desktop", "~/Desktop"),
            ("", r"\$HOME/A", r"\$HOME/A"),
        ] {
            assert_eq!(
                resolve_pasted_folder_query(before, after),
                expected,
                "{before:?} to {after:?}"
            );
        }
    }
}
