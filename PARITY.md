# T3 Code parity checklist

Butler's native reference is T3 Code v0.1.11, pinned to
[`59651c17`](https://github.com/pingdotgg/t3code/tree/59651c1761f6c63e9b6056839067066968e6a406).
This checklist tracks evidence by surface. A passing app test verifies the
specific interaction it checks. A native fixture verifies the state it
captures on Linux; it does not establish identical pixels or platform parity.
See [status-report.md](status-report.md) for dated changes and
[INCULAR-GAPS.md](INCULAR-GAPS.md) for verified Flutter/Incular differences.

| Surface | Existing evidence | Remaining parity work |
| --- | --- | --- |
| Startup, project setup and sidebar | Onboarding, local import and create, reviewed local Git URL and sidebar history have app tests and native fixtures. | Native folder picker (IG-012), platform-specific dialogs, additional error and interrupted flows. |
| New and saved threads | Synthetic saved transcripts, composer drafts, rename, search, Find and local thread details have app tests. Native captures cover representative Find and Details states. | End-to-end agent replies and tool updates, streaming/cancel, connection and device lifecycle. |
| Command and project palettes | Keyboard navigation, recent items, local file/content search and scoped dialogs have app tests. | Audit command groups, project and environment switch behavior, all generated action menus and error cases. |
| File surfaces | Preview, editing, media samples, Markdown, large read-only source, tab retention, explorer and breadcrumb navigation have app tests. [Linux run 46234687442](https://github.com/Ferrb9579/butler/actions/runs/46234687442) verified both full hidden paths on hover, with the same fixture bytes. | Remaining screenshot deltas; the file-tab and bulk file-tree optional fixtures did not verify in that run. Missing preview formats, editor controls and broader desktop input remain open. |
| Source control and diff views | Local branch display and reviewed clone have app tests and native fixtures. Changes, Uncommitted and committed review open from saved Git threads. [Linux run 46245411748](https://github.com/Ferrb9579/butler/actions/runs/46245411748) verified the same committed and Uncommitted contents, changed-word colors, two expanded working files, and revealed context in both apps. Butler required a Commits click where the reference opened on hover. App tests cover split geometry, scope and comparison-target switching, per-comparison Details line totals, local-only read-only Commit preview, commit rename labels, clipboard safety, whitespace and test-file filtering, changed-word spans, unchanged-context expansion, read-only Find on mounted diff rows, and the Changes Files reveal, resize, and basic keyboard controls; disposable Git tests cover commit ranges, staging mode, exact working-tree moves and first-commit review. | Remaining visual deltas, native Files sidebar resizing, modifier selection and keyboard/scroll edge cases, similarity-based renames, special/large repositories, turn scopes, native Commits hover, paired native toolbar and Find, viewport-relative initial match, full ECMAScript regex and virtualized review, branch switching, worktrees, complete Git action confirmation and execution, excluded staging semantics, and pull requests. |
| Terminal right panel | Mounted disposable PTY tests cover launch, thread scope, tab/split focus, real shell output, resize, close confirmation and preference persistence, scrollback, and platform clipboard paste chords, and legacy navigation and function keys with exact terminal byte checks. | Paired native screenshots and real desktop clipboard verification, text selection/copy, context menu and primary selection paste, mouse reporting, history capacity, Windows, and the bottom drawer. |
| Other right-panel surfaces | File panel routes are covered above. | Browser/ports and the settings or permission prompts they require. |
| Settings | Provider configuration, selected settings pages, and the disconnected read-only Keybindings default catalog have app tests. | Multi-environment/checkout scope, the complete settings route set, connected Keybindings editing and full command dispatch, theme and global keyboard behavior, usage, system menus and notifications remain open. |
| Archive | Mounted tests cover local archived reads, Unarchive, exact-receipt Delete and Cancel, scope radio controls, keyboard/assistive activation, typeahead, and compact layout. [Linux run 46278997519](https://github.com/Ferrb9579/butler/actions/runs/46278997519) verified the Cancel → Confirm → Cancel focus ring on open, Tab and Shift+Tab in both apps and Escape preserved the synthetic row. | Native scope keyboard, exact focus-ring raster, box-shadow and border-box checks remain open. The native Archive row right-click is not implemented ([IG-019](INCULAR-GAPS.md#ig-019-contextmenucontroller-content-does-not-receive-the-root-overlays-tight-bounds)); matching T3's OS-native popup appearance and multi-environment archive remain separate from mounted behavior. |
| Platforms, appearance and accessibility | Current paired fixtures are Linux X11, generally light theme at specific window sizes. | Dark theme, alternate scale and reduced-motion settings, keyboard/focus and screen-reader walkthroughs, macOS and Windows evidence. |

For a closing parity claim, keep the exact commit, pinned reference, fixture,
matched screenshot states and input/expected result together. Treat optional
`*-unverified` markers and unavailable integrations as open items, even when
the parent CI job succeeds. Fixtures must be disposable; do not use a live
provider account, run untrusted file content or mutate external repositories
to prove behavior.
