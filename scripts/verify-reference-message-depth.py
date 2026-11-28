#!/usr/bin/env python3
"""Verify both candidate hits in a copied, pinned T3 v0.1.11 FTS fixture.

This tests source-equivalent SQLite eligibility and index lookup, not the
Electron UI, its secondary ranking, or the orchestration navigation route.
"""
import datetime as dt
import hashlib
import json
import pathlib
import sqlite3
import sys

PIN = "e65f15f89a847a264cf4366cd7bcdc31cef1d5fbfd07707ed497cc0f045357b5"
PRIMARY = "launch-check-project"
SECONDARY = "rank-51-archive-project"
TEMPLATE = "launch-check-other"
THREADS = "orchestration_v2_projection_threads"
MESSAGES = "orchestration_v2_projection_messages"
SOURCE = "orchestration_v2_message_search"
PHRASES = {50: "ivory compass", 51: "sandstone prism"}


def insert(db, table, row):
    cols = ",".join(row)
    values = ",".join("?" for _ in row)
    db.execute(f"INSERT INTO {table} ({cols}) VALUES ({values})", tuple(row.values()))


def fixture(source, output):
    with source.open("rb") as handle:
        if hashlib.file_digest(handle, "sha256").hexdigest() != PIN:
            raise ValueError("Expected the pinned T3 desktop-launch statev2.sqlite fixture")
    # No preexisting destination or symlink is accepted.
    with output.open("xb"):
        pass
    with sqlite3.connect(source.resolve().as_uri() + "?mode=ro", uri=True) as original:
        with sqlite3.connect(output) as db:
            original.backup(db)
            db.row_factory = sqlite3.Row
            project = dict(db.execute(
                "SELECT * FROM projection_projects WHERE project_id=?", (PRIMARY,)
            ).fetchone())
            project.update(
                project_id=SECONDARY, title="Archive Project",
                workspace_root="/tmp/t3-rank51-archive-workspace",
            )
            insert(db, "projection_projects", project)
            thread = dict(db.execute(
                f"SELECT * FROM {THREADS} WHERE thread_id=?", (TEMPLATE,)
            ).fetchone())
            for index in range(1, 52):
                thread_id = f"older-message-fixture-{index:02d}"
                project_id = SECONDARY if index == 51 else PRIMARY
                title = f"Saved thread {index}"
                timestamp = (
                    dt.datetime(2026, 11, 1, tzinfo=dt.timezone.utc)
                    + dt.timedelta(minutes=52 - index)
                ).isoformat(timespec="milliseconds").replace("+00:00", "Z")
                payload = json.loads(thread["payload_json"])
                payload.update(
                    id=thread_id, projectId=project_id, title=title,
                    createdAt=timestamp, updatedAt=timestamp,
                )
                payload["lineage"]["rootThreadId"] = thread_id
                insert(db, THREADS, {
                    **thread, "thread_id": thread_id, "project_id": project_id, "title": title,
                    "created_at": timestamp, "updated_at": timestamp,
                    "payload_json": json.dumps(payload),
                })
                message_id = f"{thread_id}-assistant"
                text = (
                    f"The {PHRASES[index]} is in the reply."
                    if index in PHRASES else "An ordinary fixture reply."
                )
                insert(db, MESSAGES, {
                    "message_id": message_id, "thread_id": thread_id, "run_id": None,
                    "node_id": None, "role": "assistant", "streaming": 0,
                    "created_at": timestamp, "updated_at": timestamp,
                    "payload_json": json.dumps({
                        "createdBy": "assistant", "creationSource": "server",
                        "id": message_id, "threadId": thread_id, "runId": None, "nodeId": None,
                        "role": "assistant", "text": text, "attachments": [],
                        "streaming": False, "createdAt": timestamp, "updatedAt": timestamp,
                    }),
                })
            ranks = {
                row["thread_id"]: rank
                for rank, row in enumerate(db.execute(
                    f"SELECT thread_id FROM {THREADS} ORDER BY updated_at DESC, thread_id",
                ), start=1)
            }
            for expected, phrase in PHRASES.items():
                # Same eligibility constraints and FTS text source as the
                # pinned ThreadSearch.messageHitsQuery for these clean fixtures.
                matches = db.execute(f"""
                    SELECT threads.thread_id, projects.title, json_extract(messages.payload_json, '$.text')
                      FROM {SOURCE}
                      JOIN {MESSAGES} AS messages ON messages.rowid = {SOURCE}.rowid
                      JOIN {THREADS} AS threads ON threads.thread_id = messages.thread_id
                      JOIN projection_projects AS projects ON projects.project_id = threads.project_id
                     WHERE {SOURCE} MATCH ?
                       AND threads.deleted_at IS NULL AND threads.archived_at IS NULL
                       AND projects.deleted_at IS NULL AND messages.streaming = 0
                       AND json_extract(threads.payload_json, '$.lineage.relationshipToParent') IS NOT 'subagent'
                       AND json_extract(threads.payload_json, '$.lineage.sideChat') IS NOT 1
                     ORDER BY {SOURCE}.rowid DESC LIMIT 2000
                """, (f'"{phrase}"',)).fetchall()
                if len(matches) != 1 or ranks[matches[0][0]] != expected or phrase not in matches[0][2]:
                    raise AssertionError(f"Expected only the message at recency rank {expected}")
                print(f"Pinned SQLite FTS: rank {expected}, {matches[0][1]}, phrase {phrase}")


if __name__ == "__main__":
    if len(sys.argv) != 3:
        raise SystemExit("usage: verify-reference-message-depth.py PINNED_STATE.sqlite NEW_OUTPUT.sqlite")
    fixture(*(pathlib.Path(value) for value in sys.argv[1:]))
