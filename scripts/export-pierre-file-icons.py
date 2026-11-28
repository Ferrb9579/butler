#!/usr/bin/env python3
"""Export the actual shipped file-tree glyphs in the pinned T3 release.
Reads exact package/artifact bytes only. Never imports or executes JS.
"""
import argparse
import base64
import hashlib
import json
from pathlib import Path
import re
import struct
import tarfile
from xml.etree import ElementTree as ET

from fontTools.pens.recordingPen import RecordingPen
from fontTools.svgLib.path import parse_path

ROOT = Path(__file__).resolve().parent.parent
ASAR_SHA256 = "387ad9454269ccd5da65b3f3aa7cea0682d3f0710eec3fcd30b0e1a42a2540bd"
PKG_SHA512 = "zxeuSFM9TveM7b5XofweJALCtm/tGYV9HZzdbf7Uf+kBxIlUyz24/EHaGRjB0dsmmfDQl2ETz7AWwJ15lhSnpw=="
NAMES = {
    "chevron": "file-tree-icon-chevron",
    "plain-file": "file-tree-icon-file",
    **{kind: f"file-tree-builtin-{kind}" for kind in """
        astro babel bash biome bootstrap browserslist bun c claude cpp css database
        default docker eslint font git go graphql html image javascript json markdown
        mcp nextjs npm oxc postcss prettier python react ruby rust sass stylelint svelte svg
        svgo swift table tailwind terraform text typescript vite vscode vue wasm
        webpack yml zig zip
    """.split()},
}


def bundle(asar):
    with asar.open("rb") as stream:
        if hashlib.file_digest(stream, "sha256").hexdigest() != ASAR_SHA256:
            raise ValueError("reference archive SHA-256 differs")
        stream.seek(0)
        prefix, header, payload, length = struct.unpack("<4I", stream.read(16))
        if prefix != 4 or header != payload + 4 or length > payload - 4:
            raise ValueError("invalid ASAR header")
        files = json.loads(stream.read(length))["files"]
        for directory in ("apps", "server", "dist", "client", "assets"):
            files = files[directory]["files"]
        [(member, entry)] = [(n, v) for n, v in files.items() if re.fullmatch(r"pierre-icons-[-\w]+\.js", n)]
        stream.seek(8 + header + int(entry["offset"]))
        raw = stream.read(entry["size"])
        if len(raw) != entry["size"] or hashlib.sha256(raw).hexdigest() != entry["integrity"]["hash"]:
            raise ValueError("sprite module failed member integrity")
        return member, raw.decode("utf-8")


def select(js, symbol):
    results = re.findall(fr'<symbol id="{re.escape(symbol)}"[^>]*>.*?</symbol>', js, re.S)
    if len(results) != 1:
        raise ValueError(f"expected one {symbol}, got {len(results)}")
    node = ET.fromstring(results[0])
    if node.tag != "symbol" or node.attrib != {"id": symbol, "viewBox": "0 0 16 16"}:
        raise ValueError(f"unsupported symbol viewBox: {symbol}")
    for layer in node:
        if layer.tag == "defs" and symbol == "file-tree-builtin-nextjs":
            continue
        fill = layer.attrib.get("fill", "").casefold()
        if (layer.tag != "path" or (fill != "currentcolor" and not (symbol == "file-tree-builtin-nextjs" and fill == "url(#a)"))
            or not set(layer.attrib) <= {"d", "fill", "fill-rule", "clip-rule", "class", "opacity"}):
            raise ValueError(f"unsupported path in {symbol}: {layer.attrib}")
        if layer.attrib.get("fill-rule", "nonzero") not in ("nonzero", "evenodd"):
            raise ValueError(f"invalid fill rule in {symbol}")
    return node


def layers_to_rust(element):
    result = []
    for layer in element:
        if layer.tag == "defs":
            continue
        pen = RecordingPen()
        data = layer.attrib["d"]
        if element.attrib["id"] == "file-tree-builtin-svelte":
            # This source interleaves a closed single segment with real
            # subpaths. It has zero fill area and leaves the same point.
            data = data.replace("zl3.36-2.08z", "z")
        parse_path(data, pen)
        commands = []
        for operation, pts in pen.value:
            if operation == "endPath":
                continue
            if operation == "closePath":
                commands.append("Z")
                continue
            short = {"moveTo": "M", "lineTo": "L", "curveTo": "C", "qCurveTo": "Q"}[operation]
            commands.append(short + "(" + ", ".join(f"{n:.6f}" for point in pts for n in point) + ")")
        opacity = float(layer.attrib.get("opacity", "1"))
        even = str(layer.attrib.get("fill-rule") == "evenodd").lower()
        if layer.attrib["fill"] == "url(#a)":
            defs = element.find("defs")
            gradient = defs.find("linearGradient") if defs is not None else None
            if (gradient is None or gradient.attrib.get("id") != "a"
                or gradient.attrib.get("gradientUnits") != "userSpaceOnUse"
                or [(stop.tag, stop.attrib) for stop in gradient] != [
                    ("stop", {"stop-color": "currentColor"}),
                    ("stop", {"offset": "1", "stop-color": "currentColor", "stop-opacity": "0"}),
                ]):
                raise ValueError("unexpected pinned Next.js linear fade")
            points = ", ".join(f"{float(gradient.attrib[k]):.6f}" for k in ("x1", "y1", "x2", "y2"))
            start = f"            Layer::linear_fade([{points}], &[\n"
        else:
            start = f"            Layer::new({opacity:.6f}, {even}, &[\n"
        result.append(start + "".join(f"                {op},\n" for op in commands) + "            ]),")
    return result


