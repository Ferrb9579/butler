# Speed of search, replies and the editor

`cargo test --release -p butler --bin butler -- --ignored --nocapture speed_`
prints how long these take, and how long large reviews and trees take (see
[pierre.md](pierre.md)). `BUTLER_SPEED_PROJECT` names a folder to search besides
the made-up ones. The phone has its own:
`cargo test --release -p butler-phone -- --ignored --nocapture speed_`.

On January 2, 2027, on one Linux computer with four cores and no graphics card,
before and after, by the same program on the same input. Files were in memory
already. The graphics card's work comes on top of what is drawn.

| Searching in files | Before | After |
|---|---|---|
| 5,000 files, 46 MB, words in one file | 123 ms | 11 ms |
| 20,000 files, 187 MB, words in one file | not found: stopped early after 173 ms | 35 ms |
| Incular's repository, 9,005 files, 96 MB | stopped early after 171 to 199 ms | 14 to 18 ms |
| Words in every file, the first 1,000 lines | 1.1 ms | 1.3 ms |

| Finding files by name, for each letter typed | Before | After |
|---|---|---|
| 2,000 files | 0.4 to 0.5 ms | 0.1 to 0.3 ms |
| 25,000 files | 5.3 to 6.1 ms | 1.5 to 2.4 ms |

| A live reply, for each 40 letters | Before | After |
|---|---|---|
| 20 KB of words, lists, tables and code | 5.5 ms | 1.8 ms |
| 100 KB of the same | 37 ms | 7.5 ms |
| One code block of 100 lines | 19 ms | 0.8 ms |
| One code block of 1,000 lines | 112 ms | 0.8 ms |
| One code block of 2,500 lines | 270 ms | 1.0 ms |
| On the phone's page, 20 KB | 7.9 ms | 2.7 ms |
| On the phone's page, 100 KB | 70 ms | 15 ms |

| The editor, lines wrapped | One letter, before | After | One line down, before | After |
|---|---|---|---|---|
| 500 lines of code | 13 ms | 2.8 ms | 13 ms | 2.3 ms |
| 2,500 lines of code | 76 ms | 3.1 ms | 76 ms | 2.2 ms |
| 6,500 lines of code | 207 ms | 5.1 ms | 215 ms | 3.5 ms |
| 25,000 lines without colors | 283 ms | 9.7 ms | 224 ms | 5.0 ms |

Opening a file takes about as long as before: 117 ms for 6,500 lines, then 147. Without
wrapping, 25,000 lines open in 328 ms instead of 296, and the caret moves in 5.8
ms instead of 3.0.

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

## Rows on Windows

Rows of Consolas, the code font on Windows, were 22 pixels high where the
editor counted on 20, so in a long file the marked line and the end of the page
were far from where they belong. Every row now has its 20 pixels, in any font.

## Limits

A search reads up to 512 MB, and up to 64 MB of one file; before, it stopped
after 64 MB in all. It still shows at most 1,000 lines, and 100 of one file.
