# T3 Code source parity

Reference: T3 Code v0.1.11, Git commit `59651c1761f6c63e9b6056839067066968e6a406`.
Read the relevant TSX, CSS variables, reusable component definitions and tests
at that commit before porting a screen. Translate their states and constraints
into Incular, then compare native screenshots using matched window size,
theme, settings, provider state and test data. A passing capture is not itself
an assertion of identical pixels or behavior.

Paths below are relative to the pinned upstream tree.

## Welcome onboarding

- `apps/web/src/components/onboarding/WelcomePage.tsx:401–407,679–695`:
  the existing no-agent disclosure fills its content lane with a minimum
  40 px hit target. Its 20×20 px lead box centers the original 16 px Plus
  glyph; the 14/20 px label starts 12 px after the box. The same 16 px
  ChevronDown reaches the far edge and rotates 180° when open, without
  changing the row's layout. In the no-agent state it remains transparent
  at rest, with a 6 px corner and inset focus ring. The retained button
  exposes the real expanded state and one activation. This is the
  existing lane and existing offline panel, not a port of the closed
  provider-logo preview, install, phone, or privacy controls.
- `WelcomePage.tsx:707–723` places the ACP Registry mark in a 20×20 px
  RowIcon slot, with the source 16 px aspect-fit box. The existing
  light catalogue row uses the published pure-black mark; its disabled
  Browse control remains unchanged. Other provider marks are independent.
- On desktop, `WelcomePage.tsx:384–407,679–707,1252–1265` sets the Agents
  band to a 16 px top and bottom inset, 96 px title column plus 40 px gap,
  and a two-column grid with a 32 px gap immediately after the trigger.
  Both columns use centered 20 px slots for their 16 px marks and a 12 px
  gap before the names. Retained tests check labels at x448 and x756,
  the ACP mark at x418, and the actual offsets of the shared dividers.
  Phone's horizontal layout is unchanged; its section follows the updated
  Agents height. No new mark, provider action, or mobile parity is claimed.

## Settings / Providers

| Source | Resolved reference at default 16 px root | Butler status |
| --- | --- | --- |
| `apps/web/src/components/AppRouteModal.tsx:68–110` | Below 640 px: full bleed with safe-area/native insets. 640–1023: outer inset 24 px, top max(24 px, caption height). 1024+: 40 px inset. Framed popup is centered, capped at 1280×960, border 1 px, radius 16 px, shadow 0 25 50 −12 px black at 40%. | Dimensions for zero native inset translated and tested. Caption/safe-area integration and modal focus/dismissal behavior not equivalent yet. |
| `apps/web/src/index.css:445–451`; `components/ui/dialog-styles.ts` | In light theme, background color at 60% over a 4 px blur; dark 64%. Backdrop transition 200 ms; popup scale 0.985 → 1 and opacity over 150 ms ease-out. | Light backdrop translated; animation and dark parity pending. |
| `apps/web/src/routes/_chat.settings.tsx:124–158`; `components/WorkspaceBreadcrumb.tsx:11–71` | Header 48 px, bottom border 1 px, horizontal start/end inset 20/8 px, breadcrumb gap 12 px desktop (8 px compact), 14/20 px weight 500, close hit area 28×28 px on desktop. | Desktop geometry translated. Exact Lucide close icon, compact and focus states pending. |
| `apps/web/src/components/settings/SettingsSidebarNav.tsx:257–439`; `components/ui/sidebar.tsx:685–775` | Sidebar width including divider 240 px desktop, 56 px below 768. Group inset 8 px. Navigation rows 32 px high, 8 px radius, inset 10/6 px, 16 px icons, gap 8 px, row spacing 4 px, group spacing 16 px. | Translated desktop and rail widths, rows, gaps, captions and original glyphs. Search and navigation beyond Providers are still non-interactive. |
| `apps/web/src/components/WorkspacePageContainer.tsx:7–23`; `components/settings/settingsLayout.tsx:653–660`; `components/settings/SettingsScopeSentence.tsx` | Centered 896 px max-width page; sides 24 px desktop or 20 px compact, top/bottom 24/48 px. Scope row and section gap 32 px. Scope adds 16 px desktop/12 px compact inset; outlined triggers are 28/32 px tall at desktop/compact, radius 8 px, and wrap in label/control pairs. | Translated the centered page, gutters, wrap and trigger geometry/signs. Project/device selection and scope menus are not implemented. |
| `apps/web/src/components/settings/ProviderSettingsPanel.tsx:1027–1145`; `components/settings/ProviderInstanceCard.tsx:988–1004,1173–1254` | Outer split card uses 272 px left list and fill right detail, height clamped to 512–704 px from viewport height minus 176 px. List rows min 72 px, inset 16/12 px, gap 12 px, 20 px icon box with 16 px glyph, text 14 px and status 12 px; selected ink at 6%; add row 44 px. | Translated responsive list/detail structure, height cap, scrolling, divider and base row sizing. Local enable toggles have the source-derived dimensions and defaults; the preferences persist. The list and editor render the original provider marks; rows expose the source selection name and pressed state. Full-row hover, disabled opacity, diagnostic text wrapping, live availability and project-specific enablement still differ. |
| `apps/web/src/components/chat/ProviderInstanceIcon.tsx:29–43,162–169`; `apps/web/src/components/Icons.tsx:414–436`; `packages/provider-cursor/src/client.ts:21–27` | Codex, Claude and Cursor use original SVG marks on default cards: centered 16px glyph inside 20px wrapper, 12px to list title or 8px to editor title. | Original path geometry, fill rules, and colors rendered using low-level Incular Canvas; the mark uses the provider driver and stays unchanged when its name is edited. Native screenshot recapture remains pending. |
| `apps/web/src/components/settings/settingsLayout.tsx:235–262,526–572`; `ProviderInstanceCard.tsx:1360–1391`; `apps/web/src/components/ui/input.tsx:13–32` | Editor title min 28 px, 10 px to first row; row padding 12 px vertically and 16/12 px horizontally; edge-to-edge divider; Display name field stacks with 12 px gap when the row content is below 512 px, otherwise 224 px field and 32 px column gap. | Translated container sizing, status spacing, divider and editable field layout using Incular LayoutBuilder. Accent picker and exact input focus decoration remain unported. |
| `apps/web/src/components/ui/draft-input.tsx`; `apps/web/src/hooks/useCommitOnBlur.ts` | Name edits stay local while focused; commit only if changed on blur. Non-composing Enter blurs. The field hook does not intercept Escape. | Uses the neutral Incular focus-within callback and the single-line editor’s own Enter behavior. Pointer blur and Enter are tested. Modal-wide Escape and route dismissal behavior are separate and not yet matched. |
| `apps/web/src/components/settings/SettingsPanels.tsx:2449–2539`; `OpenSourceLicenses.tsx:78–154,249–312`; `SettingsSidebarNav.tsx:117–120` | About links to a child route with the parent still selected. Licenses shows grouped drawers, 36/40 px rows, 14 px chevrons, expanded prewrapped mono notice text, and one open at a time. | About exposes the real Butler version and bundled notices, with disclosures and keyboard routing through the Settings shell. Updater, other legal controls, and a complete dependency inventory are not yet implemented. |
| `apps/web/src/components/settings/settingsLayout.tsx:527–571`; `components/settings/ProviderAuthenticationSection.tsx`; `apps/web/src/index.css:1304–1310` | Detail rows use 12/16 px padding and 14/20 px labels; supporting text 12 px. Right-side controls become a separate column at 512 px of row container width. Nested detail groups are transparent and have no shadow. | Editable display name saves locally; no live provider, account, environment variables or model settings. |

