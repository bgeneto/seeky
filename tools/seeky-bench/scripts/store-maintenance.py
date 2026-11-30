#!/usr/bin/env python3
"""Idle maintenance and integrity gate for a Seeky data directory.

This is the out-of-process half of WP-8.2's maintenance story: the engine does
not yet run idle maintenance, so the release/soak procedure closes the app and
runs this script against the data directory. It never reads document content,
never prints a document path, and touches only ``seeky.db`` (plus the WAL file
SQLite manages).

What it does, in order:

1. refuses a data directory without ``seeky.db``;
2. runs ``PRAGMA quick_check`` (and ``integrity_check`` with ``--full``);
3. reports database, WAL, free-page, and row counts;
4. with ``--vacuum``, checkpoints the WAL (``TRUNCATE``) and runs ``VACUUM``,
   then repeats the integrity checks.

The exit code is 0 for a healthy store, 1 for an integrity failure, and 2 for a
usage or lock refusal, so CI and the 72 h soak can gate on it.

Usage:
    python tools/seeky-bench/scripts/store-maintenance.py --data-dir <dir>
    python tools/seeky-bench/scripts/store-maintenance.py --data-dir <dir> --full
    python tools/seeky-bench/scripts/store-maintenance.py --data-dir <dir> --vacuum --json

Refs: WP-8.2, SPEC-0006
"""

from __future__ import annotations

import argparse
import json
import sqlite3
import sys
from pathlib import Path

# Tables whose row count is meaningful and content-free.
COUNT_TABLES = ("files", "passages", "jobs", "generations")


def parse_args(argv: list[str]) -> argparse.Namespace:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument(
        "--data-dir",
        required=True,
        type=Path,
        help="Seeky data directory containing seeky.db",
    )
    parser.add_argument(
        "--full",
        action="store_true",
        help="run PRAGMA integrity_check as well as quick_check",
    )
    parser.add_argument(
        "--vacuum",
        action="store_true",
        help="checkpoint the WAL and VACUUM; the app must be closed",
    )
    parser.add_argument("--json", action="store_true", help="emit one JSON object")
    return parser.parse_args(argv)


def fail(code: int, message: str) -> None:
    print(f"store-maintenance: {message}", file=sys.stderr)
    raise SystemExit(code)


def page_stats(connection: sqlite3.Connection) -> dict[str, int]:
    page_size = connection.execute("PRAGMA page_size").fetchone()[0]
    page_count = connection.execute("PRAGMA page_count").fetchone()[0]
    free_pages = connection.execute("PRAGMA freelist_count").fetchone()[0]
    return {
        "page_size": int(page_size),
        "page_count": int(page_count),
        "free_pages": int(free_pages),
        "free_bytes": int(free_pages) * int(page_size),
    }


def integrity(connection: sqlite3.Connection, full: bool) -> dict[str, str]:
    results = {
        "quick_check": connection.execute("PRAGMA quick_check").fetchone()[0],
    }
    if full:
        results["integrity_check"] = connection.execute("PRAGMA integrity_check").fetchone()[0]
    return {name: str(value) for name, value in results.items()}


def counts(connection: sqlite3.Connection) -> dict[str, int]:
    existing = {
        row[0]
        for row in connection.execute(
            "SELECT name FROM sqlite_master WHERE type = 'table'"
        ).fetchall()
    }
    return {
        table: int(connection.execute(f"SELECT COUNT(*) FROM {table}").fetchone()[0])
        for table in COUNT_TABLES
        if table in existing
    }


def report(data_dir: Path, connection: sqlite3.Connection, full: bool) -> dict:
    db = data_dir / "seeky.db"
    wal = data_dir / "seeky.db-wal"
    return {
        "data_dir": str(data_dir),
        "database_bytes": db.stat().st_size if db.exists() else 0,
        "wal_bytes": wal.stat().st_size if wal.exists() else 0,
        "pages": page_stats(connection),
        "counts": counts(connection),
        "integrity": integrity(connection, full),
    }


def main(argv: list[str]) -> int:
    args = parse_args(argv)
    data_dir: Path = args.data_dir.resolve()
    database = data_dir / "seeky.db"
    if not database.is_file():
        fail(2, "no seeky.db in the data directory")

    try:
        connection = sqlite3.connect(
            f"file:{database}?mode=rw",
            uri=True,
            timeout=5.0,
            isolation_level=None,
        )
        connection.execute("PRAGMA busy_timeout = 5000")
        before = report(data_dir, connection, args.full)

        for name, value in before["integrity"].items():
            if value != "ok":
                print(json.dumps(before) if args.json else f"{name}: {value}")
                fail(1, f"{name} reported {value}")

        if args.vacuum:
            # An app that still holds the writer makes the checkpoint busy and
            # leaves uncheckpointed frames; refuse instead of compacting beneath
            # a live instance.
            busy, _log, _checkpointed = connection.execute(
                "PRAGMA wal_checkpoint(TRUNCATE)"
            ).fetchone()
            if busy:
                fail(2, "the store is in use; close Seeky and retry")
            connection.execute("VACUUM")
            # VACUUM rewrites the database through the WAL; checkpointing again
            # moves the compacted pages into the main file so the size measured
            # below is the compacted size.
            busy, _log, _checkpointed = connection.execute(
                "PRAGMA wal_checkpoint(TRUNCATE)"
            ).fetchone()
            if busy:
                fail(2, "the compacted WAL could not be checkpointed")

        after = report(data_dir, connection, args.full)
        connection.close()
    except sqlite3.DatabaseError as error:
        fail(1, f"SQLite refused the database: {error}")

    for name, value in after["integrity"].items():
        if value != "ok":
            print(json.dumps(after) if args.json else f"{name}: {value}")
            fail(1, f"{name} reported {value} after maintenance")

    if args.json:
        print(json.dumps({"before": before, "after": after}, indent=2, sort_keys=True))
    else:
        print(f"database: {after['database_bytes']} bytes")
        print(f"wal: {after['wal_bytes']} bytes")
        print(f"free: {after['pages']['free_bytes']} bytes")
        for name, value in after["counts"].items():
            print(f"{name}: {value}")
        for name, value in after["integrity"].items():
            print(f"{name}: {value}")
        reclaimed = before["database_bytes"] - after["database_bytes"]
        if args.vacuum:
            print(f"reclaimed: {reclaimed} bytes")
    return 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
