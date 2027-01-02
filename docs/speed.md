# Speed of search, replies and the editor

`cargo test --release -p butler --bin butler -- --ignored --nocapture speed_`
prints how long these take, and how long large reviews and trees take (see
[pierre.md](pierre.md)). `BUTLER_SPEED_PROJECT` names a folder to search besides
the made-up ones. The phone has its own:
`cargo test --release -p butler-phone -- --ignored --nocapture speed_`.

RESULTS

## What was taken from a library, and what was not

- **Searching in files** uses ripgrep's libraries, grep-searcher and grep-regex,
  from up to eight threads. Files are still opened one name at a time and never
  through a link (`crates/workspace/src/folder.rs`), which is why ripgrep's own
  walk through folders, the `ignore` crate, is not used: Git's list of files
  says where to look. Regular expressions mean the same as before; a test
  compares them with reading line by line.
- **Finding files by name** keeps T3 Code's order. nucleo-matcher took 0.4 to
  7.9 ms on the 25,000 names above, no less than Butler's own code now, and
  orders them differently.
- **Live replies** keep pulldown-cmark. Reading 100 KB of Markdown takes it
  0.3 ms, so reading only what is new, as mdstream does in under 0.001 ms,
  would not be noticed. The time went into coloring code and laying out text.
  Blocks that stay as they were now keep their widgets, and code is colored on
  from the last complete line.
- **The editor** keeps its text as one string. Copying 769 KB takes 0.02 ms, so
  ropey could not save anything that is noticed, and Incular's text field
  wants a string anyway. The time went into measuring every line for the line
  numbers, twice, and into laying out colored text. Lines are now measured when
  they change, and only the lines in view are colored (IG-035 in
  [INCULAR-GAPS.md](../INCULAR-GAPS.md)).

## Limits

A search reads up to 512 MB, and up to 64 MB of one file; before, it stopped
after 64 MB in all. It still shows at most 1,000 lines, and 100 of one file.