The inspected Linux capture (run `45348273688`) is a pre-translation snapshot,
not the source of token values. Keep screenshots and source review distinct.

### Light theme tokens

The released AppImage's built CSS (`apps/server/dist/client/assets/main-C7LLcwbG.css`
in `app.asar`) confirms these OKLCH values. The table lists nearest 8-bit sRGB
for Incular. Alpha modifiers are applied to the role, not substituted with
an unrelated shade.

| Token | Role | sRGB |
| --- | --- | --- |
| zinc-25 | Background | `#FCFCFC` |
| zinc-50 | Sidebar, muted surface | `#FAFAFA` |
| zinc-100 | Accent | `#F4F4F5` |
| zinc-200 | Border | `#E4E4E7` |
| zinc-300 | Input border | `#D4D4D8` |
| zinc-500 | Muted foreground and icon base | `#71717B` |
| zinc-900 | Foreground | `#18181B` |
| white | Card, popover and selected sidebar row | `#FFFFFF` |

Settings popup, sidebar and header now use the light-role palette. The
reference default sans stack is `-apple-system, BlinkMacSystemFont, "Inter
Variable", "Segoe UI", system-ui, sans-serif` (`index.css:168–175` and
`main.tsx:4`). Butler Settings now uses the pinned Linux release’s Latin Inter Variable face.
The other script subsets, platform-specific font precedence, user typography
controls, and text shaping/rendering comparisons are still unverified.

## Saved transcript and Find

- Pinned `components/chat/TimelineUserMessageRow.tsx` uses a right-aligned
  plain-text bubble, at most 80% of the lane, with 12 px padding, 16 px corners
  and stock-light `#ebebed`. The plain assistant row in
  `components/chat/TimelineAssistantRows.tsx` is unfilled and inset 4 px
  horizontally and 2 px vertically. Both translated body styles use 14 px
  regular interface text and a 22.75 px line height.
- `components/ChatMarkdown.tsx` and `index.css:1871–1887` render ordinary
  paragraphs with 0.65 rem collapsed margins: 10.4 px between paragraphs
  at 16 px root size, with no extra margin at either end. Butler's bounded
  CommonMark projection covers ordinary multiline saved assistant prose:
  soft line breaks become spaces, and Find searches each visible paragraph
  separately as in `packages/shared/src/threadFindText.ts`. Single-line
  and unsupported replies, user messages, raw saved text and sidebar
  search keep their previous path. Bold remains literal (IG-006); links,
  HTML, code, and unsupported Markdown are not activated or transformed.
- The native saved-thread fixture has the same two synthetic messages in
  both apps. The pinned reference shows them after dismissal of the stock
  provider-status alert for that session only. Both apps passed second-match
  navigation and the no-match state using the real Find bar. This does not
  verify Markdown, rich attachments, providers, or the inline match
  background blocked by IG-008. See the [capture provenance](../screenshots/README.md).

### Saved local thread details

- Pinned `threadDetailsCardLayout.ts` and `chatCanvasLayout.ts` place the
  280 px inline card 12 px from the right and top, with a 32 px clear gap to
  the conversation lane. `canvasStore.ts` shifts it down 48 px when Find is
  open. The 1280×800 retained paint test checks the actual card at (988, 52)
  and then (988, 100), not just the requested layout.
- The first row shows the real local device and uses the canonical workspace
  path for its tooltip. The pinned header toggle and Mod+Shift+B affect
  only the selected saved thread. Like the pinned `rightPanelStore.ts`,
  Butler stores only explicit inline closures in the local profile and
  clears them when reopened.
- At narrow desktop widths, the normal toggle opens a separate transient
  popover anchored to the whole chat header, following
  `ThreadDetailsCard.tsx` and `ChatView.tsx`. Narrow opens never change the
  persisted inline preference. The same pointer group lets Find remain in
  use while the popover is open. Tests cover outside click, Escape, thread
  switch, and narrow→wide→narrow. Exact keyboard focus-loss dismissal
  remains unverified. The optional native
  compact fixture passed closed, open, and Escape-dismissed at 1000×800.
  The editor, scripts, and other Git rows are not implemented.
- Right-clicking the workspace row in the wide inline card opens T3's
  `BranchToolbar.tsx` Copy full path action. The application writes the exact
  canonical path only on selection. Compact details omits the nested menu
  because of IG-010.
- `ThreadDetailsPanel.tsx` gates the branch section on a real non-scratch
  worktree. `BranchToolbarBranchSelector.tsx` and
  `threadDetailsPanelStyles.ts` supply the exported GitBranch glyph, the
  32 px row, 16 px icon, 10 px horizontal padding and gap, and 13 px
  medium-weight text. Butler displays only an actual named HEAD from the
  active registered project, including an unborn or linked worktree
  branch. This is a read-only selection/open snapshot, not the branch
  selector, detached fallback, external checkout live refresh, or
  mid-label truncation. No branch or Git action is simulated.
- On the wide named branch row, the pinned `BranchToolbarBranchSelector.tsx`
  **Copy branch name** context action copies the exact displayed branch name
  only when selected. It shares the workspace row's real clipboard route
  and does not run another Git command or open a picker. Compact still
  omits nested menus (IG-010).

