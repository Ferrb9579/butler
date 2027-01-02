# Speed of search, replies, the editor, terminals and colors

`cargo test --release -p butler --bin butler -- --ignored --nocapture speed_`
prints how long these take, and how long large reviews and trees take (see
[pierre.md](pierre.md)). `BUTLER_SPEED_PROJECT` names a folder to search besides
the made-up ones, and `BUTLER_SPEED_CODE` names files to color and to type in,
between colons. The phone has its own:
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

## Terminals and colors

On the evening of the same day, before and after, by the same programs in turn.
That computer was shared and its speed went up and down, so small differences
mean nothing. Each number is the lowest of the runs.

| A terminal of 50 by 160 | Before | After |
|---|---|---|
| Reading 20 MB of plain lines | 565 ms | 171 ms |
| Reading 20 MB of a colorful build | 397 ms | 167 ms |
| Reading 20 MB with Japanese and emoji | 548 ms | 142 ms |
| Reading 20 MB of a screen that is drawn again and again | 543 ms | 164 ms |
| A real shell that prints 20 MB | 431 ms | 194 ms |
| One frame of a colorful build, laid out and painted | 11.3 ms | 8.7 ms |
| One frame of a full screen, laid out and painted | 7.1 ms | 4.4 ms |
| Reading 5 MB on the phone's page | 90 ms | 39 ms |

| Colors | A whole file, before | After | A change of it, before | After |
|---|---|---|---|---|
| C, 1,282 lines | 143 ms | 10 ms | 80 ms | 8.5 ms |
| Go, 1,852 lines | 148 ms | 9.4 ms | 84 ms | 10 ms |
| JSON, 3,745 lines | 92 ms | 8.4 ms | 39 ms | 9.9 ms |
| Python, 1,303 lines | 176 ms | 11 ms | 97 ms | 18 ms |
| Rust, 2,156 lines | 235 ms | 21 ms | 139 ms | 30 ms |
| TypeScript, 1,579 lines | 573 ms | 16 ms | 333 ms | 18 ms |
| Ruby, 1,513 lines, by Oniguruma | 186 ms | 81 ms | 98 ms | 55 ms |
| On the phone's page: Rust, 2,156 lines | 214 ms | 22 ms | 66 ms | 16 ms |
| On the phone's page: TypeScript, 1,579 lines | 516 ms | 16 ms | 175 ms | 9.8 ms |
| On the phone's page: Ruby, 1,513 lines | 155 ms | 79 ms | 48 ms | 26 ms |

"A change" has one changed line and six around it in every 20.

| Typing one letter | Before | After |
|---|---|---|
| Rust, 5,425 lines, 250 KB | 8.9 ms | 8.7 ms |
| TypeScript, 1,579 lines | 5.7 ms | 5.8 ms |
| 6,500 made-up lines with 2,400 items side by side | 9.1 ms | 14 ms |
| A live reply, one code block of 100 lines | 1.2 ms | 1.2 ms |
| The same of 1,000 lines | 1.2 ms | 2.3 ms, 1 in 20 over 8 ms |
| The same of 2,500 lines | 1.4 ms | 3.1 ms, 1 in 20 over 18 ms |

The phone's numbers are its code on the same Linux computer, not on a phone.

The last rows are what Tree-sitter costs: after each letter it goes once more
over everything that stands side by side at the top of a file, and it looks
longer while the end of the code is not written yet.

The program for Linux grew from 71 to 83 MB, or packed from 30 to 32 MB, and the
Android app's file from 30 to 33 MB. That is nearly all the 13 grammars.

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

- **Terminals** keep their cells in alacritty_terminal instead of vt100. It is
  given no way to reach the shell, the clipboard or the window.
- **Code** is read by Tree-sitter in Bash, C, C++, CSS, Go, JavaScript (with
  JSX), JSON, Python, Rust, TOML, TypeScript, TSX and YAML. These grammars are
  kept by the Tree-sitter project or its community, and come with queries that
  say what each word is. What Butler says otherwise is in `crates/code/queries`,
  so that the colors stay those of T3 Code's themes. Every other language is
  read line by line as before, now with Oniguruma in place of fancy-regex.
- **Left to Oniguruma** although Tree-sitter can read them: HTML, Vue, Svelte,
  PHP and Markdown, which have other languages inside; Ruby, whose query needs
  to know every local variable; and Java, C#, Kotlin, Scala, Swift and SQL,
  whose grammars would add several megabytes each.

## What is different in terminals

- At another width, long lines wrap anew instead of being cut.
- A program that clears the screen moves what was there to the rows above.
  `clear` empties those too.
- Lines and corners that old programs draw with letters of the DEC character set
  are lines now.

## Rows on Windows

Rows of Consolas, the code font on Windows, were 22 pixels high where the
editor counted on 20, so in a long file the marked line and the end of the page
were far from where they belong. Every row now has its 20 pixels, in any font.

## Limits

Tree-sitter can take minutes over text that is no code, like 60,000 open
brackets. It gets a quarter of a second and two more milliseconds for each
kilobyte, about ten times what code takes. After that Oniguruma colors the text
line by line.

A search reads up to 512 MB, and up to 64 MB of one file; before, it stopped
after 64 MB in all. It still shows at most 1,000 lines, and 100 of one file.
