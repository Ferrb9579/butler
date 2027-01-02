# What comes from Pierre

Butler's diffs and file trees are a translation to Rust of parts of
[Pierre's open-source repository](https://github.com/pierrecomputer/pierre) at
commit `c31665f42552237377efec6897d37cef8c83d812` (Apache-2.0). The licenses and
notices are in [LICENSES](../LICENSES) and under Settings, About.

| Pierre | Butler |
|---|---|
| `packages/path-store`, the parts of `packages/trees` above it | [`crates/trees`](../crates/trees): the tree, folding, rows by position, natural order |
| `packages/diffs`: patch reading, hunks, unified and split rows, row windows, wrapping, hidden lines, changed words | [`crates/diffs`](../crates/diffs) and [`src/review_word_marks.rs`](../src/review_word_marks.rs) |
| `packages/diffs`: `CodeView`, the list of many files | [`src/review_list.rs`](../src/review_list.rs), [`src/diff_panel_view.rs`](../src/diff_panel_view.rs) |
| `apps/diffshub` | [`crates/diffs/src/hub.rs`](../crates/diffs/src/hub.rs), [`src/diff_fetch.rs`](../src/diff_fetch.rs), [`src/diffs_page.rs`](../src/diffs_page.rs) |

The Changes panel, the pull requests page, the file explorer, the Diffs page and
the phone app's changes all run on these.

## Left out, and why

- **Comparing lines.** Pierre uses jsdiff. Butler uses the `imara-diff` crate,
  which does the same work and stays fast when nearly every line changed.
- **Highlighting and themes.** Butler keeps its own, which already has T3
  Code's colors. Pierre's would bring Shiki and its grammars.
- **Editing in a diff, merge conflicts, renaming and dragging in the tree.**
  Butler's diffs are for reading, and its explorer has its own ways.
- **Comments on DiffsHub.** They live only in its page. Butler's pull requests
  page has GitHub's own.
- **Other hosts on DiffsHub.** Only GitHub's links open.
- **Workers, web components, server rendering and WebAssembly.** They are about
  browsers.

## Measuring

`cargo test --release -p butler --bin butler -- --ignored --nocapture speed_`
prints how long large reviews and trees take to appear and to scroll.

On January 2, 2027, on one Linux computer without a graphics card, before and
after the translation, by the same program on the same made-up input:

| | First lines, before | After | One scroll step, before | After | Memory, before | After |
|---|---|---|---|---|---|---|
| Review of 200 files, 1,600 lines | 88 ms | 10 ms | 31 ms | 4.0 ms | 170 MB | 40 MB |
| Review of 2,000 files, 64,000 lines | 940 ms | 17 ms | 1.7 s | 5.1 ms | 468 MB | 43 MB |
| One file of 2,400 lines | 516 ms | 7 ms | 15 ms | 0.9 ms | 145 MB | 36 MB |
| One file of 100,000 lines | not shown | 24 ms | | 0.8 ms | | 41 MB |
| Tree of 2,000 files | 167 ms | 9 ms | 103 ms | 1.3 ms | 102 MB | 19 MB |
| Tree of 90,000 files | 6.3 s | 4 ms | 7.2 s | 1.3 ms | 3.5 GB | 21 MB |
| Diffs page, 3,000 files, 600,000 lines | no such page | 80 ms | | 1.4 ms | | 70 MB |

These are times for layout and painting commands. The graphics card's work comes
on top.