### Saved-thread composer, without a provider

- Pinned `ChatView.tsx`, `ComposerSurface.tsx`, and `ChatComposer.tsx`
  anchor the dock in the conversation lane with a 20 px desktop bottom
  inset, 16 px corners, a thin outline, and a two-line minimum editor.
  Butler keeps an editable multiline draft per saved thread. Enter inserts
  a newline; Send is explicitly unavailable
  because no provider is configured. Drafts do not write to the transcript.
- Pinned `composerDraftStore.ts` persists nonempty raw prompt text by
  thread and debounces local writes. Butler now does the same for plain text
  only, up to 1 MiB per draft, restoring it from the same local profile.
  Clearing the field removes just that thread's draft. Attachments,
  microphone, model selection, and live send/feedback remain out of scope.

## Implementation boundary

Butler owns its visual components. Do not enable or import Incular's stock
design systems (`incular-controls`, `incular-material`, or equivalents).
Use the pinned framework's low-level widgets, layout, painting, focus,
semantics and input as building blocks. App-local buttons in `src/ui.rs`
use the T3 button source for variants and take explicit per-screen sizes.
Not all T3 button sizes/animations, icons or dark/focus states are ported.
Framework parity gaps belong in `INCULAR-GAPS.md`, not in application shims.

Settings navigation glyphs are the original Lucide 0.564.0 paths from the pinned
AppImage and the custom SnapShots path from the pinned TSX. Butler draws them
with the low-level Incular Icon widget. The notices are in `LICENSES/`.

The Settings overlay follows the pinned `AppRouteModal.tsx:68–81` pointer
dismissal: a tap must start on the backdrop and release outside the panel.
A pointer gesture crossing the panel boundary does not dismiss it. Escape,
keyboard focus restoration, and close animation are not implemented here.

## Local New project flow

- Pinned `CommandPalette.tsx:1090–1122,2432–2586` supplies the New project
  source row, Project name field, name/path preview, Create, and Add existing
  project. Butler opens a blank project draft on local success. Remote targets,
  publish controls, focus-on-open and exact new form visual parity are pending.
- Pinned `apps/server/src/project/ManagedProjectFolders.ts:145–215,393–508`,
  `packages/contracts/src/project.ts:533–544`, and
  `packages/shared/src/path.ts:69–120` specify project name validation,
  normalization and suffixing, Git branch/setup, README/icon scaffold, and
  nonfatal initial commit failure. Butler keeps the title separate from its
  disk slug using its atomic local registry, retains old path-only profiles,
  and identifies Butler truthfully in the generated README. Only the current
  device is supported. The local Git subprocesses run without arbitrary
  repository hooks, filters, templates, signing, or remote calls.
  Butler now runs the bounded create off the UI thread using the framework's
  owner-scoped task primitive. The input's trailing Create/Enter control shows
  Creating and rejects duplicates until completion. Cancel and reference-only
  publishing flows are not ported.
- Normal empty and named New Project use the physical layout from
  `CommandPaletteAddProject.tsx:127–159` (8px summary top inset plus a 48px
  two-line row) and `CommandPaletteResults.tsx:151–158,276–292` and
  `ui/command.tsx:190–205` (8px above and below the 48px Add existing row).
  The retained separator is y249 and the Add existing row begins at y193
  at 1280×800. The summary glyph's internal alignment, path text, autofocus,
  and failed-submit layout remain separate.

In Open source licenses, T3's search at `OpenSourceLicenses.tsx:135–229`
and `thirdPartyLicenses.ts:96–112` maps to an app-owned chip and editor with
metadata-only AND filtering. Counts, no-results text, Escape and empty blur
are translated. Raw input autofocus is still logged in `INCULAR-GAPS.md`.

For Git URL, the first Rust-only slice ports a safe subset of
`packages/client-runtime/src/operations/projects.ts:141–145,222–282`:
known GitHub/GitLab page normalization, public-host shorthand, repository
leaf suggestion and lexical destination handling. Butler validates only
HTTPS inputs without userinfo/query/fragment; it rejects ambiguous path
components instead of silently normalizing traversal. This pure preparation
does not contact hosts, decide they are trusted, start Git, or expose an
unfinished Clone button. Non-HTTPS and broader provider routes remain open.

The project palette reads the pinned `CommandPaletteContent.tsx:94–126`
footer and `CommandPalette.tsx` key handling for the implemented Enter,
empty-name Backspace and Escape actions. The focused editor can use these
shortcuts. Autofocus and arrow-driven result navigation are not ported.

Git URL now opens the review step from the pinned `CommandPalette.tsx`
at lines 2191–2231 before any Git request. It shows a normalized Repository
summary and an editable case-preserving destination. The URL-entry footer
follows the relevant key groups in `CommandPaletteContent.tsx:94–126`,
`ui/command.tsx:224–234` and `ui/kbd.tsx:5–34`: 20px keycaps, 4px within
groups, 12px between groups and a 16px inset. With the URL field focused,
Enter reviews an eligible URL, Backspace returns to Sources only when the
field was already empty, and Escape closes. The existing pointer Close also
remains available. The ordinary empty and typed entry screens use the
40px + 20px + 40px no-results body from `CommandPaletteResults.tsx:40–48,121–123`,
not the padded results list. The footer starts at y229 at 1280×800; the
separate validation error row remains. Directional result navigation is
not advertised; raw input autofocus, modal focus and composing Enter remain governed by
IG-001, IG-004 and IG-007.

This first safe clone path
accepts only default-port public GitHub/GitLab HTTPS with a trusted system
Git, requires an existing owned destination parent and an explicit Clone
activation, and registers only a completed no-replace checkout. That
registration order intentionally differs from T3's provisional registry.
The review browses existing parent and child folders while preserving the
suggested repository leaf. Create & Clone for missing parents,
SSH/authenticated hosts, cancellation, and the rest of the reference keyboard
navigation remain open. The New project, Local folder, and Git URL glyphs
use the original pinned Lucide 0.564.0 geometry (cubic paths for arcs).

The active-workspace sidebar ports the 28 px FolderPlus button from
`SidebarThreadHeader.tsx:61–173`. It opens the same Add project palette,
without making project headers switch the active chat. The multi-project
thread destination chooser and the separate filter are still unported.

