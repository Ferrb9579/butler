# Incular gaps found in Butler

Butler uses [Incular `e59b46e`](https://github.com/FabortLabs/incular/tree/e59b46e2a7caffd94c6a3e52cff8b103b343ebda). This is the app-side log of differences from Flutter, not a list of things Butler still needs to copy from T3 Code. Entries below cite the revision where the evidence was collected. They have not all been retested against the new pin; recheck a gap before relying on it as current.

When a gap affects Butler, record the Incular revision, platform or renderer if relevant, minimal reproduction, Flutter behavior, Incular behavior, and the proposed upstream fix. If it needs an Incular fix, log it here rather than adding a workaround to Butler. Continue independent Butler work and verify the framework fix before removing the entry from the open list. This includes behavior, functionality, accessibility, layout, typography, and colors. Mark a difference as source-verified, runtime-verified, or still under investigation. Recheck open entries when updating the Incular pin.

## Verified at the cited revision

### IG-001: Raw text input cannot take an explicit focus node or opt into autofocus

**Status:** Resolved at the framework API level by the current pin. Flutter's [`EditableText.focusNode`](https://api.flutter.dev/flutter/widgets/EditableText/focusNode.html) and [`autofocus`](https://api.flutter.dev/flutter/widgets/EditableText/autofocus.html) let a custom input take focus. Incular lacked both at [`71feef9`](https://github.com/FabortLabs/incular/blob/71feef92286dfd6f8accd9c17c14f292da746490/crates/incular-widgets/src/tree/descriptors.rs#L989-L1044). At [`b71eba8`](https://github.com/FabortLabs/incular/blob/b71eba8f6b60f3107a5aebc1fa62402660dabdf3/crates/incular-widgets/src/tree/descriptors.rs#L1453-L1524), the low-level editor exposes both.

**Butler:** The [Local folder picker](src/project_picker.rs) requests its editor through the normal focus node when replacing the Sources view. An in-process interaction test types without first clicking the input, then closes and reopens the picker and types again. The [native keyboard fixture](scripts/capture-desktop-startup.sh) also no longer clicks the input, but that run and other picker routes remain to be verified.

**Repro / acceptance:** Open a palette containing a custom raw text input. Type immediately, without clicking. An explicit focus request on that field should make the first keystroke land there. Also test closing the palette and restoring the previous focus.

### IG-002: Custom `ActionSurface` content bypasses its padding

**Status:** Source-verified behavior on the lower-level surface used by Butler, not a blanket claim about Incular's Material buttons. Flutter's [`ButtonStyle.padding`](https://api.flutter.dev/flutter/material/ButtonStyle/padding.html) pads an arbitrary button child. In Incular's [action-surface lowering](https://github.com/FabortLabs/incular/blob/71feef92286dfd6f8accd9c17c14f292da746490/crates/incular-widgets/src/tree/widget/constructors.rs#L434-L457), the label-only branch wraps the content in padding, but the custom-child branch passes the child through unchanged.

**Butler evidence:** The [folder palette's existing custom action](src/project_picker.rs) defines its own row padding. The framework should apply the surface padding consistently; do not add another app-side workaround.

**Repro / acceptance:** Give a label-only action and a custom-child action the same bounds and 16 px horizontal padding. The child in the second action should be inset without shrinking the hit target. Keep upper-level Material behavior as a separate test.

### IG-003: Selection offsets use different units

**Status:** Source-verified API difference, not a rendering defect. Incular's [`TextRange` and selection clamping](https://github.com/FabortLabs/incular/blob/71feef92286dfd6f8accd9c17c14f292da746490/crates/incular-text/src/editing.rs#L18-L25) use UTF-8 byte offsets. Flutter's [selection offsets](https://api.flutter.dev/flutter/services/TextSelection/baseOffset.html) index a [Dart UTF-16 string](https://api.dart.dev/dart-core/String-class.html). For `a🙂b`, the caret after the emoji is at byte offset 5 in Incular and code-unit offset 3 in Flutter.

**Butler implication:** Convert offsets at a Flutter or UTF-16 protocol boundary; don't copy numeric offsets directly into selection, composing state, or a ported test. Native caret movement itself has not been found to differ here.

### IG-004: Standard modal routes do not contain keyboard focus

**Status:** Source-verified behavior gap. Flutter's in-window [Material `showDialog`](https://api.flutter.dev/flutter/material/showDialog.html) defaults to closed-loop focus traversal. Incular explicitly documents that [modal route focus containment is unimplemented](https://github.com/FabortLabs/incular/blob/71feef92286dfd6f8accd9c17c14f292da746490/crates/incular-navigation/src/presentation.rs#L62-L68); the pointer barrier alone does not provide the traversal policy. Incular's [Material dialog handle](https://github.com/FabortLabs/incular/blob/71feef92286dfd6f8accd9c17c14f292da746490/crates/incular-material/src/feedback/dialog_handles.rs#L83-L117) does not expose a replacement for that policy. This is independent of returning focus to the trigger after a route closes.

**Repro / acceptance:** Place two focusable controls inside an in-window modal and one outside. Repeated Tab from the last control should cycle to the first; repeated Shift+Tab from the first should cycle to the last. The underlying control should never gain focus while the modal is open. Runtime twin check pending.

### IG-005: Stock Material dialog scrim differs in color and theme handling

**Status:** Source-verified visual and theme difference. Flutter's [`showDialog`](https://api.flutter.dev/flutter/material/showDialog.html) uses an explicit scrim color first, then the dialog theme's color, then `Colors.black54` (alpha 138/255). The pinned [Incular Material `DialogHandle`](https://github.com/FabortLabs/incular/blob/71feef92286dfd6f8accd9c17c14f292da746490/crates/incular-material/src/feedback/dialog_handles.rs#L32-L41) defaults to black at alpha 96/255 and uses that stored color unless the caller applies [`barrier_color`](https://github.com/FabortLabs/incular/blob/71feef92286dfd6f8accd9c17c14f292da746490/crates/incular-material/src/feedback/dialog_handles.rs#L67-L99). Butler's custom blurred overlays use their own styles, so their images do not prove this stock-widget difference.

**Repro / acceptance:** Show each framework's stock Material dialog over white with default theme. Sample a backdrop pixel outside the dialog after the animation. Repeat with a dialog theme specifying a different barrier color. Fix the stock default and theme resolution in Incular rather than overriding them in Butler. Runtime twin check pending.

### IG-006: WGPU paints a variable face at its default weight

**Status:** Resolved in the WGPU raster test at `9bfd54a`. With Butler's bundled Inter and the same glyph 38, W400/W600/W900 produce different masks (980, 1,050, and 1,120 bytes); a second request per weight hits the cache. The variation is carried by [FontLocation on the retained font](https://github.com/FabortLabs/incular/blob/9bfd54aa026a0f2e5048ed64d8db945627d7dcb9/crates/incular-assets/src/lib.rs) and included in the [instance cache key](https://github.com/FabortLabs/incular/blob/9bfd54aa026a0f2e5048ed64d8db945627d7dcb9/crates/incular-wgpu/src/glyphs.rs). This does not establish identical native Chromium glyph rasterization.

**Original evidence:** Runtime-verified at `71feef9`, using the WGPU backend's CPU glyph rasterizer. Flutter's [Skia paragraph builder](https://github.com/flutter/flutter/blob/master/engine/src/flutter/txt/src/skia/paragraph_builder_skia.cc#L173-L195) forwards the variation design position, including the requested weight when no explicit `wght` is supplied. Incular [passes the requested style to Parley](https://github.com/FabortLabs/incular/blob/71feef92286dfd6f8accd9c17c14f292da746490/crates/incular-text/src/engine.rs#L2009-L2023), but the [retained glyph run](https://github.com/FabortLabs/incular/blob/71feef92286dfd6f8accd9c17c14f292da746490/crates/incular-rendering/src/glyphs.rs#L16-L21) does not carry variation coordinates. Both [hinted and unhinted rasterization](https://github.com/FabortLabs/incular/blob/71feef92286dfd6f8accd9c17c14f292da746490/crates/incular-wgpu/src/glyph_rasterizer.rs#L147-L188) use the default location.

**Repro:** Register Butler's bundled Inter Variable face. Shape the same `H` at 48 px with W400, W600 and W900. All three select glyph 38 and the same font bytes, but their advances are 35.671875, 35.789063 and 36.0 px. Rasterizing each into its own fresh glyph atlas, at scale 1 and phase (0,0), produces the same 980-byte coverage mask in all three cases. The static Liberation Sans W400/W700 control selects distinct faces and produces distinct masks. Separate atlases rule out a cache collision as the sole cause. This does not establish a defect for static font faces or other backends.

**Original Butler effect / acceptance:** Settings uses the original variable Inter face. Its shaped advances respond to weight, but this renderer paints the default W400 outlines. The saved assistant Markdown projection leaves strong text literal rather than stripping its markers without painting the source's W700. Forward the run variation coordinates through painting and both raster paths, key the glyph and hint caches by the variation instance, and verify that distinct weights produce distinct masks while repeated identical instances reuse their atlas entry. No Butler workaround.

### IG-007: Raw Enter completes a single-line edit with IME preedit still active

**Status:** Runtime-verified for synthetic raw input to the pinned Incular runtime, not for every native input method. Flutter's [`EditableText.onSubmitted` testing contract](https://api.flutter.dev/flutter/widgets/EditableText/onSubmitted.html) distinguishes a raw framework Enter event from a platform-supplied text input action. On Linux, Flutter’s [text input handler](https://github.com/flutter/flutter/blob/master/engine/src/flutter/shell/platform/linux/fl_text_input_handler.cc#L453-L492) gives GTK's input method first refusal before turning an unconsumed Return into a text action. It does not guarantee that every native Enter will be consumed by the IME.

**Repro:** Render a default single-line Incular `EditableText` with text `draft` and click inside it. Dispatch `InputEvent::Ime(ImeEvent::Preedit { text: "候補".into(), selection: None })`; verify the controller reports the active preedit. Without a commit or end-composition event, dispatch `InputEvent::Key(KeyboardEvent::key_down(KeyboardKey::Named(NamedKey::Enter), Code::Enter))`. The field loses focus, preedit becomes `None`, and the committed text stays `draft`. The pinned [key handler](https://github.com/FabortLabs/incular/blob/71feef92286dfd6f8accd9c17c14f292da746490/crates/incular-runtime/src/frame/text_actions.rs#L69-L80) maps raw Enter to the editing action; [single-line completion](https://github.com/FabortLabs/incular/blob/71feef92286dfd6f8accd9c17c14f292da746490/crates/incular-runtime/src/frame.rs#L2322-L2340) then releases focus.

**Butler effect / acceptance:** A composing Enter that reaches the runtime can cancel the provisional name text or trigger a focus-loss commit before the input method finishes. Distinguish raw input-method candidate handling from explicit completion when preedit is active. Verify that a candidate-selection Enter does not blur; the subsequent explicit completion or ordinary Enter with no composition still completes exactly once. A controlled native IME comparison is pending. No Butler interception or workaround.

### IG-008: RichText ignores an inline span's text background

**Status:** Resolved for the tested RichText route at `9bfd54a`; confirmed again at `11bebd8`, `6ff1600`, `dd861ef`, `214d329`, `7583100`, `08dc66c`, and `4dbf309`. In a standalone retained display-list test, only the authored amber span paints the requested background, in both a wide paragraph and a narrow paragraph where the span wraps onto multiple lines. This resolves plain text backgrounds, not arbitrary rounded boxes, inline padding or link-chip behavior.

**Original evidence:** Display-list verified at `71feef9`. Flutter's [TextStyle.backgroundColor](https://api.flutter.dev/flutter/painting/TextStyle/backgroundColor.html) specifies paint behind the text, and [TextSpan](https://api.flutter.dev/flutter/painting/TextSpan-class.html) can override the style for only part of a paragraph. Incular's public TextStyle stores the background value, but the pinned [paragraph shaping style translation](https://github.com/FabortLabs/incular/blob/71feef92286dfd6f8accd9c17c14f292da746490/crates/incular-text/src/engine.rs#L2007-L2035) does not forward it.

**Repro:** In a RichText paragraph, use three child TextSpans for “The Café ”, “lantern”, and “ is lit.” Set the middle span's foreground to RGBA (33, 24, 10, 255) and background to (238, 165, 43, 255). Run a retained frame. The middle span has a colored GlyphRun with its own shaped range, but the display list contains no corresponding amber paint behind it. A control inspection after scrolling confirms the colored run is on-screen, so visibility or clipping is not responsible. This observation is for the normal RichText path, not all forms of text painting.

**Original Butler effect / acceptance:** Transcript search can reveal the message and style the matching foreground, but cannot show T3's contrasting inline background through the standard span API. Render the background only for the styled glyph range, without altering text shaping, selection, or wrapping, including a match crossing a line wrap. No Butler workaround.

### IG-009: Widget modifiers can be stale when no widget has focus

**Status:** Runtime-verified on the pinned Incular input path. Flutter exposes held modifier state through the window's [HardwareKeyboard instance](https://api.flutter.dev/flutter/services/HardwareKeyboard-class.html), independent of the focus widget, so a tap callback can check whether Ctrl, Shift, Alt, or Meta is down. Incular's [tap details](https://github.com/FabortLabs/incular/blob/71feef92286dfd6f8accd9c17c14f292da746490/crates/incular-gestures/src/details.rs#L214-L228) don't include modifiers. Its [ShortcutRegistry getter](https://github.com/FabortLabs/incular/blob/71feef92286dfd6f8accd9c17c14f292da746490/crates/incular-widgets/src/shortcut_registry.rs#L190-L194) only sees keys sent to the [registrar's bubbling handler](https://github.com/FabortLabs/incular/blob/71feef92286dfd6f8accd9c17c14f292da746490/crates/incular-widgets/src/shortcut_registry.rs#L314-L319), and [keyboard dispatch](https://github.com/FabortLabs/incular/blob/71feef92286dfd6f8accd9c17c14f292da746490/crates/incular-widgets/src/tree/focus.rs#L120-L139) has no ancestor walk when nothing is focused.

**Repro:** In a bare Incular application, wrap a pointer-activatable row in a keyed double-tap detector and install a `ShortcutRegistrar` above it. With no focus target selected, dispatch a ControlLeft key-down and two primary-mouse clicks (press/release at 0/24 ms and 84/116 ms). Both the ordinary activation and double-tap are received, but the registry still reports Control as up inside the tap callback. The unmodified control follows the same activation sequence.

**Butler effect / acceptance:** T3 ignores modified double-clicks when entering Rename. Expose current hardware modifier state to widgets without requiring focus or keyboard bubbling, then verify that Ctrl, Shift, Alt and Meta can be distinguished from ordinary double-clicks, with correct clearing after release or window focus changes. Butler does not add a local key tracker or enable a rename gesture that would also fire on modified clicks.

**Related file viewport impact:** [T3's large-source wheel handler](https://github.com/pingdotgg/t3code/blob/59651c1761f6c63e9b6056839067066968e6a406/apps/web/src/components/files/VirtualTablePreview.tsx#L328-L337) leaves Ctrl+wheel alone and scales only an ordinary vertical step against the measured row. The newest checked Incular [raw widget pointer event](https://github.com/FabortLabs/incular/blob/f9b53b7c67019bd02991ae27950a8bd3a8d0e4b2/crates/incular-gestures/src/details.rs#L82-L124) carries physical scroll delta but not reliable global modifiers. The line-count/scale model and explicit keyboard handling don't need a workaround. Butler retains ordinary native wheel routing rather than installing a partial handler that also captures Ctrl+wheel. This is the existing widget modifier-access issue, not an additional raw-scroll rendering defect.

**Related terminal mouse impact:** [T3Code's terminal dispatch](https://github.com/pingdotgg/t3code/blob/59651c1761f6c63e9b6056839067066968e6a406/apps/web/src/terminal/ghostty/surface.ts#L397-L402) reports a pointer event to a mouse-tracking client only when Shift, Ctrl, and Meta are all up; Alt does not surrender the report. On Incular Git `32b6975`, held keys are available to runtime owners through [`Runtime::hardware_keyboard`](https://github.com/FabortLabs/incular/blob/32b697534a31367794c7809e2a04c0e15beab8e4/crates/incular-runtime/src/frame.rs#L5152-L5178), but the standard [`Listener` pointer packet](https://github.com/FabortLabs/incular/blob/32b697534a31367794c7809e2a04c0e15beab8e4/crates/incular-gestures/src/details.rs#L82-L124) does not contain a modifier snapshot and does not supply a runtime or widget keyboard-state accessor. Source-checked at this revision, not a new runtime reproduction. Acceptance: the same window's current modifiers are available to a widget's press, release, motion, and wheel handlers, including before the terminal has focus, and remain correct across key-up and window focus changes. Butler does not install a parallel key tracker or dispatch unconditionally to the child program.

### IG-010: Escape dismisses more than the top transient layer

**Status:** Reproduced in the pinned Incular runtime with a separate workspace context menu above the compact thread details popover. Both are visible and independently Escape-dismissible. A single Escape removed both. The [keyboard dismissal traversal](https://github.com/FabortLabs/incular/blob/71feef92286dfd6f8accd9c17c14f292da746490/crates/incular-widgets/src/tree/retained.rs#L382-L403) collects and calls every matching transient, unlike the [pointer traversal](https://github.com/FabortLabs/incular/blob/71feef92286dfd6f8accd9c17c14f292da746490/crates/incular-widgets/src/tree/retained.rs#L406-L444), which tracks a protected chain.

**Flutter comparison:** Flutter's stock route stack can scope Escape to the current dismissible layer: [DismissIntent](https://api.flutter.dev/flutter/widgets/DismissIntent-class.html) is bound to Escape, and [barrier-dismissible routes](https://api.flutter.dev/flutter/widgets/PageRouteBuilder/barrierDismissible.html) dismiss the current route; [Navigator](https://api.flutter.dev/flutter/widgets/Navigator-class.html) pops the top route. This is not a claim that Flutter's cascading MenuBar, controlled as one menu system, dismisses just one submenu.

**Acceptance:** Open an independently dismissible popover and open its child context menu with the secondary pointer button. One Escape should close only the context menu and leave the parent visible; the next should close the parent. Verify behavior with focus in the child and with other sibling transients. Butler leaves the compact Copy full path menu out until the framework can preserve the parent. No app-level Escape interception or workaround.

### IG-011: Expanded loses the text baseline of a flex child

**Status:** Reproduced in a retained frame on pinned Incular. A horizontal `Row` with `CrossAxisAlignment::Baseline` receives the baseline of an ordinary text child. When the text is wrapped by `Expanded`, the [flex layout pass](https://github.com/FabortLabs/incular/blob/71feef92286dfd6f8accd9c17c14f292da746490/crates/incular-widgets/src/tree/layout/behavior/containers.rs#L131-L139) consults the wrapper's baseline, but [the Flexible render branch](https://github.com/FabortLabs/incular/blob/71feef92286dfd6f8accd9c17c14f292da746490/crates/incular-widgets/src/tree/layout/behavior/containers.rs#L154-L162) forwards only the measured size. Flutter's [Flexible](https://api.flutter.dev/flutter/widgets/Flexible-class.html) is a `ParentDataWidget`; its subclass `Expanded` allocates the width without hiding the text render object's baseline from [RenderFlex baseline alignment](https://api.flutter.dev/flutter/rendering/CrossAxisAlignment.html).

**Repro:** In a bounded baseline-aligned row, put a 20 px gutter with a 5 px filled disc at the top of a 7 px-high `Baseline(7)` child, then `Expanded(Text)` using 14 px regular Inter with 22.75 px line height. Use a long item that wraps. Read the disc bounds and first glyph baseline from the retained display list, subtracting the glyph's stored y-up offset as the desktop renderer does. The measured distance from the disc top to the first text baseline was 18 px, not the expected 7 px. The disc stays at the top of the row rather than shifting with the text baseline.

**Butler effect / acceptance:** Butler's attempted baseline-aligned Row with Expanded item text misplaces the list marker when the text wraps. Preserve the child's baseline through `Flexible` and `Expanded`, then verify direct, loose-flex and tight-flex text with single and wrapped lines and mixed font sizes. No app-level y offset or incomplete unordered-list port.

### IG-012: A live window's file-dialog service is unavailable from its rebuilding context

**Status:** Runtime- and source-verified on Incular `b71eba8f6b60f3107a5aebc1fa62402660dabdf3`. Flutter's first-party [file_selector.getDirectoryPath](https://pub.dev/documentation/file_selector/latest/file_selector/getDirectoryPath.html) can be called from a rebuilt desktop widget's action; it uses an application plugin and does not depend on the widget's build-time window record. Incular advertises native folder selection, but inside a retained application root rebuild [BuildContext::file_dialogs](https://github.com/FabortLabs/incular/blob/b71eba8f6b60f3107a5aebc1fa62402660dabdf3/crates/incular-runtime/src/context.rs#L206-L217) returned `None` even with SelectFolder and ParentWindow reported as supported on the live primary window.

**Repro:** Build an Incular `Application` whose root reads a boolean `Signal`. Set the primary window's file-dialog capabilities to supported in a runtime fixture. Verify from outside the rebuild that `app.window_handle(window).unwrap().file_dialogs()` resolves and reports both capabilities. Change the signal and drive a normal retained rebuild. Inside that rebuild, `cx.file_dialogs().is_some()` is false even though the new widget renders. The [window update path](https://github.com/FabortLabs/incular/blob/b71eba8f6b60f3107a5aebc1fa62402660dabdf3/crates/incular-runtime/src/application.rs#L1258-L1270) temporarily takes the record from the registry; [WindowManager::handle](https://github.com/FabortLabs/incular/blob/b71eba8f6b60f3107a5aebc1fa62402660dabdf3/crates/incular-runtime/src/window_state.rs#L611-L634) needs that very record. This was reproduced in two retained application fixtures. The standalone probe reproduced it again after updating Butler to Incular `12c017441b8ee770b84a8cd181428a29c32cd6f6`, `1064d1a06068ab87209fd44f801b3f3bd16bb5b0`, `fd69e80426e0759adc350b1915c753c27b38b31a`, `4e4d774ef88b075ff50bd9b9460ecca7e877c936`, `4f00428b99ffa15031fb778fb6a861e7ef17f5f3`, `709e69084049068df7d306021b8d47c1b8559ecd`, `88815f4f78fe1d39c65d507cfc925974822f4385`, `f907b46e7eb450a8e1170dd99f79f44d5f9676d8`, `e841217fbc49c3f4cf5d2a9ff40dfd632769175a`, `69b73c254e41ca3a9455774cb162fe19a29455ae`, `555255ff3d02a98404b052ba775b5e966676c3a8`, `3ac49601ec59205273e839b634bdd6967e841a35`, `567a6e20c118ab6bb66e1e26c0ef45ece1f86c91`, `db16a3b8243381f0c67223266e8f6cb9076e6df0`, `24e39344a38e967272a4d83f02dc7f5175b5cd83`, `cf7a5a3549bc1a4d04c48af08e6dbf6b856c2734`, `f9b53b7c67019bd02991ae27950a8bd3a8d0e4b2`, `c5525aafeb97ce271659d0704063e53dd7468482`, `e5897e2b4d2bf9e11a155b0dda9c586398598bfe`, `c0723e755822343c8ca523764046304f1267f3b3`, `89c1797756277e11d4449071d81c0bdbe3bec0e8`, `9bfd54aa026a0f2e5048ed64d8db945627d7dcb9`, `11bebd838d245afcd8ec068b22a7042265a0e2f5`, `6ff1600e9b47823670c36ffb587457c7c934de42`, `dd861efadde25a9bc6ce2436d155e16f120bf22c`, `214d3299fdc483cf88e5ecc8551b4a00438831fa`, `75831003690aa7f1a3f350b097713ae7fa86708b`, `08dc66c429cea431e12e0eba702377d494830be3`, and `4dbf309ef56ef1febb02f1d6a2850b3a5e03e519`. No native portal interaction was needed or tested.

**Butler effect / acceptance:** Butler's Local folder footer cannot request the documented native dialog through its current root context, so Open in Files remains unimplemented. Keep window identity and shared service state available through a retained rebuild. Test acquiring the service during a rebuild and selecting/cancelling a parented folder dialog via a mock host, then verify the real desktop route. No Butler workaround or Incular change.

**Since `e59b46e`:** still so, and worked around. `src/dialogs.rs` asks for the dialog after the build, through the runtime's window handle, so the folder picker and "Attach pictures" open.

### IG-013: Folder-dialog callers cannot explicitly permit creating directories

**Status:** Source-verified API gap on Incular `b71eba8`, separate from IG-012. The option is still absent at `dd861ef`. Flutter's [file_selector.getDirectoryPath](https://pub.dev/documentation/file_selector/latest/file_selector/getDirectoryPath.html) accepts `canCreateDirectories` with platform-dependent support. T3 Code's [Electron folder selection](https://github.com/pingdotgg/t3code/blob/59651c1761f6c63e9b6056839067066968e6a406/apps/desktop/src/electron/ElectronDialog.ts#L109-L125) requests directory selection with directory creation enabled. Incular's [FileDialogOptions](https://github.com/FabortLabs/incular/blob/b71eba8f6b60f3107a5aebc1fa62402660dabdf3/crates/incular-platform/src/file_dialog.rs#L367-L425) has no create-directory option. This does not mean every Incular platform's default picker prevents creation.

**Repro / acceptance:** Request one folder picker with directory creation explicitly enabled and another with it disabled. The public API should carry the option to native backends that can honor it and report unsupported combinations without silently assuming the same behavior on all platforms. No Butler workaround.

### IG-026: No web page can be shown inside a window on Linux

**Status:** Source-verified at `e59b46e`: there is no platform view or web view widget for Linux. T3 Code gets one from Electron.

**Butler effect / acceptance:** T3 Code's browser panel, previews and the agent's browser tools cannot be built. Butler opens addresses in the user's own browser. Showing a live page inside a pane, clipped and scrolled with it, would close the gap.

### IG-027: A label merges into a labelled ancestor

**Status:** Observed at `e59b46e` in Butler's accessibility tests. A `Semantics` label under a labelled parent becomes part of the parent's label unless its own subtree is excluded and it is marked as a container.

**Butler effect / acceptance:** Worked around with `Semantics::new(ExcludeSemantics::new(child)).container(true)`. It may be intended.

### IG-028: A moved `Positioned` child can paint at an old place later

**Status:** Reproduced at `e59b46e` in a retained runtime. A child of a `Stack` whose `left` changes over several frames is painted in the right place each time. When the widget inside its `Positioned` then changes kind, that child paints at a place from an earlier frame until something lays it out again.

**Butler effect / acceptance:** In a terminal, colored words of a command's output stood on the line above it. Butler gives each place in the grid a key of its own (`crates/terminal/src/view.rs`). The test `a_line_that_gains_colors_paints_where_a_fresh_grid_would` should pass without those keys.

### IG-034: Text that may not wrap is not aligned in the room it has

**Status:** Seen on Linux with Incular `e59b46e`. `RichText::text_align(TextAlign::Right).soft_wrap(false)` in a `SizedBox` that is wider than the text paints every line at the left. In Flutter, the text is at least as wide as its box asks for, so the lines end at the right.

**Butler:** The line numbers of a diff in `src/diff_panel_view.rs` have spaces in front.

**Acceptance:** Numbers of one to four digits in a box of eight cells end at the same place.

### IG-035: An editable text in several colors is laid out as a whole for every letter

**Status:** Measured on Linux with Incular `e59b46e`. `EditableText::paragraph_layout(true)` keeps the layout of the lines that an edit leaves alone, but the [field's layout](https://github.com/FabortLabs/incular/blob/e59b46e2a7caffd94c6a3e52cff8b103b343ebda/crates/incular-widgets/src/tree/layout/behavior/text.rs#L563-L564) turns it off when the field has `literal_text_spans`, and then shapes all of the text again. In a file of 6,500 lines that was the larger part of 160 ms for each letter and each move of the caret.

**Butler:** Files of up to 8 KB still use `literal_text_spans`. In longer ones the field's own letters are clear, and `src/file_editor/colors.rs` draws the lines in view over them. The test `a_long_file_looks_the_same_as_one_that_is_colored_at_once` compares the two letter by letter.

**Acceptance:** With `paragraph_layout(true)` and spans that differ only in color, typing in a file of 6,500 lines costs about the same as without spans. Butler's own drawing can then go.

## Investigations, not confirmed Incular gaps

- Butler's compact scratch button clipped its label before switching from an outer width constraint to `ButtonStyle::fixed_size` ([native capture before the fix](https://github.com/Ferrb9579/butler/actions/runs/45329928604)). Reproduce the same widget constraints, font and padding in Flutter before blaming framework layout.
- The differences in Butler's T3 screenshot pairs, including window chrome, icons and colors, do not establish Flutter parity bugs. Butler sets much of that styling itself. For a color or rendering report, capture the same widget, font, scale, theme, interaction state and backend where possible.


### IG-014: Editable text has no public controller hook for caller-provided styled spans

**Status:** Resolved in Incular `d7b2b74`: `EditableText::literal_text_spans` paints caller-given spans over the same editing, and Butler's file editor uses it for code colors (`src/file_editor.rs`). What remains: a composing (IME) text briefly shows plain, and `EditableTextController::build_text_span`, the closer match to Flutter, cannot be written through the `incular` facade because the `BuildContext` of `incular-widgets` that it takes is not exported. First seen as a source-verified public API difference at Incular `f907b46e`, unchanged in `dd861ef`. This is about styling the real editable text while preserving selection, hit testing and IME, not applying a single style, drawing a background, or displaying read-only rich text.

**Reference:** Flutter's [TextEditingController.buildTextSpan](https://api.flutter.dev/flutter/widgets/TextEditingController/buildTextSpan.html) is explicitly overridable. An app can return a span tree with the current text and different styles per token, while the stock EditableText continues to own editing.

**Evidence:** Incular's [TextEditingController](https://github.com/FabortLabs/incular/blob/f907b46e7eb450a8e1170dd99f79f44d5f9676d8/crates/incular-text/src/editing.rs#L583-L593) is concrete and exposes no public equivalent callback. [EditableText](https://github.com/FabortLabs/incular/blob/f907b46e7eb450a8e1170dd99f79f44d5f9676d8/crates/incular-widgets/src/tree/descriptors.rs#L1485-L1499) can paint behind the text, and its edit transform operates on editing values rather than display spans. [Internal styling](https://github.com/FabortLabs/incular/blob/f907b46e7eb450a8e1170dd99f79f44d5f9676d8/crates/incular-widgets/src/tree/layout/behavior/text.rs#L724-L765) supplies spell-check and composing runs; it is not a caller-owned span builder.

**Butler impact (before `d7b2b74`):** The writable editor kept native input and plain text. No overpainted syntax layer or separate shadow editor was used. A future Incular hook should let an app style spans without changing the underlying text or bypassing selection/composition.


### IG-015: The built-in byte-backed image path could not decode GIF

**Status:** Resolved for the tested workspace preview path on Incular [`a054015`](https://github.com/FabortLabs/incular/commit/a054015236fe14b2c3a3d66becdd4a9c024d426a). Previously reproduced from `e841217f` through `dd861ef` as a GIF format-not-supported error on a real GIF89a file.

**Reference:** Flutter's [instantiateImageCodec](https://api.flutter.dev/flutter/dart-ui/instantiateImageCodec.html) supports GIF and animated GIF.

**Evidence:** The original `assets/test-media/fixture-motion.gif` opens with Incular's own GIF decoder. Butler preserves the encoded bytes, validates a two-frame color change, and routes animation through Incular's existing `Image::memory` widget. The mounted workspace preview test asserts both frames paint. No app-side codec, conversion, or playback workaround; native screenshot parity and other disposal/loop combinations are not established by this test.

### IG-016: No distinct native semantics role for a visible tooltip

**Status:** Source-verified public API difference on Incular [`08dc66c`](https://github.com/FabortLabs/incular/blob/08dc66c429cea431e12e0eba702377d494830be3/crates/incular-semantics/src/lib.rs#L69-L122). Flutter exposes [`SemanticsRole.tooltip`](https://api.flutter.dev/flutter/dart-ui/SemanticsRole.html#tooltip) and translates roles through its platform semantics bridge. Incular's role enum does not include a tooltip role. [RawTooltip](https://github.com/FabortLabs/incular/blob/08dc66c429cea431e12e0eba702377d494830be3/crates/incular-widgets/src/raw_tooltip.rs#L1435-L1445) can still attach tooltip text to the trigger; that is not a semantic role on the separate visible popup.

**Repro / acceptance:** Add a visible help popup with arbitrary text next to a separately named button. In Flutter, explicitly mark the popup as `SemanticsRole.tooltip`; the corresponding Incular role cannot be expressed. Expose and map a tooltip role on supported native bridges, test the popup's accessibility tree on those platforms, and preserve the trigger's own label and optional tooltip description. This is not a claim that current Incular tooltip text is never announced. No Butler workaround.


### IG-017: SingleChildScrollView fills both loose bounded axes instead of sizing to its child

**Status:** Incular runtime- and source-verified at `4b31d44cf2311239afe2609ca0f6ed6b71a82304`. Flutter side verified from [the public contract](https://api.flutter.dev/flutter/widgets/SingleChildScrollView-class.html) and [the render implementation](https://github.com/flutter/flutter/blob/master/packages/flutter/lib/src/widgets/single_child_scroll_view.dart#L495-L506); Flutter desktop execution was not needed for these source-derived expected sizes.

**Repro:** Put a vertical `SingleChildScrollView(SizedBox(width: 40, height: 30))` in loose constraints `0..200 × 0..120`. In Flutter a top-left `Align` around a `ConstrainedBox` with these maxima supplies the loose constraints. In Incular mount a `SingleChildScrollView` with a 40 × 30 `SizedBox` in a retained `WidgetTree` and call `layout(Constraints::new(0., 200., 0., 120.))`. The Incular viewport measures **200 × 120**, even though the child still measures **40 × 30**. With a 40 × 320 child, Incular measures **200 × 120** again. Flutter constrains the laid-out child size, giving **40 × 30** and **40 × 120**, respectively. An intentional tight parent constraint should still win in both frameworks. This is about the single-child widget, not the default expand policy of a sliver viewport.

**Evidence:** Incular first lays out the child and then calls [`scroll_size`](https://github.com/FabortLabs/incular/blob/4b31d44cf2311239afe2609ca0f6ed6b71a82304/crates/incular-widgets/src/tree/layout/behavior/scrolling.rs#L19-L24). [That helper](https://github.com/FabortLabs/incular/blob/4b31d44cf2311239afe2609ca0f6ed6b71a82304/crates/incular-widgets/src/tree/widget/geometry.rs#L48-L74) substitutes the maximum bound on each bounded axis instead of constraining the child's measured size.

**Butler effect / acceptance:** In [paired Linux run 46250978415](https://github.com/Ferrb9579/butler/actions/runs/46250978415), the Commit preview's scrollable dialog stretches vertically from y16 to y784 at 1280 × 800 even though the contents end well above its bottom. T3's same fixture dialog is content-height and centered, at y111 to y689. Keep shrink-wrapping and the overflow case in the single-child layout contract. Test vertical and horizontal axes with loose and tight constraints, tall/wide content, and verify scroll extents and clipping once the viewport uses the smaller child size. No Butler height override or alternative scrolling workaround.

**Cross-axis minimum follow-through:** The viewport sizing fix alone would leave a second discrepancy. [Incular's child constraint helper](https://github.com/FabortLabs/incular/blob/df139809d894d1fb477fbcf7440023f2967f2724/crates/incular-widgets/src/tree/widget/geometry.rs#L48-L55) clears the child's cross-axis minimum. [Flutter's single-child layout](https://github.com/flutter/flutter/blob/3.38.9/packages/flutter/lib/src/widgets/single_child_scroll_view.dart#L442-L508) preserves the incoming cross-axis minimum and maximum when it unbounds the scroll axis. For a vertical width range 80–100 and height 0–120, a 40 × 30 child should become 80 × 30, not just have its viewport shrink to 80 × 30. A retained run on Incular df13980 observed a 100 × 120 viewport around the still-40 × 30 child. The horizontal transpose observed 120 × 100 around 30 × 40, instead of both measuring 30 × 80. Tight cross width 80 with a 40 × 320 child observed an 80 × 120 viewport, a wrongly narrow 40 × 320 child and a correct 200 px maximum scroll offset. Assert both sizes and the extent on both axes; preserve ordinary sliver viewport behavior. No Butler or Incular workaround was added here.

### IG-018: RawMenuAnchor overlay accessibility bounds inherit the anchor card's clip

**Status:** Reproduced in Butler against Incular Git `60c90ba18139ee8b4f599e015a0b45bfad6e10fc`. This is a semantics discrepancy, not a failure of pointer hit testing. Flutter-side expectation is verified by the upstream tests below, not by a local Flutter executable.

**Reference:** Flutter 3.38.9's pinned [overlay-child clip test](https://github.com/flutter/flutter/blob/67323de285b00232883f53b84095eb72be97d35c/packages/flutter/test/widgets/overlay_portal_test.dart#L2901-L2964) leaves the partially visible trigger with a 5 px semantic rectangle and the overlay child with its independently clipped 7 px rectangle. Its [offstage KeepAlive test](https://github.com/flutter/flutter/blob/67323de285b00232883f53b84095eb72be97d35c/packages/flutter/test/widgets/overlay_portal_test.dart#L3022-L3096) preserves painting but removes both semantic labels when the anchor is entirely offstage. These are different conditions.

**Repro:** Keep a fully visible trigger inside a rounded clipping card. Open a `RawMenuAnchor` with `use_root_overlay(true)` and two labelled menu buttons below the trigger. Place the second entirely beyond the card's clip but within the overlay and viewport. In Butler's 1280 × 800 Thread Details fixture the card ends at y136 and the overlay scroll view enters the accessibility tree with bounds y134 and height 2; the `VS Code` button is absent. Clicking its rendered position at (1060, 176) selects the option, while accessible lookup by its label fails on the same build.

**Standalone Incular fixture:** At `199d67ba8addec3ffe53344659e05714d56e239a`, `cargo test --locked --test incular_raw_menu_semantics` passes the pointer control: one tap outside the card but inside the overlay calls the action exactly once. Running the same test target with `-- --ignored` currently fails at semantic label discovery in the same fixture. To pass, the rect must start at y86 with size 140 × 30, then `SemanticAction::Activate` must call that action exactly once. The fixture compares rendering interaction and semantics separately.

**Butler impact and acceptance:** The editor picker remains unshipped. A visible menu item should expose full overlay-clipped bounds and be discoverable by assistive technology while the anchor remains visible. Native pointer selection, card clipping, overlay scrolling and behavior when the anchor itself disappears must remain intact. Do not remove the card's clip or substitute pointer coordinates for accessibility tests.

### IG-019: ContextMenuController content does not receive the root overlay's tight bounds

**Status:** Reproduced in Incular Git `199d67ba8addec3ffe53344659e05714d56e239a` with a standalone retained test. This is separate from IG-018: the controller's host is outside the clipped card and the arbitrary menu subtree collapses to zero before semantic clipping. This does not concern OS-native menu rendering.

**Flutter reference:** At Flutter 3.38.9, [ContextMenuController.show](https://github.com/flutter/flutter/blob/67323de285b00232883f53b84095eb72be97d35c/packages/flutter/lib/src/widgets/context_menu_controller.dart#L48-L71) inserts the caller's builder as an ordinary root OverlayEntry. [Overlay layout](https://github.com/flutter/flutter/blob/67323de285b00232883f53b84095eb72be97d35c/packages/flutter/lib/src/widgets/overlay.dart#L1412-L1432) supplies tight overlay size to non-positioned entries, so an [all-positioned stack](https://github.com/flutter/flutter/blob/67323de285b00232883f53b84095eb72be97d35c/packages/flutter/lib/src/rendering/stack.dart#L641-L664) fills it. Flutter's [official context-menu sample](https://github.com/flutter/flutter/blob/67323de285b00232883f53b84095eb72be97d35c/examples/api/lib/material/context_menu/context_menu_controller.0.dart#L126-L153) passes the right click's global coordinates to a caller-positioned builder. Flutter-side expectation is verified by pinned source, not a live Flutter executable.

**Repro:** In a 480 × 320 runtime, mount one `ContextMenuController::host` above a rounded card with two rows. Right-click the second row at (125, 75). Return a viewport-filling Stack from `show` with only a Positioned 160 × 56 menu at that pointer; Delete is the second 28px item. The stock controller reports that it is shown, but the measured transient partition has a zero-size clip at (8, 312), emits no menu paint, and exposes neither menu action. With a fixed-size return widget as a control, both actions render and are accessible but are placed by default anchor policy at the viewport's lower edge (Delete begins at (8, 284), independent of the pointer).

**Acceptance:** `cargo test --locked --test archive_context_controller` checks that the stock controller opens, dispatches both input paths, and closes without acting on Escape. The opt-in `cargo test --locked --test archive_context_controller -- --ignored` currently fails; it must expose Delete at (125, 103) with size 160 × 28 and route its semantic activation to the second row only. No alternate positioning wrapper has been installed in Butler; the row menu stays unshipped. Electron's toolkit popup appearance is a separate remaining T3 parity check.

### IG-020: Hover-opened nested RawMenuAnchor can stop requesting frames before its geometry settles

**Status:** The standalone missed-frame reproduction passed on Incular Git `80def94c5e18134c026007eb7e542875b37088d1`, unlike the earlier `199d67ba` pin. The fixture is now a default regression test. Butler's native hover-only Commits flow is still unverified on this pin; no forced redraw was added.

**Flutter reference:** Pinned Flutter 3.38.9 [RawMenuAnchor’s overlay builder](https://github.com/flutter/flutter/blob/67323de285b00232883f53b84095eb72be97d35c/packages/flutter/lib/src/widgets/raw_menu_anchor.dart#L783-L798) derives the anchor rectangle from the overlay layout transform. Its [anchor widget](https://github.com/flutter/flutter/blob/67323de285b00232883f53b84095eb72be97d35c/packages/flutter/lib/src/widgets/raw_menu_anchor.dart#L821-L829) uses OverlayPortal.overlayChildLayoutBuilder. The expected anchor-relative placement is source-verified; this fixture has not been run in a Flutter executable.

**Repro:** In a 480 × 320 viewport, a parent RawMenuAnchor opens a child RawMenuAnchor through a genuine mouse Move at (320,119) inside the child trigger. The submenu controller opens; drawing only the normally requested frames leaves the action at (12,12) with size 160 × 28. No next frame is requested. One additional draw without input puts the same action at the intended left-side submenu position (129,103), with identical size. The positive control verifies that position without a click or a change to the anchor.

**Acceptance:** `cargo test --locked --test nested_menu_hover_geometry` runs both the requested-frame and direct positioning controls. The requested-frame test must reach (129,103) without synthetic input or an extra unsolicited redraw. [Older native capture](https://github.com/Ferrb9579/butler/actions/runs/46274445783) only confirmed Butler's click route. Rerun the separate native hover-only fixture before declaring the application path fixed.

### IG-021: Painting the background inside an opaque border can panic on a small box

**Status:** Reproduced on Incular Git `199d67ba8addec3ffe53344659e05714d56e239a`. Two opt-in fixtures reproduced the same negative-size panic on Git `4373b5b6eae4d8025698bfe805dc9e135e86014b`; the ordinary-size control still passes. This is a background-rectangle sizing problem, not proof that a negative shadow spread is itself unsupported. Flutter-side behavior below is source-derived; no local Flutter engine was run.

**Flutter reference:** Pinned Flutter 3.38.9 [also insets the background before painting an opaque solid border](https://github.com/flutter/flutter/blob/67323de285b00232883f53b84095eb72be97d35c/packages/flutter/lib/src/painting/box_decoration.dart#L472-L502). Dart UI [represents rectangles directly by their edges](https://github.com/flutter/flutter/blob/67323de285b00232883f53b84095eb72be97d35c/engine/src/flutter/lib/ui/geometry.dart#L621-L632), so crossing those edges does not assert while constructing a temporary rectangle. For the rounded background specifically, the engine's [Dart-to-native RRect converter](https://github.com/flutter/flutter/blob/67323de285b00232883f53b84095eb72be97d35c/engine/src/flutter/lib/ui/painting/rrect.cc#L15-L46) calls [GetPositive](https://github.com/flutter/flutter/blob/67323de285b00232883f53b84095eb72be97d35c/engine/src/flutter/impeller/geometry/rect.h#L397-L407) to sort crossed edges. With a 0.5 × 8 box at the origin and the same border, the inset edges (0.5, 0.5, 0, 7.5) become (0, 0.5, 0.5, 7.5) at the rounded draw boundary, not a zero-width rectangle. This does not establish the final clipped pixels or the intended geometry for square backgrounds, inner-border paths, or shadows.

**Repro:** Paint the background of a white rounded box with an opaque solid 1 px border. The 320 × 288 control draws a 319 × 287 interior; painting 0.5 × 0.5 or zero must not panic. Incular [background painting](https://github.com/FabortLabs/incular/blob/199d67ba8addec3ffe53344659e05714d56e239a/crates/incular-widgets/src/painting_effects/box_painter.rs#L111-L145) instead passes the signed deflated extents to `Size::new` through [the inset helpers](https://github.com/FabortLabs/incular/blob/199d67ba8addec3ffe53344659e05714d56e239a/crates/incular-widgets/src/painting_effects/box_painter.rs#L1183-L1205), which rejects the negative size. The retained Butler Add command menu encountered this path during provisional layout after adding T3's outer shadow; the backtrace reached the background inset, not shadow inflation.

**Acceptance:** `cargo test --locked --test incular_degenerate_box_paint` passes the ordinary-size control; `cargo test --locked --test incular_degenerate_box_paint -- --ignored` must paint safely on the 0.5 × 0.5 and zero-size inputs and retain the normalized 0.5 × 7 rounded draw bounds on the separate one-axis 0.5 × 8 input. Check draw geometry independently of the final pixels and keep the ordinary-size control green. Also re-run the mounted Add row on the fixed Incular revision with the exact T3 shadow. Butler keeps the existing menu without enabling the crashing token or substituting a different shadow.

### IG-022: A handled Linux desktop shortcut can still insert its character into an editor

**Status:** Reproduced on Linux/X11 in [Butler native capture 46312961573](https://github.com/Ferrb9579/butler/actions/runs/46312961573), using Incular Git `516fa0f7ff7f1170d505ebddefaa89bade4e4078`. Also reproduced in [Butler native capture 46315794527](https://github.com/Ferrb9579/butler/actions/runs/46315794527) with Incular Git `abd5c13f0b73c00ad9cde2d5d1767d738dc0a402`, and again in [native capture 46319979428](https://github.com/Ferrb9579/butler/actions/runs/46319979428) at the current pin `d4eb5c1a400478483d32fbd16c5fd306f4248d8a`. All three captures show the same extra prefix. Source inspection found the same event path upstream at `e5eb6ccaf6c17b9b9b3c6b24b261239bad39650b`. The adapter, input translator and native host files are unchanged between that revision and `90aa56ccaf1d5152273e9ca7f11ec8b719e881e4`; neither revision has had a fresh native reproduction.

**Flutter reference:** Flutter 3.38.9 [documents the EditableText shortcut contract in pinned source](https://github.com/flutter/flutter/blob/67323de285b00232883f53b84095eb72be97d35c/packages/flutter/lib/src/widgets/editable_text.dart#L726-L746): the framework gets to handle the key first, and only keys it leaves available to text input may be inserted. This expectation is source-verified, not a live Flutter capture.

**Repro:** In the disposable saved-thread fixture, open `src/project-note.txt` and start with the caret before “Pocket compass from the saved file.” Press the native Ctrl+Alt+B shortcut to hide the file panel, then again to reopen it. The panel visibly hides and reopens, but the reopened editor displays `bPocket compass`. The six paired 1280 × 800 frames show the extra glyph only in Butler's reopened editor, not in T3Code; both apps start with matching fixture manifests. No save was invoked. Butler's post-capture disk check did not run because the reopened text gate correctly failed, so this proves an in-memory text change, not a write to disk. The Butler and paired verification markers remain set.

**Likely source path:** The Winit keyboard translation [prepares key input and a second text event](https://github.com/FabortLabs/incular/blob/516fa0f7ff7f1170d505ebddefaa89bade4e4078/crates/incular-desktop/src/input.rs#L132-L145). Its shortcut filter [intentionally allows Ctrl+Alt for AltGr](https://github.com/FabortLabs/incular/blob/516fa0f7ff7f1170d505ebddefaa89bade4e4078/crates/incular-desktop/src/winit_adapter.rs#L485-L510). The desktop host [routes both events in order](https://github.com/FabortLabs/incular/blob/516fa0f7ff7f1170d505ebddefaa89bade4e4078/crates/incular-desktop/src/lib.rs#L1709-L1711), without using the key's handled result to gate the accompanying text. A key-only simulator test cannot exercise this native double dispatch.

**Acceptance:** In a standalone Linux desktop fixture with an editable field and a handler returning handled for Ctrl+Alt+B, the command fires exactly once and editor bytes and caret stay unchanged, including when the command changes which editor is focused. Use separate `Ignored` and `SkipRemainingHandlers` controls: both must allow the same platform text once, whereas `Handled` must suppress only the printable text paired with that handled native event. Normal text, unhandled AltGr characters and independent IME commits must still insert exactly once. Re-run the paired native Butler probe: file visible, then hidden, then reopened with the exact two original lines and no extra prefix, and matching before-and-after fixture manifests. Do not add app-side filtering or a platform workaround in Butler.

### IG-023: Escape dismisses a keyboard-focused RawTooltip, then it reopens on rebuild

**Status:** Reproduced on Incular Git `5712b5aeca8966cd5f3afaef0139ca7a2e1340c7` in a standalone retained runtime using plain colored boxes and no Butler event handlers. With the pointer away and `TooltipTriggerMode::Focus`, Escape changed the controller to hidden immediately. After 360 ms of frames the controller and overlay were both visible again without another input, and the trigger retained primary focus. The hover-only control dismissed after Escape while the pointer stayed on the trigger. Repeated both outcomes unchanged on Incular Git `b31279c84f72af23a507f23ee9690a677f4eb3df`. Repeated unchanged again on Incular Git `3d369fdbbccf9959dbb0ff763cf19a7bb6233023`. Repeated unchanged again on Incular Git `96fa02defbc5e20a0144139786e2fa4f5ba74b27`. Repeated unchanged again on Incular Git `815b3913c477b6bc77fd70a2f20b359d3a5e6c5c`.

**Flutter comparison:** Flutter's [RawTooltip early Escape handler](https://flutter.googlesource.com/mirrors/flutter.git/+/refs/heads/main/packages/flutter/lib/src/widgets/raw_tooltip.dart#L835) consume Escape while a tooltip is open, so other focus handlers are not needed to dismiss it. Flutter's [explicit show API](https://api.flutter.dev/flutter/widgets/RawTooltipState/ensureTooltipVisible.html) permits a focusable wrapper to show the tooltip on a focus transition. Escape should close it even if focus remains. Incular's Focus trigger is an extension; this comparison concerns the result of dismissing an already visible tooltip, not enum parity. Flutter was verified from source only. The pinned T3Code launcher uses a tabbable disabled row and Base UI [documents the Escape close event](https://base-ui.com/react/handbook/customization#allowing-propagation-of-the-dom-event); paired native keyboard images are still pending.

**Likely source path:** Escape reaches the normal [runtime dismissal handler](https://github.com/FabortLabs/incular/blob/5712b5aeca8966cd5f3afaef0139ca7a2e1340c7/crates/incular-runtime/src/frame.rs#L5390-L5398), but [RawTooltip rebuild](https://github.com/FabortLabs/incular/blob/5712b5aeca8966cd5f3afaef0139ca7a2e1340c7/crates/incular-widgets/src/raw_tooltip.rs#L1579-L1585) repeats `focus_changed_at(true, …)` while the trigger remains focused. The [controller](https://github.com/FabortLabs/incular/blob/5712b5aeca8966cd5f3afaef0139ca7a2e1340c7/crates/incular-widgets/src/raw_tooltip.rs#L543-L574) currently interprets this as a new show.

**Acceptance:** `cargo test --locked --test incular_tooltip_focus_escape` passes the hovered control. `cargo test --locked --test incular_tooltip_focus_escape -- --ignored` should dismiss the keyboard-triggered tooltip without moving focus and keep it dismissed across subsequent frames, then allow it to open after a genuine focus departure and return. Keep mouse-hover dismissal and route Escape precedence intact. Butler leaves the attempted keyboard enablement unshipped; no app-level Escape interception or forced blur.

### IG-024: Native Space loses its logical key in a custom Focus handler

**Status:** Observed on Linux/X11 in [native comparison run 46432945316](https://github.com/Ferrb9579/butler/actions/runs/46432945316), Butler `566f22d` using Incular `d34d1f6`. The saved thread, terminal tab, canvas focus, other printable keypresses, and Enter all passed. The captured Butler shell echoed `printf'BUTLER...'` without the Space after `printf`, then returned “not found”; the same native keystrokes produced the distinct target line in T3Code. That missing ASCII space is visible in the echoed command, rather than inferred from the OCR gate. The adapter path is unchanged from the previously inspected Incular `9b6fbd6` through the current tested pin `90aa56ccaf1d5152273e9ca7f11ec8b719e881e4`. The locked portable key type still recognizes "Space" as a physical code but not as a named logical key. This is a source recheck; no new desktop capture verified this pin.

**Source and Flutter comparison:** Winit represents this stroke with `NamedKey::Space`. The Incular [desktop adapter](https://github.com/FabortLabs/incular/blob/9b6fbd60494175774f016ab137b75eaa18bb4e17/crates/incular-desktop/src/winit_adapter.rs#L466-L473) tries to parse its name through the portable enum, where `Space` is intentionally a printable character, not a named variant; the failed parse emits `Named(Unidentified)`. The separate desktop text-commit lane remains available to editable widgets. In Flutter, a [Focus key event exposes its logical key](https://api.flutter.dev/flutter/services/KeyEvent/logicalKey.html), and [Space has its own logical identity](https://api.flutter.dev/flutter/services/LogicalKeyboardKey/space-constant.html) even on a non-editor focus target.

**Repro and acceptance:** Under Linux/X11, focus a custom non-editable `Focus` child and compare physical Space key-down/up with a printable neighboring key while recording the logical key. Confirm `Code::Space` is present but its logical value is not usable as Space in the custom widget. An ordinary editable control should still insert exactly one space per press via text commit. Preserve Space identity on both key phases, verify modifier behavior and repetition, and keep the separate text lane from inserting duplicates. Butler's terminal takes an unidentified key with `Code::Space` for a space (`src/terminal_panel.rs`), because without it no command with a space can be typed.

### IG-025: A text span's tap handler has to be `Send + Sync`

**Status:** Confirmed by the compiler against Incular `d7b2b74`. `TextSpanGesture::new` takes a `Send + Sync` closure, while the rest of a window's state (signals, controllers, `Rc` callbacks) belongs to the UI thread. Flutter's `TapGestureRecognizer.onTap` has no such limit. Butler gives a file in a reply a small widget of its own inside the text instead (`src/chat_markdown_view.rs`), as T3 Code does.

### IG-026: `FontFamily::Monospace` finds no font on Android

**Status:** Reproduced on an Android 14 emulator with Incular `e59b46e`: code drew in Roboto. Fontique's Android backend looks for a font whose own name is `monospace`, while the system's file is named Droid Sans Mono and `monospace` is only an alias for it in `fonts.xml`. Flutter resolves that alias.

**Butler:** `crates/phone/src/look.rs` names Droid Sans Mono and keeps `FontFamily::Monospace` as the fallback.

**Acceptance:** On Android, `Text` styled with `FontFamily::Monospace` draws `iiii` and `WWWW` equally wide.

### IG-027: The words inside an `InkWell` are lost to screen readers

**Status:** Reproduced with Incular `e59b46e` on an Android 14 emulator: `InkWell::new(Text::new("web-shop")).on_tap(…)` is a button without a name for TalkBack and uiautomator, also inside `MergeSemantics`. In Flutter the text stays a node of its own, or becomes the button's name when merged. Buttons that take a label are fine. A `ListTile` says its title and loses its subtitle and trailing text.

**Butler:** `named` in `crates/phone/src/look.rs` gives each one its name by hand. The test `what_can_be_pressed_has_a_name_and_presses` covers it.

**Acceptance:** Without a name given, the semantics tree holds `web-shop` for the `InkWell` above.

### IG-028: A hardware keyboard restarts Android's input method, and letters get lost

**Status:** Reproduced with Incular `e59b46e` on an Android 14 emulator with Gboard. `adb shell input text 'Ask me first'`, which Android treats like a keyboard with a cable, arrived as `Ask me frst`, also with 150 ms and more between the letters. The log shows `onStartInput` after nearly every letter, so the input method is restarted while it composes. Typing on Gboard's own keys is fine, and so is the runtime alone: fed one `TextEditingStateForClient` per letter it sends nothing back. Where the restart comes from is not settled; `composingWasChangedBy` in `FrameworkEditingState.kt` and a repeated `SetClient` are the two that call `restartInput`.

**Butler:** Nothing to change. Only a phone or tablet with a hardware keyboard is affected.

**Acceptance:** `input text` of a sentence arrives whole twenty times in a row, and `onStartInput` appears once.

### IG-029: An Android app cannot hear of new intents and permission answers

**Status:** Missing in Incular `e59b46e`. The app's Rust code learns neither which intent opened the window, nor of one that comes later, nor what the user answered to a permission request. Flutter's plugins get all three from `ActivityPluginBinding`. The generated manifest also names `dev.incular.IncularActivity` itself, so an app that needs them has to bring a manifest of its own.

**Butler:** `MainActivity.kt` extends `IncularActivity`. The manifest makes the old name an alias of it, because Incular's command line tool starts the app under that name.

**Acceptance:** An app can name its own subclass in `Incular.toml`, or gets the three as events in Rust.

### IG-030: A `FocusNode`'s own key handler is lost once a field uses the node

**Status:** Reproduced on Linux with Incular `e59b46e`. `node.set_on_key_event(Some(handler))` on the node that is given to `EditableText::focus_node` never runs: the mounted field installs its own handlers over it (`install_mounted_key_handlers`). In Flutter, a handler that was set on the node stays when the field has none of its own.

**Butler:** `crates/phone/src/pages/terminal.rs` puts a `Focus` around the field and handles Tab, Escape and the arrows there.

**Acceptance:** A handler on the node sees Tab before the focus moves on.

### IG-031: `SingleChildScrollView` is as tall as it may be, not as tall as what it holds

**Status:** Reproduced with Incular `e59b46e` on Linux and Android: three rows in a `SingleChildScrollView` with a height of 0 to 670 take all 670. Flutter's takes the height of the rows.

**Butler:** The terminal's sheet in `crates/phone/src/pages/sheets.rs` does without one.

**Acceptance:** Laid out with loose constraints, the view is as tall as its child up to the limit.

### IG-032: `PopupMenuButton` opens a menu with dark corners and centered names

**Status:** Seen on Linux with Incular `e59b46e`: the menu covers its button and touches the edge of the window, its four corners show the shadow as dark notches, and names are centered. Flutter's has rounded corners, names at the start, and 8 pixels to the edge.

**Butler:** The phone's terminal offers the same choices on a sheet at the bottom.

**Acceptance:** A menu of a button in the top right corner looks like Flutter's.

### IG-033: A swipe during a stall becomes a long press

**Status:** Seen twice with Incular `e59b46e` on a busy Android 14 emulator: a swipe of 200 and one of 300 ms over selectable text selected a word and opened the menu with Select all, and nothing scrolled. `pump_text_long_press` in `incular-runtime/src/frame.rs` measures with the time of the frame. If a frame takes half a second, the press counts as long before the moves that already wait are looked at. Flutter handles waiting pointer events before its timers.

**Butler:** Nothing to change; a phone has to stall that long. The emulator checks swipe once more.

**Acceptance:** Down, a frame 600 ms later and then a move that happened after 20 ms scroll, and select nothing.