def fixed_table(module, name):
    table = module.split(f"const {name} = {{", 1)[1].split("};", 1)[0]
    return {
        (quoted or key).lower(): token
        for quoted, key, token in re.findall(r'^\s*(?:"([^"]+)"|([A-Za-z0-9_]+)):\s*"([\w-]+)"[,]?\s*$', table, re.M)
    }


def colors(css):
    values = {tag: (light, dark) for tag, light, dark in re.findall(
        r"--trees-icon-([\w-]+): light-dark\((#[0-9a-f]{6}), (#[0-9a-f]{6})\);", css
    )}
    tokens = dict(re.findall(
        r"--trees-file-icon-color-([\w-]+): var\(--trees-file-icon-color, var\(--trees-icon-([\w-]+)\)\);", css
    ))
    return {kind: values[tokens[kind]] for kind in NAMES if kind in tokens}


def rust_token_map(fn, lookup):
    out = [
        "#[rustfmt::skip]",
        f"pub(super) fn {fn}(value: &str) -> Option<&'static str> {{",
        "    Some(match value {",
    ]
    out += [
        f'        "{key}" => "{kind if kind in NAMES else "default"}",'
        for key, kind in sorted(lookup.items())
    ]
    return out + ["        _ => return None,", "    })", "}", ""]


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("asar", type=Path)
    parser.add_argument("npm", type=Path)
    parser.add_argument("--check", action="store_true")
    options = parser.parse_args()
    contents = options.npm.read_bytes()
    if base64.b64encode(hashlib.sha512(contents).digest()).decode() != PKG_SHA512:
        raise ValueError("Pierre package does not match the pinned lockfile")
    with tarfile.open(options.npm, "r:gz") as archive:
        license_text = archive.extractfile("package/LICENSE.md").read()
        notice = archive.extractfile("package/NOTICE.md").read()
        resolver = archive.extractfile("package/dist/builtInIcons.js").read().decode()
        style = archive.extractfile("package/dist/style.js").read().decode()
    filename, js = bundle(options.asar)
    out = {
        "LICENSES/Pierre-Trees-Apache-2.0.txt": license_text,
        "LICENSES/Pierre-Trees-NOTICE.txt": notice,
    }
    rust = [
        "// @generated from the pinned artifact by scripts/export-pierre-file-icons.py.",
        "use super::{",
        "    Layer,",
        "    Segment::{C, L, M, Q, Z},",
        "};",
        "#[rustfmt::skip]",
        "pub(super) fn layers(name: &str) -> Option<&'static [Layer]> {",
        "    Some(match name {",
    ]
    for short, symbol in sorted(NAMES.items()):
        node = select(js, symbol)
        svg = ET.Element("svg", {"xmlns": "http://www.w3.org/2000/svg", "viewBox": "0 0 16 16"})
        svg.extend(node)
        ET.indent(svg, space="  ")
        out[f"assets/icons/pierre/{short}.svg"] = (
            f"<!-- {filename} :: {symbol}; @pierre/trees 1.0.0-beta.6. -->\n"
            + ET.tostring(svg, encoding="unicode") + "\n"
        ).encode()
        layers = layers_to_rust(node)
        rust += [f'        "{short}" => {{', f"            static LAYERS: [Layer; {len(layers)}] = ["]
        rust += layers + ["            ];", "            &LAYERS", "        }"]
    rust += ["        _ => return None,", "    })", "}", ""]
    file_names = fixed_table(resolver, "BUILT_IN_FILE_NAME_TOKENS")
    file_names.update({"package.json": "npm", "tsconfig.json": "typescript", "agents.md": "default",
                       "pnpm-lock.yaml": "default", "pnpm-workspace.yaml": "default"})
    extensions = fixed_table(resolver, "BUILT_IN_FILE_EXTENSION_TOKENS")
    extensions.update(fixed_table(resolver, "COMPLETE_EXTENSION_OVERRIDES"))
    extensions.update({k: "default" for k in "csv tsv rtf doc docx odt xls xlsx ods ppt pptx odp pdf epub cs csx dart diff patch ex exs hs lhs java kt kts lua luau php ps1 psm1 psd1 r scala toml xml xsd xsl xslt".split()})
    extensions.update({"heic": "image", "heif": "image"})
    rust += rust_token_map("filename", file_names)
    rust += rust_token_map("extension", extensions)
    rust += ["#[rustfmt::skip]", "pub(super) fn tone(name: &str) -> Option<([u8; 3], [u8; 3])> {",
             "    Some(match name {"]
    for name, (light, dark) in sorted(colors(style).items()):
        def chan(rgb):
            return "[" + ", ".join(str(int(rgb[i:i+2],16)) for i in (1,3,5)) + "]"
        rust.append(f'        "{name}" => ({chan(light)}, {chan(dark)}),')
    rust += ["        _ => return None,", "    })", "}", ""]
    out["src/pierre_tree_icons_generated.rs"] = "\n".join(rust).encode()
    for name, contents in out.items():
        path = ROOT / name
        if options.check:
            if path.read_bytes() != contents:
                raise ValueError(f"stale Pierre output: {name}")
        else:
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_bytes(contents)
    print(f"Verified {len(NAMES)} Pierre glyphs with exact pinned package notices.")


if __name__ == "__main__":
    main()
