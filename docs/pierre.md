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
