#!/usr/bin/env python3
"""Write crates/code/code-colors.json: what T3 Code v0.1.11 paints each piece of code.

usage: export-code-colors.py PIERRE_THEME_DIR

Scopes and colors come from @pierre/theme 2.0.0 (pierre-light and pierre-dark).
The light ones are darkened the way T3's readableSyntaxTheme.ts does it.
Two choices follow @pierre/highlights 0.5.1, which T3 uses for these themes:
operators are blue, and words such as `fn` and `let` stay keywords.
"""
import json
import pathlib
import sys

FURTHER = {"#1ca1c7", "#636363", "#1a85d4"}


def light_enough(rgb):
    def channel(value):
        value /= 255
        return value / 12.92 if value <= 0.03928 else ((value + 0.055) / 1.055) ** 2.4

    red, green, blue = map(channel, rgb)
    return 0.74 / (0.2126 * red + 0.7152 * green + 0.0722 * blue + 0.05)


def readable(color):
    rgb = [int(color[at : at + 2], 16) for at in (1, 3, 5)]
    least = 6 if color in FURTHER else 4.5
    while light_enough(rgb) < least:
        rgb = [int(value * 0.96) for value in rgb]
    return "#" + "".join(f"{value:02x}" for value in rgb)


def rules(directory, name):
    theme = json.loads((directory / "themes" / f"pierre-{name}.json").read_text())
    for rule in theme["tokenColors"]:
        color = rule["settings"].get("foreground")
        if color:
            scopes = rule["scope"]
            yield ([scopes] if isinstance(scopes, str) else scopes), color.lower()


def main():
    directory = pathlib.Path(sys.argv[1])
    out = []
    for (scopes, day), (same, night) in zip(
        rules(directory, "light"), rules(directory, "dark"), strict=True
    ):
        assert scopes == same
        if scopes == ["keyword.operator"]:
            day = night = "#08c0ef"
        if "entity.name.type" in scopes:
            scopes = [scope for scope in scopes if scope != "storage.type"]
        out.append({"scope": ", ".join(scopes), "light": readable(day), "dark": night})
    lines = ",\n".join(json.dumps(rule) for rule in out)
    pathlib.Path("crates/code/code-colors.json").write_text(f"[\n{lines}\n]\n")


main()
