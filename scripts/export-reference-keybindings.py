#!/usr/bin/env python3
"""Read the pinned T3 sources as text. Do not execute upstream code."""
import json
import re
import subprocess
import sys
from pathlib import Path

PIN = "59651c1761f6c63e9b6056839067066968e6a406"
root = Path(sys.argv[1]).resolve()
out = Path(sys.argv[2])
assert subprocess.check_output(["git", "-C", root, "rev-parse", "HEAD"], text=True).strip() == PIN
shared = (root / "packages/shared/src/keybindings.ts").read_text()
contract = (root / "packages/contracts/src/keybindings.ts").read_text()
logic = (root / "apps/web/src/components/settings/KeybindingsSettings.logic.ts").read_text()
block = shared.split("export const DEFAULT_KEYBINDINGS:")[1].split("];", 1)[0]
labels = dict(re.findall(r'"([^"]+)": msg\("([^"]+)"\)', logic))
explicit = list(re.finditer(r'\{\s*key:\s*"([^"]+)",\s*command:\s*"([^"]+)"(?:,\s*when:\s*"([^"]+)")?,?\s*\}', block))
assert len(explicit) == block.count('key: "') and len(explicit) > 60
rules = [(match.start(), 0, *match.groups(default="")) for match in explicit]
for name, label, when in [
    ("THREAD_JUMP_KEYBINDING_COMMANDS", "Thread: Jump: ", "!modelPickerOpen && isDesktop"),
    ("MODEL_PICKER_JUMP_KEYBINDING_COMMANDS", "Model Picker: Jump: ", "modelPickerOpen && isDesktop"),
]:
    assert f"...{name}.map" in block
    values = re.findall(r'"([^"]+)"', contract.split(f"export const {name} = [")[1].split("]", 1)[0])
    start = block.index(f"...{name}.map")
    for i, command in enumerate(values, 1):
        rules.append((start, i, f"mod+{i}", command, when))
        labels[command] = f"{label}{i}"
sorted_rules = [row[2:] for row in sorted(rules)]
assert len(sorted_rules) == len(set(sorted_rules))
mapped = {
    "Navigation": {"sidebar", "rightPanel", "commandPalette", "filePicker", "projectSearch", "editor"},
    "Threads": {"thread", "chat", "pullRequest"},
    "Composer": {"composer", "modelPicker"},
    "Terminal": {"terminal"},
    "Preview & diff": {"preview", "diff"},
    "Appearance": {"theme", "appearance", "themeEditor"},
    "Project scripts": {"script"},
}
group_order = list(mapped) + ["Other"]
usage = ["usage.open","usage.cost","usage.tokens","usage.limits","usage.period.day","usage.period.week","usage.period.month","usage.period.quarter"]
records = []
for rank, (key, command, when) in enumerate(sorted_rules):
    prefix = command.split(".")[0]
    group = next((title for title, values in mapped.items() if prefix in values), "Other")
    records.append((group, labels[command], command, key, when, rank))
records.sort(key=lambda row: (group_order.index(row[0]), "usage.cost" if row[2] in usage else row[2].lower(), usage.index(row[2]) if row[2] in usage else -1, row[3]))
out.write_text("// Generated from T3 Code " + PIN + "\n// scripts/export-reference-keybindings.py. UI-sorted catalog with original dispatch rank.\n\n#[rustfmt::skip]\npub(super) const DEFAULTS: &[super::RowData] = &[\n"
    + "".join("    super::RowData { group: %s, title: %s, command: %s, key: %s, when: %s, rank: %s },\n" % tuple(json.dumps(v,ensure_ascii=False) for v in row) for row in records)
    + "];\n")
print(len(records))
