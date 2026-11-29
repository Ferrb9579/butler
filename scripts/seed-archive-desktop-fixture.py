#!/usr/bin/env python3
"""Create matching archived synthetic threads from the pinned T3 release-smoke DB."""
import datetime as dt
import hashlib
import json
from pathlib import Path
import sqlite3
import sys
import uuid

PIN = "e65f15f89a847a264cf4366cd7bcdc31cef1d5fbfd07707ed497cc0f045357b5"
THREAD = "launch-check-thread"
PROJECT = "launch-check-project"
TITLE = "Release launch check"


def utc_ms(value):
    return int(dt.datetime.fromisoformat(value.replace("Z", "+00:00")).timestamp() * 1000)


def main():
    source, root = (Path(p).resolve(strict=True) for p in sys.argv[1:])
    data = source.read_bytes()
    if hashlib.sha256(data).hexdigest() != PIN or not root.is_dir():
        raise ValueError("Pinned synthetic input or fixture directory did not verify")
    project = root / "project"
    project.mkdir(mode=0o700)
    now = dt.datetime.now(dt.timezone.utc).isoformat(timespec="milliseconds").replace("+00:00", "Z")
    target = root / "t3-archive-panel" / "t3-code" / "userdata" / "statev2.sqlite"
    target.parent.mkdir(mode=0o700, parents=True)
    with target.open("xb") as new:
        new.write(data)
    with sqlite3.connect(target.as_uri() + "?mode=rw", uri=True) as db:
        rows = db.execute(
            "SELECT title, created_at, payload_json FROM orchestration_v2_projection_threads "
            "WHERE thread_id = ? AND project_id = ? AND archived_at IS NULL AND deleted_at IS NULL",
            (THREAD, PROJECT),
        ).fetchall()
        if len(rows) != 1 or rows[0][0] != TITLE:
            raise ValueError("Pinned fixture no longer has one active synthetic thread")
        _, created, raw = rows[0]
        obj = json.loads(raw)
        if obj["archivedAt"] is not None or obj["createdAt"] != created or utc_ms(now) < utc_ms(created):
            raise ValueError("Synthetic archive timestamps did not verify")
        obj["archivedAt"] = now
        result = db.execute(
            "UPDATE orchestration_v2_projection_threads SET archived_at = ?, payload_json = ? "
            "WHERE thread_id = ? AND project_id = ? AND archived_at IS NULL",
            (now, json.dumps(obj, separators=(",", ":")), THREAD, PROJECT),
        )
        if result.rowcount != 1:
            raise ValueError("Failed to seed the exact projection")
        result = db.execute(
            "UPDATE projection_threads SET archived_at = ? WHERE thread_id = ? AND project_id = ? "
            "AND archived_at IS NULL AND deleted_at IS NULL", (now, THREAD, PROJECT),
        )
        if result.rowcount != 1:
            raise ValueError("Failed to mirror the synthetic archive in the legacy projection")
        result = db.execute(
            "UPDATE projection_projects SET workspace_root = ? WHERE project_id = ? "
            "AND workspace_root = '/tmp/t3-launch-check-workspace' AND deleted_at IS NULL",
            (str(project), PROJECT),
        )
        if result.rowcount != 1:
            raise ValueError("Synthetic project route did not verify")
    profile = root / "butler-archive-panel" / "state" / "butler"
    (profile / "threads").mkdir(mode=0o700, parents=True)
    (profile / "onboarding").write_text("butler-onboarding-complete-v1\n", encoding="utf-8")
    (profile / "local-projects").write_text(f'{project}\ntitle\t"Launch Check"\n', encoding="utf-8")
    key = "a0142a87-8050-43fc-9d39-038947dff1aa"
    (profile / "threads" / f"{key}.json").write_text(json.dumps([2, {
        "id": key,
        "workspace": {"Local": str(project)},
        "prompt": "Does the release open?",
        "reply": "The release opens and shows this thread.",
        "follow_ups": [],
        "title": TITLE,
        "created_at_millis": utc_ms(created),
        "archived_at_millis": utc_ms(now),
        "archive_version": str(uuid.uuid5(uuid.NAMESPACE_OID, "butler-native-archive-fixture")),
    }]), encoding="utf-8")


if __name__ == "__main__":
    main()
