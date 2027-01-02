# T3 Code parity

Reference: T3 Code v0.1.11, pinned to
[`59651c17`](https://github.com/pingdotgg/t3code/tree/59651c1761f6c63e9b6056839067066968e6a406).
Last reviewed 2026-12-29.

Butler covers T3 Code's everyday local work on Linux: projects, agent chats,
files, diffs, Git, pull requests, issues and terminals. It is **not** all of
T3 Code. The second list says what is missing, most noticeable first.

How a row is checked:

- **Pair**: CI ran the released T3 Code app and Butler on the same data and kept
  both pictures ([Agent chat](.github/workflows/agent-chat.yml),
  [Native startup](.github/workflows/native-startup.yml)). It shows that the
  states match in content, not that every pixel is the same.
- **Test**: a test drives the real window and checks what happened.
- **Looked**: a screenshot of Butler was compared by eye with T3 Code's source.

Agents in tests are stand-in programs that speak the real protocols, and `gh`
is a stand-in too. No signed-in account has been used.

## What works

| Area | What it does | Checked by |
| --- | --- | --- |
| Agent chats | Claude Code, Codex, Cursor, Grok, OpenCode and Kiro sessions: streaming, stop, resume after a restart, steering or queueing a follow-up, approvals with feedback, questions, tool activity, tasks, errors | Pair, Test |
| Messages | Markdown with colored code, times, copy, edit an earlier message, fork from a reply, quote, open files a reply names | Pair (reply, tools, code), Test |
| Message box | `/` commands, `$` skills, `@` files, pictures, model, effort and permission choices, plan mode, drafts per thread, prompts stashed for later, what is left of the plan (`/usage-limits`) | Pair, Test |
| Threads | Files, diffs and terminals beside a thread, also before its first message; every project's threads in one list, search, rename, pin, settle (also after some days or when its pull request merges), snooze (also to a typed time), mark unread, new title, copy, archive or delete with an optional question, back and forward, short titles | Pair, Test |
| Projects | Open, create, clone from an address or `owner/repo`, rename, remove; scripts from the details card or `t3.json`, one of them on each new worktree, others when a thread settles, each with its own shortcut; an agent can wait for the first, and a script's address opens once it answers | Test, Looked |
| Worktrees and branches | Threads in their own worktree, branch switch and create, unused ones deleted | Test |
| Git | Commit with a written message, push, pull, open a pull request, publish to GitHub, writing style | Test |
| Diffs | Uncommitted, branch and commit views, split or stacked, wrap, whitespace, find, more context, word marks, colored code | Pair, Test |
| Pull requests and issues | List with search, filters and sorting, detail with checks, changed lines and conversation; comments on lines with replies and resolving; labels and reviewers; stacks, merged or rebased as one; saved searches; merge now or when ready, close, reopen, draft, review, comment, check out; start a thread from either | Test, Looked |
| Diffs page | Any pull request, commit or comparison on GitHub by its link, shown while it still loads, with a tree to search and filter. This is from Pierre's DiffsHub and not in T3 Code; see [docs/pierre.md](docs/pierre.md) | Test, Looked |
| Files | Tree, tabs, colored editor that saves by itself, Markdown preview (a file with web links or colored code is laid out like a reply; its tasks can be checked), pictures, content search | Pair, Test |
| Terminals | Tabs, splits, drawer, scrollback, copy and paste | Test |
| Usage | What is left of each plan; tokens and their cost by day, provider and model, from the agents' own local records, a public price list and prices of your own | Test, Looked |
| Palettes and shortcuts | Commands, files, threads and messages; shortcuts can be changed | Test |
| Settings | General, Appearance, Chat, Diffs, Keybindings, Providers with several accounts and environment variables each, Threads, Scheduled tasks (on days, repeating or once, in new threads or one), Projects, Source control, Worktrees, About, Archive; a search over all of them | Test, Looked |
| Look | Light and dark, T3 Code's fonts, icons, code and diff colors; T3 Code's six themes, theme files, VS Code theme files, themes found on Open VSX, new ones from two colors, and each color edited | Pair (light), Looked (dark) |

## What is still different

Ranked by how soon someone who knows T3 Code would notice.

1. **Never tried with a signed-in agent.** Real turns with each agent, and `gh` against real repositories, still need one run each on a
   computer that is signed in.
2. **Browser panel.** Incular cannot show a web page inside a window on Linux,
   so there is no built-in browser or preview, and no browser tools for the
   agent. A thread's web servers are listed and open in the user's browser.
3. **Voice input.** The Voice page is only a label.
4. **Appearance.** No glass opacity or sidebar grouping, and no other
   interface language. A theme has the 15 colors that Butler paints with, fewer
   than T3 Code's. A larger interface font makes words larger, but not the rows
   around them.
5. **Pull requests page.** 
   No review guide or reactions.
6. **Other hosts.** Pull requests and issues come from GitHub only.
7. **Usage page.** No reset credits.
8. **Other machines.** No remote, SSH or WSL environments, sharing, phone
   pairing or guests. Their settings pages are labels.
9. **SnapShots, Devices, Secrets, Integrations, Labs and Maintenance.** Labels
   or absent. On the Providers page, `Add provider` and the two boxes
   that choose a project and a machine are labels too.
10. **Smaller ones.** Scheduled tasks cannot be started by a webhook. Pi, fx,
    Muse, Antigravity and other agents of T3 Code's registry cannot be added, and
    the limits and usage of Cursor, Grok, OpenCode and Kiro are not read. Shortcuts for
    switching machines, previews and dictation do nothing, because Butler has
    none of those. The agent does not suggest a next prompt, which is a beta
    setting and off in T3 Code too.
11. **macOS and Windows.** CI builds Butler and runs its tests on both
    ([Platforms](.github/workflows/platforms.yml)), but nobody has used it there
    by hand. Listing running web servers works on Linux only.
    On Windows, changing a terminal's size can leave empty lines at its end and
    lose a letter typed at that moment; two tests there show it.

## Where to go on

Start with 1, because it can turn up faults that no stand-in shows. Then 5, 6
and 10, which need nothing new from Incular.

Source mappings are in [docs/t3-source-parity.md](docs/t3-source-parity.md),
dated work in [status-report.md](status-report.md), and framework limits in
[INCULAR-GAPS.md](INCULAR-GAPS.md).
