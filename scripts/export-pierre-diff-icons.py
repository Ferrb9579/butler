#!/usr/bin/env python3
"""Export pinned T3 diff symbols from the Pierre package without executing JS."""

import argparse
import base64
import hashlib
from pathlib import Path
import re
import runpy
import tarfile
import xml.etree.ElementTree as ET


ROOT = Path(__file__).resolve().parent.parent
INTEGRITY = "QtsUN1eO1hfAie0SUBRZ8xfjzybetaOzq3xFPw7UYl/XLkx9KxQ1uRDXHat4B44S2SW8HBt63yWKCSzQ6OQmEQ=="
NAMES = {
    "rename-arrow": "arrow-right-short",
    "review-expand": "expand",
    "review-expand-all": "expand-all",
    "review-added": "symbol-added",
    "review-modified": "symbol-modified",
    "review-deleted": "symbol-deleted",
    "review-moved": "symbol-moved",
    "review-file": "file-code",
}
SEARCH_NAMES = {f"review-search-{name}": name for name in (
    "case", "whole-word", "regex", "arrow-up", "arrow-down", "close",
)}


def source(path):
    with path.open("rb") as data:
        if base64.b64encode(hashlib.file_digest(data, "sha512").digest()).decode() != INTEGRITY:
            raise ValueError("package integrity differs from the pinned T3 pnpm lock")
    with tarfile.open(path, "r:gz") as archive:
        raw = archive.extractfile("package/dist/sprite.js").read().decode()
        editor = archive.extractfile("package/dist/editor/sprite.js").read().decode()
        license_data = archive.extractfile("package/LICENSE.md").read()
    # Parse the literal SVG symbol blocks only, without executing the module.
    svg = lambda text: text.split("const SVGSpriteSheet = `", 1)[1].split("`;", 1)[0]
    return svg(raw), svg(editor), license_data


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("archive", type=Path)
    parser.add_argument("--check", action="store_true")
    args = parser.parse_args()
    sprite, editor, license_data = source(args.archive)
    layers_to_rust = runpy.run_path(str(Path(__file__).with_name("export-pierre-file-icons.py")))["layers_to_rust"]
    artifacts = {"LICENSES/Pierre-Diffs-Apache-2.0.txt": license_data}
    rust = [
        "// @generated from the pinned package by scripts/export-pierre-diff-icons.py.",
        "use super::{Layer, M, L, C, Q, Z};",
        "",
        "#[rustfmt::skip]",
        "pub(super) fn layers(name: &str) -> Option<&'static [Layer]> {",
        "    Some(match name {",
    ]
    for output, symbol in sorted((NAMES | SEARCH_NAMES).items()):
        search = output in SEARCH_NAMES
        ident = f"diffs-editor-icon-{symbol}" if search else f"diffs-icon-{symbol}"
        pattern = rf'<symbol id="{re.escape(ident)}" viewBox="0 0 16 16">.*?</symbol>'
        [raw] = re.findall(pattern, editor if search else sprite, re.S)
        element = ET.fromstring(raw)
        for layer in element:
            allowed = {"d", "fill-rule", "clip-rule", "opacity"} | ({"fill", "transform"} if search else set())
            if layer.tag != "path" or not layer.get("d") or not set(layer.attrib) <= allowed:
                raise ValueError(f"unsupported path in {ident}: {layer.attrib}")
            if layer.get("fill-rule", "nonzero") not in ("nonzero", "evenodd"):
                raise ValueError(f"invalid fill rule in {ident}")
            layer.set("fill", "currentColor")
        layers = layers_to_rust(element)
        rust += [f'        "{output}" => {{', f"            static LAYERS: [Layer; {len(layers)}] = ["]
        rust += ["    " + item.replace("\n", "\n    ") for item in layers]
        rust += ["            ];", "            &LAYERS", "        },"]
        svg = (
            "<!-- @pierre/diffs 1.7.0-beta.4; see LICENSES/Pierre-Diffs-Apache-2.0.txt. -->\n"
            '<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 16 16">\n'
            + "".join(f"  {ET.tostring(layer, encoding='unicode').strip()}\n" for layer in element)
            + "</svg>\n"
        )
        artifacts[f"assets/icons/pierre/{output}.svg"] = svg.encode()
    rust += ["        _ => return None,", "    })", "}", ""]
    used = [k for k in "CLMQZ" if any((f"{k}(" if k != "Z" else "Z,") in line for line in rust[2:])]
    rust[1] = "use super::{" + ", ".join(sorted(used + ["Layer"])) + "};"
    artifacts["src/pierre_diff_icons_generated.rs"] = "\n".join(rust).encode()
    for relative, data in artifacts.items():
        target = ROOT / relative
        if args.check:
            if target.read_bytes() != data:
                raise ValueError(f"stale export: {relative}")
        else:
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_bytes(data)
    print(f"Verified {len(NAMES) + len(SEARCH_NAMES)} pinned Pierre diff icons.")


if __name__ == "__main__":
    main()
