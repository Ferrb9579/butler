//! Which lines of a changed block stand beside each other.

/// How many of the longer side's first lines to leave unpaired so that the
/// pairs are most alike. Zero unless that is clearly better.
pub fn similar_offset<'a>(
    removed: usize,
    added: usize,
    old: impl Fn(usize) -> &'a [u8],
    new: impl Fn(usize) -> &'a [u8],
) -> usize {
    let pairs = removed.min(added);
    let surplus = removed.abs_diff(added);
    // Pierre bounds comparison work and only moves an unmatched prefix when
    // the improvement exceeds half a unit per paired line.
    if pairs == 0 || surplus == 0 || pairs.saturating_mul(surplus + 1) > 4096 {
        return 0;
    }
    // The reference is a JavaScript string, so similarities count UTF-16 code
    // units. Keep original bytes on the actual displayed row.
    let compact = |text: &[u8]| {
        String::from_utf8_lossy(text)
            .chars()
            .filter(|c| matches!(c, '\u{0085}') || !c.is_whitespace() && *c != '\u{feff}')
            .collect::<String>()
            .encode_utf16()
            .collect::<Vec<_>>()
    };
    let old: Vec<_> = (0..removed).map(|line| compact(old(line))).collect();
    let new: Vec<_> = (0..added).map(|line| compact(new(line))).collect();
    let new_longer = added > removed;
    let mut best = 0;
    let mut best_score = -1.0;
    for offset in 0..=surplus {
        let score = (0..pairs)
            .map(|pair| {
                let a = &old[pair + if new_longer { 0 } else { offset }];
                let b = &new[pair + if new_longer { offset } else { 0 }];
                if a == b {
                    return 1.0;
                }
                let prefix = a.iter().zip(b).take_while(|(x, y)| x == y).count();
                let suffix = a[prefix..]
                    .iter()
                    .rev()
                    .zip(b[prefix..].iter().rev())
                    .take_while(|(x, y)| x == y)
                    .count();
                (prefix + suffix) as f64 / a.len().max(b.len()) as f64
            })
            .sum::<f64>();
        if offset == 0 {
            best_score = score + pairs as f64 * 0.5;
        } else if score > best_score {
            best_score = score;
            best = offset;
        }
    }
    best
}
