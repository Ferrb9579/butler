#!/usr/bin/env python3
"""Create a disposable >1 MiB content-search fixture and verify Git fallback.
This is a source-level check, not a native T3/Butler screenshot verdict.
"""
import json
import os
from pathlib import Path
import subprocess
import tempfile

LIMIT = 1024 * 1024
BEFORE = (b"A" * 127 + b"\n") * 8192
SHORT = b"Amber control inside the short source file\n"
DEEP = b"Obsidian needle beyond\n"
TRAILING = b"Ordinary trailing source line\n" * 64


def seeded(root):
    root.mkdir(mode=0o700)
    (root / "src").mkdir(mode=0o700)
    (root / "src/control.txt").write_bytes(SHORT)
    (root / "src/beyond.txt").write_bytes(BEFORE + DEEP + TRAILING)
    assert len(BEFORE) == LIMIT
    assert BEFORE.count(b"\n") == 8192
    assert DEEP not in (root / "src/beyond.txt").read_bytes()[:LIMIT]


def git(root, args):
    env = {
        "PATH": os.environ.get("PATH", "/usr/bin"),
        "HOME": str(root.parent),
        "GIT_CONFIG_NOSYSTEM": "1",
        "GIT_CONFIG_GLOBAL": "/dev/null",
        "GIT_TERMINAL_PROMPT": "0",
        "GIT_ALLOW_PROTOCOL": "",
        "GIT_OPTIONAL_LOCKS": "0",
        "LC_ALL": "C",
    }
    return subprocess.run(
        ["git", "-c", "credential.helper=", "-c", "core.hooksPath=/dev/null", *args],
        cwd=root, env=env, check=True, capture_output=True, timeout=15
    ).stdout


def reference_git_grep(root, text):
    # Pinned T3 WorkspaceSearchIndex.runGitGrep literal route, apart from
    # the test harness's network, hooks and credentials restrictions.
    return git(root, [
        "-c", "core.quotePath=false", "-c", "core.fsmonitor=false",
        "grep", "--untracked", "--no-color", "-I", "-n", "-z", "-m", "100", "-i", "-F", "-e", text,
    ])


def main():
    with tempfile.TemporaryDirectory(prefix="butler-large-file-parity-") as tmp:
        root = Path(tmp) / "workspace"
        seeded(root)
        git(root, ["init", "--quiet"])
        control = reference_git_grep(root, "Amber control")
        deep = reference_git_grep(root, "Obsidian needle")
        assert control == b"src/control.txt\x001\x00" + SHORT
        assert deep == b"src/beyond.txt\x008193\x00" + DEEP
        print(json.dumps({
            "reference": "pinned Git fallback argv checked on a synthetic Git worktree",
            "control_line": 1,
            "deep_line": 8193,
            "deep_marker_byte_offset": len(BEFORE),
            "actual_t3_app": "not tested",
            "preview_reveal": "not tested",
        }))


if __name__ == "__main__":
    main()
