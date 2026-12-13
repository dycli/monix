#!/usr/bin/env python3
"""Prune completed, orphaned Antigravity CLI conversation DBs and brain dirs.

Preserves every UUID referenced in Libri's `sessions` table, every UUID
currently open in any process file descriptor, and anything modified within
the last 7 days. Also ensures Btrfs nodatacow (+C) on the target directories
so SQLite WAL and task-log writes avoid copy-on-write write amplification.
"""

from __future__ import annotations

import glob
import os
import re
import shutil
import sqlite3
import subprocess
import sys
import time

UUID_RE = re.compile(
    r"[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}", re.I
)
MAX_AGE_SECONDS = 7 * 86400


def ensure_nodatacow(path: str) -> None:
    if not os.path.isdir(path):
        return
    try:
        subprocess.run(
            ["chattr", "+C", path],
            check=False,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
        )
    except OSError:
        pass


def libri_session_uuids(state_db: str) -> set[str]:
    uuids: set[str] = set()
    if not os.path.exists(state_db):
        return uuids
    # If the DB exists, failing to read it must abort pruning so we never drop live sessions.
    con = sqlite3.connect(f"file:{state_db}?mode=ro", uri=True)
    try:
        for row in con.execute("SELECT * FROM sessions"):
            for val in row:
                if isinstance(val, str):
                    for m in UUID_RE.findall(val):
                        uuids.add(m.lower())
    finally:
        con.close()
    return uuids


def open_fd_uuids() -> set[str]:
    uuids: set[str] = set()
    for fd in glob.glob("/proc/[0-9]*/fd/*"):
        try:
            tgt = os.readlink(fd)
        except OSError:
            continue
        if ".gemini/antigravity-cli" in tgt:
            for m in UUID_RE.findall(tgt):
                uuids.add(m.lower())
    return uuids


def main() -> int:
    home = os.environ["SEAT_HOME"]
    state_db = os.environ.get("LIBRI_STATE_DB", "/var/lib/libri-core/state.sqlite")
    base = os.path.join(home, ".gemini", "antigravity-cli")
    conv_dir = os.path.join(base, "conversations")
    brain_dir = os.path.join(base, "brain")

    ensure_nodatacow(conv_dir)
    ensure_nodatacow(brain_dir)

    keep = libri_session_uuids(state_db) | open_fd_uuids()
    cutoff = time.time() - MAX_AGE_SECONDS

    removed_files = 0
    removed_dirs = 0
    freed_bytes = 0

    if os.path.isdir(conv_dir):
        for name in os.listdir(conv_dir):
            m = UUID_RE.search(name)
            if not m or m.group(0).lower() in keep:
                continue
            fp = os.path.join(conv_dir, name)
            try:
                st = os.lstat(fp)
            except OSError:
                continue
            if st.st_mtime >= cutoff or os.path.isdir(fp):
                continue
            try:
                os.unlink(fp)
                removed_files += 1
                freed_bytes += st.st_size
            except OSError:
                pass

    if os.path.isdir(brain_dir):
        for name in os.listdir(brain_dir):
            if not UUID_RE.fullmatch(name) or name.lower() in keep:
                continue
            fp = os.path.join(brain_dir, name)
            try:
                st = os.lstat(fp)
            except OSError:
                continue
            if st.st_mtime >= cutoff or not os.path.isdir(fp):
                continue
            sz = 0
            for root, _, files in os.walk(fp):
                for fn in files:
                    p = os.path.join(root, fn)
                    try:
                        if not os.path.islink(p):
                            sz += os.lstat(p).st_size
                    except OSError:
                        pass
            try:
                shutil.rmtree(fp)
                removed_dirs += 1
                freed_bytes += sz
            except OSError:
                pass

    print(
        f"agy-prune: removed {removed_files} conversation files and {removed_dirs} brain dirs "
        f"({freed_bytes / (1024 ** 2):.1f} MiB freed; kept {len(keep)} active UUIDs)"
    )
    return 0


if __name__ == "__main__":
    sys.exit(main())
