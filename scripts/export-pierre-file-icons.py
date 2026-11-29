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


CUSTOMS = {
    f"t3-{kind}": f"t3-file-icon-{kind}" for kind in """
    video agents pnpm diff xml pdf word spreadsheet slides epub csharp dart elixir
    haskell java kotlin lua php powershell r scala toml
    """.split()
}
CUSTOMS["t3-loading"] = "t3-tree-icon-loading"
NAMES.update(CUSTOMS)


def custom_definition(js, symbol):
    raw = re.findall(fr'<symbol id="{re.escape(symbol)}"[^>]*>.*?</symbol>', js, re.S)
    if len(raw) != 1:
        raise ValueError(f"expected one custom SVG {symbol}")
    doc_colors = dict(re.findall(
        r'"(t3-file-icon-[a-z]+)":\x60(light-dark\(#[0-9a-f]{6}, #[0-9a-f]{6}\))\x60', js
    ))
    def expand(match):
        return doc_colors[match.group(1)]
    authored = re.sub(
        r"\$\{[A-Za-z]+\[\x60(t3-file-icon-[a-z]+)\x60\]\}", expand, raw[0]
    )
    result = ET.fromstring(authored)
    size = result.attrib["viewBox"].split()
    if size not in (["0","0","24","24"], ["0","0","32","32"]):
        raise ValueError(f"unknown custom viewBox {symbol}: {size}")
    if "${" in authored:
        raise ValueError(f"unexpanded CSS token in {symbol}")
    return result


def custom_paints(element, inherited=None):
    allowed = {"fill", "stroke", "stroke-width", "stroke-linecap", "stroke-linejoin",
               "style", "fill-rule", "clip-rule", "opacity"}
    for child in element:
        attributes = dict(inherited or {})
        attributes.update({k:v for k,v in child.attrib.items() if k in allowed})
        own = {k:v for k,v in child.attrib.items() if k not in allowed}
        if style := attributes.pop("style", None):
            key,value = (v.strip() for v in style.split(":",1))
            if key not in ("fill", "stroke"):
                raise ValueError(f"unexpected SVG style: {style}")
            attributes[key] = value
        if child.tag == "g" and not own:
            yield from custom_paints(child, attributes)
            continue
        if child.tag == "path" and set(own) == {"d"}:
            path = own["d"]
        elif child.tag == "rect" and set(own) == {"x","y","width","height","rx"}:
            x,y,w,h,r = (float(own[k]) for k in ("x","y","width","height","rx"))
            arc = f"a{r} {r} 0 0 1"
            path = f"M{x+r} {y}h{w-2*r}{arc} {r} {r}v{h-2*r}{arc} {-r} {r}h{2*r-w}{arc} {-r} {-r}v{2*r-h}{arc} {r} {-r}Z"
        else:
            raise ValueError(f"unexpected SVG element {child.tag}: {own}")
        fill, stroke = attributes.get("fill","none"), attributes.get("stroke","none")
        if (fill == "none") == (stroke == "none"):
            raise ValueError("custom path must use exactly one paint")
        paint = stroke if stroke != "none" else fill
        if paint.startswith("var(--document-icon-stroke, ") and paint.endswith(")"):
            paint = paint.removeprefix("var(--document-icon-stroke, ")[:-1]
        if paint.lower() == "currentcolor":
            tone = "None"
        elif hex_color := re.fullmatch(r"#[0-9a-fA-F]{6}", paint):
            tone = f"Some([{rgba_hex(hex_color[0])}, {rgba_hex(hex_color[0])}])"
        elif pair := re.fullmatch(r"light-dark\((#[a-f0-9]{6}), (#[a-f0-9]{6})\)", paint):
            tone = f"Some([{rgba_hex(pair[1])}, {rgba_hex(pair[2])}])"
        else:
            raise ValueError(f"unexpected SVG paint {paint}")
        width = float(attributes["stroke-width"]) if stroke != "none" else 0.0
        round_cap = str(attributes.get("stroke-linecap") == "round").lower()
        round_join = str(attributes.get("stroke-linejoin") == "round").lower()
        even = str(attributes.get("fill-rule") == "evenodd").lower()
        alpha = float(attributes.get("opacity", "1"))
        yield path, f"Layer::custom({alpha:.6f}, {even}, {width:.6f}, {round_cap}, {round_join}, {tone},"