For multiple available local projects, the sidebar's New thread action
opens a searchable project chooser following `Sidebar.tsx:2966–2995` and
`CommandPaletteProjectItems.tsx:77–102`. Selecting a saved canonical folder
starts a fresh draft and loads only that project's thread list. Cancelling
or filtering leaves the active transcript and registry untouched. Butler's
local recent-first ordering and simple title/path filtering are not the
reference's general project search, fuzzy ranking, shortcuts, or device groups.

The active sidebar now uses T3's inline Search threads control from
`SidebarThreadHeader.tsx:61–99` and `Sidebar.tsx:1499–1537`: typed text
filters persisted titles in the current workspace, with source-shaped
case/accent folding, ranked title matches, stable ID highlight, wrapped
arrows, Enter to open and Escape/clear to restore the list. Message bodies,
branch and PR metadata, fuzzy usage ranking, and cross-project search
remain unported. Search does not invoke a provider.

Sidebar search now adds message-only results after title matches, following
`Sidebar.tsx:1365–1415`, `Sidebar.logic.ts:1101–1137` and the 120 ms debounce
in `state/queries.ts:124–154`. It searches up to 50 recent saved threads in
the current workspace, one file at a time, and shows one actual excerpt per
thread. Selecting a message result opens the saved thread and seeds Find at
that message. Older records and cross-project indexing are still unported.

### New Project focused selection

- T3's pinned `CommandPalette.tsx` leaves New Project unhighlighted initially; the path summary is outside the result list. Up/Down can select the real Add existing project row, editing clears it, and Enter chooses the result instead of creating. The header then displays the platform Create modifier; use the same validated local Create path if that chord is pressed.
- Butler scopes the navigation to the focused raw name editor. The footer uses the pinned Lucide arrow assets and changes Enter Create to Enter Select only when the result is selected. A new dispatch does not intercept composing keys; IG-001 initial autofocus and IG-007 raw IME completion remain open.

### Local folder typed browsing

