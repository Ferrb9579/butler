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
| Agent chats | Claude Code, Codex and Cursor sessions: streaming, stop, resume after a restart, steering or queueing a follow-up, approvals with feedback, questions, tool activity, tasks, errors | Pair, Test |
| Messages | Markdown with colored code, times, copy, edit an earlier message, fork from a reply, quote, open files a reply names | Pair (reply, tools, code), Test |
| Message box | `/` commands, `$` skills, `@` files, pictures, model, effort and permission choices, plan mode, drafts per thread | Pair, Test |
| Threads | Files, diffs and terminals beside a thread, also before its first message; every project's threads in one list, search, rename, pin, settle (also after some days or when its pull request merges), snooze (also to a typed time), mark unread, new title, copy, archive or delete with an optional question, back and forward, short titles | Pair, Test |
| Projects | Open, create, clone, rename, remove; scripts from the details card or `t3.json`, one of them on each new worktree, others when a thread settles, each with its own shortcut | Test, Looked |
| Worktrees and branches | Threads in their own worktree, branch switch and create, unused ones deleted | Test |
| Git | Commit with a written message, push, pull, open a pull request, publish to GitHub, writing style | Test |
| Diffs | Uncommitted, branch and commit views, split or stacked, wrap, whitespace, find, more context, word marks, colored code | Pair, Test |
| Pull requests and issues | List with search, filters and sorting, detail with checks, changed lines and conversation; comments on lines with replies and resolving; labels and reviewers; merge now or when ready, close, reopen, draft, review, comment, check out; start a thread from either | Test, Looked |
| Files | Tree, tabs, colored editor that saves by itself, Markdown preview, pictures, content search | Pair, Test |
| Terminals | Tabs, splits, drawer, scrollback, copy and paste | Test |
| Usage | What is left of each plan; tokens and their cost by day, provider and model, from the agents' own local records and a public price list | Test, Looked |
| Palettes and shortcuts | Commands, files, threads and messages; shortcuts can be changed | Test |
| Settings | General, Appearance, Chat, Diffs, Keybindings, Providers with several accounts and environment variables each, Threads, Scheduled tasks (on days, repeating or once), Projects, Source control, Worktrees, About, Archive | Test, Looked |
| Look | Light and dark, T3 Code's fonts, icons, code and diff colors | Pair (light), Looked (dark) |

## What is still different

Ranked by how soon someone who knows T3 Code would notice.

1. **Never tried with a signed-in agent.** Real Claude Code, Codex and Cursor
   turns, and `gh` against real repositories, still need one run each on a
   computer that is signed in.
2. **Browser panel.** Incular cannot show a web page inside a window on Linux,
   so there is no built-in browser or preview, and no browser tools for the
   agent. A thread's web servers are listed and open in the user's browser.
   Script preview addresses are missing.
3. **Voice input.** The Voice page is only a label.
4. **Appearance.** No theme editor, VS Code theme import, glass opacity or
   sidebar grouping, and no other interface language. A larger interface font
   makes words larger, but not the rows around them.
5. **Pull requests page.** No stacks, and no answers to a review's suggested
   changes.
6. **Usage page.** No own prices for models, no reset credits, no filter by
   provider, and no limits in the message box.
7. **Other machines.** No remote, SSH or WSL environments, sharing, phone
    pairing or guests. Their settings pages are labels.
8. **SnapShots, Devices, Secrets, Integrations, Labs and
    Maintenance.** Labels or absent.
9. **Smaller ones.** Scheduled tasks cannot be started by a webhook, edited, or kept in one
    thread. Holding an agent until a worktree script ends, issue trackers other than
    GitHub, pull requests on GitLab and other hosts, native
    folder picker ([IG-012](INCULAR-GAPS.md)), Commits menu on hover.
10. **macOS and Windows.** Only Linux X11 has been run. The Git, terminal and
    file parts are not built for Windows.

## Where to go on

Start with 1, because it can turn up faults that no stand-in shows. Then 9,
which is mostly local work that needs nothing new from Incular.

Source mappings are in [docs/t3-source-parity.md](docs/t3-source-parity.md),
dated work in [status-report.md](status-report.md), and framework limits in
[INCULAR-GAPS.md](INCULAR-GAPS.md).
