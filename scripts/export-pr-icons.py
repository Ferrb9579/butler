#!/usr/bin/env python3
"""Export PR panel and chat glyphs from the exact Lucide package locked by T3 Code.

Usage: python3 scripts/export-pr-icons.py /path/to/lucide-react-0.564.0.tgz [--check]
Requires FontTools 4.61.1. Reads only literal SVG geometry and never runs package JS.
"""

import argparse
import base64
import hashlib
import json
from pathlib import Path
import re
from runpy import run_path
import tarfile

ROOT = Path(__file__).resolve().parent.parent
DIGEST = "JJ8GVTQqFwuliifD48U6+h7DXEHdkhJ/E87kksGByII3qHxtPciVb8T8woQONHBQgHVOl7rSMrrip3SeVNy7Fg=="
SETS = {
    "pull-request": (
        "src/pr_icons_generated.rs",
        (
            "git-merge",
            "git-pull-request",
            "git-pull-request-closed",
            "git-pull-request-draft",
            "link-2",
            "pen-line",
            "unlink-2",
            "users",
            "arrow-up-down",
            "gauge",
            "trending-down",
            "trending-up",
        ),
    ),
    "chat": (
        "src/chat_icons_generated.rs",
        (
            "alarm-clock",
            "alarm-clock-off",
            "bell",
            "bookmark",
            "brain",
            "bug",
            "circle-check",
            "circle-dashed",
            "circle-dot",
            "clock",
            "corner-up-right",
            "ellipsis",
            "file-text",
            "git-fork",
            "hammer",
            "hash",
            "image",
            "list-checks",
            "mail-open",
            "square",
            "timer",
            "list-plus",
            "list-todo",
            "message-circle",
            "message-circle-question-mark",
            "minimize-2",
            "moon",
            "panel-bottom",
            "panel-right",
            "pin",
            "pin-off",
            "play",
            "reply",
            "rotate-ccw",
            "shield",
            "shield-question-mark",
            "star",
            "sun",
            "zap",
        ),
    ),
}


def main():
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("package", type=Path)
    cli.add_argument("--check", action="store_true")
    args = cli.parse_args()
    with args.package.open("rb") as source:
        if base64.b64encode(hashlib.file_digest(source, "sha512").digest()).decode() != DIGEST:
            raise ValueError("Lucide archive does not match the T3 Code pnpm lockfile")

    exporter = run_path(str(ROOT / "scripts/export-reference-icons.py"))
    outputs = {}
    count = 0
    with tarfile.open(args.package, "r:gz") as archive:
        for folder, (module, names) in SETS.items():
            icons = {}
            for name in names:
                path = f"package/dist/esm/icons/{name}.js"
                member = archive.getmember(path)
                if not member.isfile() or member.size > 4096:
                    raise ValueError(f"unexpected icon module: {path}")
                raw = archive.extractfile(member).read().decode("utf-8")
                match = re.search(r"const __iconNode = (\[.*?\]);", raw, re.S)
                if not match or f'createLucideIcon("{name}", __iconNode)' not in raw:
                    raise ValueError(f"missing literal geometry: {name}")
                raw_nodes = re.sub(r"([,{]\s*)([A-Za-z][A-Za-z0-9]*):", r'\1"\2":', match[1])
                nodes = [(tag, {k: v for k, v in attrs.items() if k != "key"})
                         for tag, attrs in json.loads(raw_nodes)]
                if not nodes:
                    raise ValueError(f"empty geometry: {name}")
                icons[name] = nodes
                outputs[ROOT / f"assets/icons/{folder}/{name}.svg"] = exporter["svg"](name, nodes)
            outputs[ROOT / module] = exporter["rust"](icons).replace(
                "scripts/export-reference-icons.py", "scripts/export-pr-icons.py", 1
            )
            count += len(icons)
    for path, data in outputs.items():
        if args.check:
            if path.read_bytes() != data.encode():
                raise ValueError(f"changed export: {path.relative_to(ROOT)}")
        else:
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_bytes(data.encode())
    print(f"Verified {count} glyph exports.")


if __name__ == "__main__":
    main()