- The pinned `packages/client-runtime/src/state/filesystem.ts` splits an absolute query into its parent directory and leaf, uses a trailing separator to clear the leaf, and shows dot-prefixed directories only when the user types a dot-prefixed leaf. Butler ports those behaviors and the exact / prefix / boundary / contains / subsequence ranking tiers for case-folded text. A previously read parent is reused across leaf edits; a failed directory read clears the old rows.
- Clicking a matching directory only browses to it. The existing Open folder action still validates and registers an existing absolute directory separately.
- T3's `CommandPaletteContent.tsx:11–21,77–85` gives the incoming input focus when the dialog swaps views. Butler's Local folder route uses the low-level Incular focus node; simulation types immediately on entry and re-entry without clicking it. Native focus capture and behavior on other routes are separate.
- The plain, focused Tab path follows `CommandPalette.tsx:2783–2802` and `packages/client-runtime/src/state/filesystem.ts:147–177`. A sole prefix match enters that directory; several matches extend the common prefix only when it grows the query. NFC-equivalent names can match, but the inserted spelling stays the real filename. Fuzzy-only matches cannot complete, and shifted or composing keys do not invoke this path. Tab does not register a project.
- `buildBrowseGroups` orders the parent row (`..`) before matching directories. The pinned Base UI 1.9.0 autocomplete has virtual keyboard focus with an unhighlighted step beyond either edge. Butler follows this order and keeps editing focus while arrows move the row highlight. With a row highlighted, plain Enter or Tab browses there and clears the highlight. The source uses foreground at 9% for the highlighted fill and a 4 px corner. Baseline path syntax, async browsing and matched native captures are separate.
- `CommandPaletteAddProject.tsx:37–75`, `ui/button.tsx` and `ui/kbd.tsx` put Add in the input header: desktop height 24 px, a 4 px gap, 12 px text, and an Enter keycap. When a row is highlighted, the header advertises the platform's primary modifier plus Enter instead. Butler now separates navigational Enter/Tab from explicit existing-directory Add, including plain Enter when unhighlighted. It does not create a missing directory.
- The footer follows `CommandPaletteContent.tsx:94–127` and `ui/command.tsx:224–236` for Navigate arrows, conditional Enter Select, Backspace Back, Escape Close, inset, tint and rule. Empty Backspace returns to Sources. File-manager launch, implicit folder creation, project-relative and default path syntax, and a matched native capture are still open.
- Explicit `~/` paths follow `packages/client-runtime/src/state/projects.ts:80–92,159–204` and `filesystem.ts:71–144`: a trailing separator clears the leaf, the display keeps the home prefix, there is no parent row at the home root, and filtering uses the better of raw and NFC ranks. Butler resolves the prefix against the local picker home without shell expansion. Typing, Tab descent and explicit Add are tested.
- With an available local home and no configured override, the input starts at `~/` as in `packages/client-runtime/src/operations/projects.ts:222–233`. The interpreted query follows `packages/shared/src/path.ts:177–208`: normal incremental edits pass through; a complete copied absolute or home path replaces the existing query, quoted paths and Finder-style escape characters are decoded as text, and Windows separators are not treated as shell escapes. The paste keeps writing and selection safe by using only the existing explicit Add route; no shell commands run. Configured overrides, project-relative paths and the host folder chooser are separate.
- Explicit `./` and `../` queries now resolve against the local active project's workspace root for both browsing and Add. The resolver lexically handles dot segments and slash/backslash aliases and does not resolve bare `src/` against that base. Child descent and upward navigation preserve the typed relative route. Without an active local project, the result list is replaced by the reference's centered, muted “Relative paths require an active project.” empty state (14 px text, 20 px line height, 40 px vertical inset). Sources: `CommandPalette.tsx:733–778,2374–2414,3177–3181`, `CommandPaletteResults.tsx:40–49`, and `packages/client-runtime/src/state/projects.ts:80–122,159–203`. Verified in a disposable local application fixture; cross-environment routing, unavailable/missing path creation, and native matching are still separate.
- The Local folder results use the pinned `CommandPaletteResults.tsx:151–159` 8 px vertical insets, `ui/autocomplete.tsx:148–167` heading (12 px text on a 16 px line and 6 px above/below) and `ui/command.tsx:190–205` normal row (14/20 px text and 6 px above/below). The editor, heading and one-line ellipsized folder names now use the bundled source Inter family rather than Liberation Sans. Light text follows the zinc-900 and zinc-500 tokens. This corrects the offset found in the matched native comparison; native verification of the correction is pending.
- Local folder now distinguishes exact existing-directory Add from typed Create & Add. The exact-directory choice follows `packages/client-runtime/src/state/filesystem.ts:137–143`: prefer the actual name, then one unambiguous NFC-equivalent name, never a fuzzy result. When the exact destination is missing, confirming the typed path creates that directory and its missing parents before using the normal local registry. This follows `CommandPalette.tsx:1967–2110,2599–2623,3179–3183` and `WorkspacePaths.ts:133–165`; browse/Tab/highlighted Enter remain navigation-only. The reference's empty-state instruction appears only when there are no visible rows. Existing files, project folders and dangling links are not replaced. Unlike New project, this action does not scaffold a repository. Local fixtures verify relative/absolute syntax and refresh after restart; native confirmation is pending.
- Settings → Threads includes the working local New projects field, Add project starts in. It follows `SettingsPanels.tsx:1923–1951` and `useCommitOnBlur.ts`: typing remains a draft until blur/Enter, complete pasted path text is normalized, and the reset action restores the blank default. The setting is local to the profile. For the next Local folder visit, `operations/projects.ts:222–233` anchors bare paths under `~/` and preserves absolute, home-prefixed and explicitly project-relative paths plus their separator. The field uses the reference 288 px desktop control and stacks at the 512 px row breakpoint. The rest of Threads settings, environment inheritance and the ghq clone path switch are not yet implemented. Native screenshot evidence for this new row is pending.
- The empty sidebar Add project action now follows `Sidebar.tsx:3336–3349` instead of reusing the fixed-size hero button: natural width, 11/16 Inter, 12 px plus, source icon margins and gap, 4 px vertical padding, sidebar rule, and 6 px corner. The previous layout generated a real overflow stripe and clipped the label in [native run 46180237730](https://github.com/Ferrb9579/butler/actions/runs/46180237730); the new retained-frame test proves the stripe is absent at 1280×800 and the sidebar action still opens Sources. Native confirmation of the fix is pending. No renderer diagnostics were disabled.
- The Git URL review now uses the same configured project base, matching `CommandPalette.tsx:2160–2172` and `operations/projects.ts:249–267`. Settings → Threads also persists the default-off Clone into host folders option. The accepted HTTPS source uses the existing validated host and nested repository segments as in `shared/src/cloneUrl.ts:85–103`, excludes the transport port, and drops the final `.git` suffix. If the hostname cannot be a portable folder component, the suggestion falls back to the normal repository leaf. Review is read-only; confirmed cloning can create missing parent folders before the existing no-replace checkout. Existing symlinks, competing destinations and the application profile are not adopted. Scope: local HTTPS routes and offline fixture verification, not SSH, live provider discovery, WSL or native settings capture.
- Git URL destination review now focuses the replacement path editor and refreshes the visible directory list as the user changes its parent and leaf. The automatically suggested exact repo leaf is pinned, not used to hide all the possible parent choices. This follows `CommandPalette.logic.ts:777–798` with the same case, NFC, dot-folder and fuzzy ranking as the Local folder route. A directory row only navigates. Separate deliberate click or plain Enter on the focused destination confirms the clone; the Enter that opened review does not clone, and the final action ignores repeats and composing text. Highlighted arrow navigation and Tab completion in review are still open.
- Clone destination keyboard review now applies the same virtual row highlight order as the local picker, with scroll-to-selection and no highlight beyond either edge. While a row is highlighted, plain Enter or Tab navigates without checkout and the accessory advertises Ctrl/⌘ Enter for the typed destination. A sole matching prefix can navigate on Tab; multiple matches never overwrite the pinned repo leaf. Backspace on an empty destination returns to Sources. The footer shows Navigate, conditional Select, Back and Close. Source: `CommandPalette.tsx:2759–2802,989–1000`. Verified in a local offline fixture. Native visual/interaction comparison for these new key combinations is pending.
- Clone review uses the reference's 8 px list padding, second group gap of 6 px, 12/16 headings, one-line 14/20 folder names, and 10 px end inset for the submit accessory. The parent row displays “..” while retaining its accessible parent-directory name. Expected next comparison: [older matched destination frames](https://github.com/Ferrb9579/butler/actions/runs/46181695087) show the pre-change grouped layout and shortcut differences. The app still rejects an already-existing destination (even if empty) rather than replacing it, and the OS picker remains blocked. Those are not claims of full clone-route parity.
- Ported the desktop sidebar trigger from `AppSidebarLayout.tsx:322–421`, `SidebarChrome.tsx:48–100`, and `ui/sidebar.tsx:429–453`: the shell retains the 28 px button when the sidebar is hidden and switches between the original 16 px panel icons. It leaves the workspace content accessible and reserves the left title-control inset. The pointer control and primary-modifier B work in the local workspace; visibility persists across restart. Mobile sheets, full keyboard scopes and native collapsed comparison are separate. A two-app guarded native fixture is prepared.
- Clone browsing keeps the typed query prefix from the reference path helper (`operations/projects.ts:326–341`, `CommandPalette.tsx:2374–2414`): selecting under `~/` or `./` does not force an absolute-looking field, and walking back restores the original parent query. Explicit `../` is resolved against the active project's root for both results and final checkout, not the process directory or home. Relative normalization is only for typed input and still rejects unsafe path components, network roots and a missing active project. The filesystem confirmation boundary still verifies the protected profile and exact, vacant destination.
- The local desktop window now binds T3's New thread shortcuts from `packages/shared/src/keybindings.ts:112–114` and `shortcuts/chatRouteCommands.ts:140–164`: Ctrl/⌘+N and Ctrl/⌘+Shift+O use the same project choice as the New thread button, and Ctrl/⌘+Shift+N starts a fresh draft in the current local project. The incoming chooser focuses its editor. The window also uses the reference desktop settings accelerator Ctrl/⌘+, (`DesktopApplicationMenu.ts:221–262); it opens the currently implemented settings modal even when the sidebar is collapsed. These actions are suppressed while a modal/picker is already open. Terminal, rich-composer and native menu contexts are not part of this slice. Native shortcut evidence is pending.
- The desktop command palette opens and closes with the root shortcut from `packages/shared/src/keybindings.ts`. The implemented Actions follow `CommandPalette.tsx:1335–1396,1615–1658`: new local draft, project chooser, supported scratch draft, New project and Add project. The editor receives focus on open, filters by title and aliases, and supports arrows, Enter and Escape. Returning from a submenu with Back preserves the search and selection. Recent Threads, project/file/message search and the remaining action registry are not implemented by this slice; native root capture is pending.
- Find in thread now handles the T3 window-level Ctrl/⌘+F shortcut even if focus moved to the title bar after a pointer selection; the thread Details toggle also uses the window shortcut rather than depending on workspace focus. The callback still requires the active saved thread and is suppressed while Settings or a picker is open. The focused title-bar regression passes locally. Native paired Find and assistant paragraph evidence must be rerun.
- Recent Threads implements the supported saved local history route from `CommandPalette.tsx:959–981`, `CommandPalette.logic.ts:41,811–829`, and `CommandPaletteThreadItems.tsx:117–156`. It uses up to 12 records, ordered by latest use (write or successful open), excluding the current thread and unregistered projects. Thread names and project subtitles are selectable and searchable with the exact pinned MessageSquare icon. Selecting a result reopens its actual workspace and transcript; the separate last-open marker never changes the stored messages. Tested across two distinct local projects. Remote-environment, provider, PR and worktree adornments and full message search are still separate; native capture pending.
- With a saved thread open, the root palette offers the source Find in current thread action and its Ctrl/⌘+F hint (`CommandPalette.tsx:1407–1420`); the result opens the same real Find UI as the shortcut. With a local profile, New thread without a project works both from the root palette and its Ctrl/⌘+Alt+N default (`keybindings.ts:115`), including from an active project. It does not alter the local project registry, start a provider, or materialize a scratch checkout before a send.
- Root search now separates the unfiltered Recent Threads group (12, not the active thread) from typed Threads results (up to 20, including older saved names). Matches search local title and project context. The separate Projects group supports registered project titles and paths; selection restores that project's latest available saved thread or starts a genuinely blank draft if there is none. Source: `CommandPalette.logic.ts:615–673`, `CommandPaletteProjectItems.tsx:34–65`, `CommandPalette.tsx:847–871`, and shared `paletteSearch.ts:1156`. Unimplemented in this slice: searching message text in the palette, exact full scoring, remote groups, project pinning, and richer project/thread status icons.
- The root palette's local message-body route follows `CommandPaletteThreadItems.tsx:200–237` and `ThreadSearchMatch.tsx:38–62`: one visible snippet per matched saved thread, taking the place of the context line if the title itself does not match. The snippet has You/Agent color and semibold term spans. Selecting a body hit reopens the saved workspace and anchors real transcript Find at that exchange. A scoped, cancellable debounce reuses the existing local match engine and reads at most 50 candidates per query; no records from unregistered projects or upstream/provider access. Native capture of this route is pending, and remote/live/indexing behavior is not implemented here.
- The palette's typed Settings results route to the real supported settings in `settingsSearch.ts:868–881,980–983,1031–1038`: Add project starts in and Clone into host folders open Threads, Open source licenses opens the actual About tile, and Providers opens the provider settings. The result label matches `CommandPalette.tsx:1847–1875`. A leading `>` narrows to Actions only and skips saved-message body search, as in `CommandPalette.logic.ts:608–625`. The subset does not imply other settings or exact hash-scroll behavior are implemented.
- Follow-up: typed palette message discovery is not cut off at the first 50 recently used threads. With the current flat local record store, the fallback scans at most 20,000 saved user/assistant messages in record-recency order, aborting a superseded scan between records. It still validates every exact workspace. This follows the scope and fallback budget in `apps/server/src/orchestration-v2/ThreadSearch.ts:104–111,216–321,501–590`, not the reference's indexed/ranked result caps or message-time ordering. A 51-record two-project fixture could find rank 50 but failed at rank 51 before this change; it now finds both and opens the older real match. The pinned T3 SQLite fixture's eligible FTS lookup found both ranks too; that is backend evidence, not native reference UI evidence.
- Paired root-palette landing screenshot evidence in [run 46188416796](https://github.com/Ferrb9579/butler/actions/runs/46188416796): at 1280×800 the confirmed source active row starts 8 px in from the panel and ends 8 px before its far edge; its light fill sampled #F4F4F5, not the old full-width Butler #E7E7E7. Aligned the result surfaces and kept the 16 px absolute text/icon inset. The paired baseline also shows extra T3 actions still absent. The next native comparison must independently measure the new build; do not infer pixel parity.
- First Go to file slice on Linux/macOS: the source `ProjectFilePicker.tsx:64–163` route uses Ctrl/⌘+P or the palette's Go to file action. It indexes the current registered project asynchronously, honors Git ignores in Git projects with vetted local Git, filters and highlights ordered path characters, and opens the selected real file in a line-numbered read-only pane. A no-project route renders the source's disabled prompt and Escape returns to the same original search. Uses the pinned FileSearch glyph, existing low-level widgets, a 25,000-entry index cap, 200 result cap, and 1 MiB text preview. It rejects escaping/non-regular paths and binds display to the current project/thread. Local tests cover the two routes, bytes unchanged, Git ignores and symlinks. This is not the complete `FilePreviewPanel`: editing, tabs across multiple files, safe in-project symlinks, media and syntax tooling, Windows, and native measured geometry remain open.
- First local project-content route: `ProjectContentSearchDialog.tsx:104–198` maps to Ctrl/⌘+Shift+F and the Search project contents action. It shows real grouped file/line hits, case-sensitive/whole-word/regex controls, an explicit invalid-regex state, and keyboard selection. Search is debounced and cancellable; workers reopen anchored local paths, and stale results cannot open when the query/options have changed. Enter opens the real file at the selected line, including below the viewport. Current bounded local fallback scans up to 64 MiB in this view (1 MiB/file, 100 hits/file, 1000 hits total) and reports partial results when applicable. It is not the upstream FFF/ripgrep index, remote search, binary previews, editing, or complete regexp dialect parity.
- Matched the supported local text tab behavior from `rightPanelStore.ts:916–945`: opening a second file adds its own tab and makes it active; reopening the same path selects instead of duplicating it; selecting another open tab restores its own scroll and line reveal; closing removes only that file and shows the adjacent tab. State is scoped to project and saved thread or draft and stale file reads cannot reopen a closed tab. This slice does not implement persisted layout sessions, tab drag ordering, multi-media/editor surfaces or split resizing.
- First image preview slice for static PNG in the local file pane. Like T3 `FilePreviewPanel.tsx:184–239` and `PreviewImageContent.tsx:24–92`, this uses the real selected bytes, reports the actual dimensions, defaults to fit without upscaling and supports Zoom out/in (1.25× steps, 5%–800%), Fit image, and Actual image size. Uses exported source icons and no provider/network. Decoder input and pixel dimensions are bounded before allocation and malformed/animated PNG inputs show a real error rather than a fake image. Other formats, fullscreen dialog and context actions remain open. Native optional PNG smoke and matching plain T3/Butler text preview capture are separate.

## Rendered workspace file Markdown

- `apps/web/src/components/files/FilePreviewPanel.tsx:1114–1186,1569–1589`:
  render the file only when requested; the toolbar switches between Eye and
  Code2. Exact source reveal takes precedence until the user explicitly
  switches back. Select-all is scoped to the rendered body, not the tree,
  tabs, or thread. The ordinary write session handles task edits.
- `FileMarkdownPreview.tsx` and `packages/shared/src/markdownFrontmatter.ts`:
  an 896 px maximum content box with 24 px inline and 20 px block padding.
  Mask an initial BOM-aware YAML fence before interpreting visible Markdown,
  but retain original bytes and marker offsets. Butler's editor may
  normalize line endings in its draft: render and bind task offsets to that
  same draft and let the existing file save pipeline restore disk endings.
- `apps/web/src/index.css:1870–1947,2025–2039,2174–2176`:
  render 14 px text on 22.75 px line boxes, 10.4 px paragraph margins,
  20/18/16/14 px headings at 600 with 1.3 line height, and 700 for strong.
  Task rows replace the list marker, use a 0.35em post-checkbox margin,
  and place 4 px between consecutive tight items. The checkbox's exact
  platform paint still requires a paired native capture.
- `ChatMarkdown.tsx:1173–1202` always shows checkbox state, but enables
  user changes only when a write handler is supplied. Butler keeps this
  read/write distinction and rejects an action whose rendered draft is stale.
  Desktop pointer/Space and exact saved bytes are checked in-process.
- `ChatMarkdown.tsx:722–734` and `markdown-clipboard.ts:548–662`:
  copy from the selected rendered DOM fragment, not the original whole
  file. The plain-text flavor reconstructs Markdown (including headings,
  selected inline markup and displayed list ordinals); HTML excludes
  controls and retains safe structural formatting. Native T3 copied the
  fixture's original CRLF inside its soft-wrapped paragraph and LF
  between clipboard blocks. Flutter's selection delegate remains
  unmodified; the app applies this policy only inside the preview.
- For an inline docked preview, `PreviewPanelShell.tsx:169–208` uses a
  1 px left border inside total width and assigns the remaining width to
  the content. Real Linux frames showed that column absent in Butler.
  CSS line boxes apply [even half-leading](https://www.w3.org/TR/CSS22/visudet.html#leading)
  at the source's authored line height; Butler uses Incular's explicit even
  distribution, without changing Flutter's default behavior globally.
- `ChatMarkdown.tsx:359–373,1126–1163` and CSS lines `1930–1945,2006–2011,2093–2107`:
  the ordered gutter follows the largest displayed counter, at
  `(digits + 2)ch` for multi-digit markers. A flat mixed item uses a task
  checkbox in place of its marker. Ordinary quotes use current-color at
  35% on a 2 px inline-start stroke and 0.8rem inline padding. GitHub
  alerts and multi-block list items are separate states. The nested
  marker family follows same-type ancestor depth: decimal, lower-alpha
  and lower-Roman for ordered, disc, circle and square for unordered.
- `MarkdownCodeBlock.tsx:43–90,134–275` and
  `MarkdownCodeBlock.logic.ts:8–18`: plain code uses the framed block,
  independent wrapping, and an exact literal Copy action which strips
  only one terminal LF. Initial plain-fence support excludes language
  highlighting and custom titles, with versions and native coverage
  tracked separately in the parity matrix.
- `MarkdownTable.tsx:16–67` and CSS lines `2274–2329`: a full-width,
  horizontally scrollable table with aligned headers and cells, no
  leading padding in its first column or trailing padding in its last,
  12 px inter-column insets, and 8.8 px header/7.2 px data vertical
  padding. Header weight is 600, cells are top-aligned and ordinary
  column width is capped at 24rem. The later equally specific table
  style applies the 10.4 px margin even at the start and end of
  a Markdown document; each collapsed cell border consumes 1 px.
  The Copy table button uses the pinned 12 px SVG, transparent idle
  background and 24 px end-aligned, non-selectable footer, extending
  4 px beyond the prose edge. Markdown/CSV copies have application
  tests and a distinct paired desktop check. Formula cells and native scroll chrome remain
  separate cases.
- `ChatMarkdown.tsx:922–968,1507–1528`, `MarkdownFileLink.tsx:335–373`,
  `ContextChip.tsx:8–27` and `packages/shared/src/fileLinks.ts:44–72,184–198`:
  an explicit relative file link resolves from the active Markdown file's
  directory, uses an inline 1em shipped file icon with a 0.2em gap, and
  labels the original basename and line/column/range. Additional authored
  words remain visible before the chip. Click opens that exact workspace
  file at the first specified line. Copy reconstructs the authored Markdown.
  The initial route rejects host/network destinations and parent traversal
  outside the workspace; open-in-external-editor, menu/tooltip behavior,
  table-cell chips and native link metrics remain separate checks.
- `ChatMarkdown.tsx:1542–1559`, `index.css:2158–2174` and
  `markdown-clipboard.ts:48–58,320–325`: ordinary inline code stays
  selectable, uses the monospace (0.85em) run and low-contrast
  background, and is re-serialized with its minimum enclosing
  backtick fence in copied Markdown and a code element in HTML.
  A range entirely within one code token does not copy its wrapper.
  Supported implicit file chips use the same owner-scoped open path.
  Absolute, non-file and unsupported path-shaped code remains on the
  source route; plain code spans do not change any file bytes.
  The exact 4 px background radius, 0.1em/0.35em padding and cloned
  border geometry across wrapped lines remain native visual checks.
- `MarkdownFileLink.tsx:333`, `ContextChip.tsx:8–17`,
  `themePalette.ts:738–770` and `contextChipAccents.ts:6–23`:
  ordinary file-link labels use the default light mention accent rather
  than the attachment-file accent. PDF, Word, spreadsheet, slide and
  EPUB choose their own contrast-solved text/document stroke; the
  separately colored ordinary Pierre icons keep their source colors.
- `FilePreviewPanel.tsx:662–769`, `fileLineReveal.ts:16–25` and
  `fileSurfaceChrome.tsx:28–57`: a link target is centered against the
  complete viewport using its measured wrapped height and clamped to
  the document ends. The source paints distinct light blue code and
  gutter bands and a blue line number under the selection. Butler's
  editable-file link route uses those measured colors, leaves ordinary
  search styling unchanged, and tests both retained paint and exact
  edit position. The read-only and very large readers are separate;
  the two independent reference/app desktop crops will show remaining
  geometry and font differences.
- `markdownLinks.ts:202–247` and `markdown-links.ts:47–73`:
  the supported inline path tokens with a separator or exact file-line
  suffix use an actual file chip; a bare nested path resolves from the
  workspace root and explicit dot paths resolve from the containing
  Markdown directory. Copy retains the whole backtick token, and its
  click reveals that file, not a shell command. Absolute and external
  paths remain out of the current workspace-only scope. The app tests
  an actual workspace-root-relative click and exact editable line;
  the X11 fixture also exercises real pointer and clipboard input.
- `ui/menu.tsx:20–72,118–145` and `index.css:119–121,455–467`:
  the native table-copy popup is 160 px wide, two 28 px desktop
  rows plus padding/border, with 14 px labels and 4 px from the anchor.
  The measured reference uses a translucent white popup, 12 px backdrop
  blur, 1.14 saturation and the original drop-shadow geometry. Both
  native menu choices copy the expected bytes. The adjusted popup gets
  its own image comparison, separate from the table grid.
- `ChatMarkdown.tsx:376–416,1128–1153` and
  `markdown-clipboard.ts:175–195,296–299`: standard GFM alerts preserve
  the Note, Tip, Important, Warning and Caution kinds instead of
  flattening them into quotes. Each uses the 14 px pinned SVG, a 6 px
  label gap, a directional 2 px accent at 70% and a 12 px content inset.
  Select All/Copy restores the authored marker instead of the display
  label. Partial copy inside one body paragraph stays literal. Native
  Note and Warning captures will compare the exact geometry; custom
  insights and nested non-paragraph callout blocks are separate routes.
- `MarkdownTable.tsx:22–32,46–71`, `useCopyToClipboard.ts:228–274`:
  show Copied and the 12 px check only after clipboard success; reset
  after 1,200 ms. Retained application tests validate real key navigation
  and Escape focus restoration, both clipboard formats, and the
  confirmed-copy state reset. Paired X11 keyboard and hover tests are
  independent of the already verified native pointer route.
- `FileBreadcrumbs.tsx:52–73,255–313` and
  `FilePreviewPanel.tsx:1534–1556`: source file paths use 12 px labels
  capped at 160 px, with 2 px insets, 14 px shipped chevrons inside
  16 × 20 px boxes and semibold-looking W500 on the active filename.
  The file viewport uses Pierre's own bundled `[data-line]`
  one-character horizontal padding and native light gutter ink.
  A deep-path application fixture proves the active filename is
  actually painted after horizontal scrolling and the full path
  remains exposed. Folder navigation and the dropdown remain open.

## Sources for the parts added in December 2026

| Butler | T3 Code v0.1.11 |
| --- | --- |
| `src/agent/`, `src/agent_chat.rs` | `packages/contracts`, the server's Claude, Codex and ACP adapters |
| `src/agent_timeline.rs`, `src/chat_markdown_view.rs` | `MessagesTimeline.tsx`, `ChatMarkdown.tsx`, `index.css` |
| `src/composer_menu.rs` | `composerTrigger.ts`, `ComposerCommandMenu.tsx`, `useComposerMenuItems.ts` |
| `src/action_controls.rs`, `src/project_actions.rs` | `projectScripts.ts`, `t3ProjectFile.ts` |
| `src/pull_requests_page.rs`, `src/issues_page.rs` | `PullRequestsPage.tsx`, `PullRequestDetailPanel.tsx`, `IssuesPage.tsx`, `IssueDetailPanel.tsx` |
| `src/code_colors.rs`, `crates/code/code-colors.json` | `readableSyntaxTheme.ts`, `@pierre/theme` 2.0.0, `@pierre/highlights` 0.5.1 |
| `src/usage.rs`, `src/usage_page.rs`, `src/usage_prices.rs` | `claudeUsage.ts`, `codexUsage.ts`, `usageAggregation.ts`, `UsagePage.tsx`, `UsagePriceOverrides.tsx`; prices from LiteLLM's public list, as in T3 Code |
| `src/usage_limits.rs`, `src/limits_panel.rs` | `claudeUsageLimits.ts`, `codexUsageLimits.ts`, `UsageLimits.tsx`, `ComposerUsageLimits.tsx` |
| `src/stash.rs`, `src/stash_drawer.rs` | `promptStashStore.ts`, `ComposerStashMenu.tsx`, `ComposerStashBadge.tsx` |
| `src/schedules.rs`, `src/schedule_settings.rs` | `scheduledTask.ts`, `ScheduledTasksSettings.tsx` |
| `src/themes.rs`, `assets/themes.json` | `themePalettes.ts`, `themePalette.ts` |
| `src/stacks.rs` | `githubStackActions.ts`, `githubStackRebase.ts`, `PullRequestStackMenu.tsx` |
| `src/saved_views.rs`, `src/saved_view_menu.rs` | `SavedViewsMenu.tsx` |
| `src/agent/acp.rs` | `acpSupport.ts` of `provider-grok` and `provider-kiro`; T3 Code drives OpenCode through its server, Butler through `opencode acp` |
| `src/theme_maker.rs` | `createVividThemeColors` in `themePalette.ts`, `vscodeThemeImport.ts` |
| `src/theme_search.rs`, `src/preferences/theme_panel.rs` | `openVsxThemes.ts`, `ThemeSearchSection.tsx`, `ThemeEditorPanel.tsx` |
| `src/dev_servers.rs` | `ThreadServersPanel.tsx`; it reads `/proc`, so it finds nothing outside Linux |

T3 Code reads code with other grammars than Butler (Tree-sitter's for 13 languages
and bat's, through `two-face`, for the others), so the colors are the same but a
word can now and then get another role.
