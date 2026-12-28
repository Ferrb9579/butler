# Pinned T3 Code icon exports

The SVG drawing commands come from the T3 Code v0.1.11 Linux AppImage
corresponding to source commit `59651c1761f6c63e9b6056839067066968e6a406`.
[sources.json](sources.json) records their exact client bundle members.
The extractor verifies the embedded `app.asar` SHA-256 before reading any
member and does not execute the bundle.

- `lucide/` contains needed Lucide React 0.564.0 UI icons, using their
  shipped paths and the original 24px view box, current color, and round
  stroke caps and joins. See [Lucide ISC and Feather MIT](../../LICENSES/Lucide-ISC-and-Feather-MIT.txt).
- `t3/` contains T3's own SnapShots frame and composer submit glyph.
  The latter is an original 14px glyph, not Lucide ArrowUp. See
  [T3 Code MIT](../../LICENSES/T3-Code-MIT.txt).

Run `python3 scripts/export-reference-icons.py --check` on the local pinned
AppImage extraction, using FontTools 4.61.1, to verify every SVG and the
Rust path module used by the desktop build. Omit `--check` to regenerate.
The Rust geometry uses deterministic Bézier conversion for SVG arcs;
it requires no SVG loader, third-party design system or network at runtime.
The raw exports preserve Lucide's nominal 2-unit stroke. Butler applies the
pinned T3 stylesheet's 1.75-unit display stroke to default Lucide icons,
including SnapShots; T3's standalone submit arrow keeps its own 1.8-unit
stroke in its 14px view box. A control with an explicit stroke in T3 should
retain that override when it is ported.
The assets alone do not implement the associated screens or behaviors.

Butler retains its own product identity. Vendor and OS marks are not part
of these exports, and the existing three provider identifiers stay
separate from this set. Extend the manifest from pinned source when a
new surface calls for another licensed glyph.

The separately sourced [ACP Registry mark](../brands/README.md) is not an
AppImage export. Its official brand permission, raw asset, and deterministic
native geometry are verified independently.


## Pierre file-tree sprite

The file explorer and preview tabs use the 16 px built-in symbols and 24 / 32 px overrides from the verified T3 Code v0.1.11 release's `pierre-icons-DRiKMeUf.js`. The exact companion package is `@pierre/trees` 1.0.0-beta.6 from the reference lockfile. The exporter validates the AppImage archive, its sprite member, and the npm package integrity, then reads SVG paths and static extension/color tables without running any JavaScript. It preserves per-layer alpha and fill rules, and writes both SVGs and Incular-native path geometry. The shipped Apache-2.0 [license](../../LICENSES/Pierre-Trees-Apache-2.0.txt) and [NOTICE](../../LICENSES/Pierre-Trees-NOTICE.txt) are retained.

Run `python3 scripts/export-pierre-file-icons.py /path/to/app.asar /path/to/trees-1.0.0-beta.6.tgz --check` to verify the generated files. This exports all 53 built-in glyphs and two basic symbols, including the authored Next.js linear fade. It also exports the 23 custom reference symbols (including the loading artwork), with their original view boxes, fixed and inherited colors, SVG strokes, and document color defaults. The language marks are [Simple Icons CC0](../../LICENSES/Simple-Icons-CC0-1.0.txt) as credited in the pinned T3 source; the modified artwork is distributed under [T3 Code MIT](../../LICENSES/T3-Code-MIT.txt) or [Lucide ISC](../../LICENSES/Lucide-ISC-and-Feather-MIT.txt) as indicated there. Brand names and marks identify the corresponding projects, not affiliation. Exporting an asset does not establish parity of its surrounding interaction; native spinner animation and dark application styling remain unverified.

## Pierre diff sprite

The diff header's new, modified, deleted, moved and default file symbols,
and its short rename arrow, are the original 16 px symbols from
`@pierre/diffs` 1.7.0-beta.4, pinned by the same T3 release's pnpm lock.
The extractor verifies the package integrity, reads the literal SVG
symbols without running its JavaScript, and writes local SVGs and
Incular-native fill geometry. The bundled [Apache-2.0 license](../../LICENSES/Pierre-Diffs-Apache-2.0.txt) is retained.
Run `python3 scripts/export-pierre-diff-icons.py /path/to/diffs-1.7.0-beta.4.tgz --check`
to verify the checked-in output.

## Pull request glyphs

The supplemental `pull-request/` SVGs come from the Lucide React 0.564.0
package pinned in T3 Code's lockfile, using the names imported in
`pullRequestIcons.tsx` and `PullRequestListGroups.tsx`. The existing
AppImage exports still supply the open PR, alert, eye, and layers glyphs.
Run `python3 scripts/export-pr-icons.py /path/to/lucide-react-0.564.0.tgz --check`
to verify the supplemental SVGs and native Rust paths against the lockfile
SHA-512. No package JavaScript is executed.

The `chat/` SVGs come from the same package and script. They are the icons
T3 Code's timeline, composer and settings import by those names.