def rgba_hex(rgb):
    return "["+", ".join(str(int(rgb[i:i+2],16)) for i in (1,3,5))+"]"


def path_commands(data):
    pen = RecordingPen()
    parse_path(data, pen)
    result = []
    for operation, pts in pen.value:
        if operation == "endPath":
            continue
        if operation == "closePath":
            result.append("Z")
            continue
        short = {"moveTo": "M", "lineTo": "L", "curveTo": "C", "qCurveTo": "Q"}[operation]
        result.append(short + "(" + ", ".join(f"{n:.6f}" for point in pts for n in point) + ")")
    return result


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
        transform = layer.attrib.get("transform")
        if transform is None:
            parse_path(data, pen)
        else:
            # Only the two known search arrows have a transform, and only
            # exact quarter-turns about their source viewBox center are legal.
            from fontTools.pens.transformPen import TransformPen
            clockwise = (0, 1, -1, 0, 16, 0)
            counter = (0, -1, 1, 0, 0, 16)
            rotation = {"rotate(90 8 8)": clockwise, "rotate(-90 8 8)": counter}.get(transform)
            if rotation is None:
                raise ValueError("unexpected pinned search-arrow transform")
            parse_path(data, TransformPen(pen, rotation))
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
    icon_sizes = {}
    for short, symbol in sorted(NAMES.items()):
        custom = short in CUSTOMS
        node = custom_definition(js, symbol) if custom else select(js, symbol)
        svg = ET.Element("svg", {"xmlns": "http://www.w3.org/2000/svg", "viewBox": node.attrib["viewBox"]})
        svg.extend(node)
        ET.indent(svg, space="  ")
        source = "pinned T3 custom icon; see project notices" if custom else "@pierre/trees 1.0.0-beta.6"
        icon_sizes[short] = int(node.attrib["viewBox"].split()[2])
        out[f"assets/icons/pierre/{short}.svg"] = (
            f"<!-- {filename} :: {symbol}; {source}. -->\n"
            + ET.tostring(svg, encoding="unicode") + "\n"
        ).encode()
        layers = [
            f"            {op} &[\n" +
            "".join(f"                {c},\n" for c in path_commands(data)) + "            ]),"
            for data, op in custom_paints(node)
        ] if custom else layers_to_rust(node)
        rust += [f'        "{short}" => {{', f"            static LAYERS: [Layer; {len(layers)}] = ["]
        rust += layers + ["            ];", "            &LAYERS", "        }"]
    rust += ["        _ => return None,", "    })", "}", ""]
    file_names = fixed_table(resolver, "BUILT_IN_FILE_NAME_TOKENS")
    file_names.update({"package.json": "npm", "tsconfig.json": "typescript", "agents.md": "t3-agents",
                       "pnpm-lock.yaml": "t3-pnpm", "pnpm-workspace.yaml": "t3-pnpm"})
    extensions = fixed_table(resolver, "BUILT_IN_FILE_EXTENSION_TOKENS")
    extensions.update(fixed_table(resolver, "COMPLETE_EXTENSION_OVERRIDES"))
    custom_extensions = {
        "video": "avi m4v mkv mov mp4 ogv webm", "pdf": "pdf",
        "word": "doc docx odt rtf", "spreadsheet": "xls xlsx ods csv tsv",
        "slides": "ppt pptx odp", "epub": "epub", "csharp": "cs csx",
        "dart": "dart", "diff": "diff patch", "elixir": "ex exs",
        "haskell": "hs lhs", "java": "java", "kotlin": "kt kts", "lua": "lua luau",
        "php": "php", "powershell": "ps1 psm1 psd1", "r": "r",
        "scala": "scala", "toml": "toml", "xml": "xml xsd xsl xslt",
    }
    for kind, suffixes in custom_extensions.items():
        extensions.update({extension: f"t3-{kind}" for extension in suffixes.split()})
    extensions.update({"heic": "image", "heif": "image"})
    rust.extend(["#[rustfmt::skip]", "pub(super) fn intrinsic_size(name: &str) -> f32 {",
                 "    match name {"])
    for extent in sorted(set(icon_sizes.values()) - {16}):
        group = " | ".join(f'"{name}"' for name, size in icon_sizes.items() if size == extent)
        rust.append(f"        {group} => {extent}.0,")
    rust.extend(["        _ => 16.0,", "    }", "}", ""])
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
