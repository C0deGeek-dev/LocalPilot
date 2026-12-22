"""The Codex CLI boundary shared by pair.py and codex-notifier.py.

Both build the same `codex queue` argument list, and both have to find the
executable without a shell. Standard library only, so either script can import
it from its own directory.
"""

import os
import pathlib
import shutil


def queue_cmd(cmd, thread, message):
    return [cmd, "queue", "--thread", thread, "--message", message]


def app_server_cmd(cmd):
    """The Codex app-server over stdio, run by the same CLI as `queue`."""
    return [cmd, "app-server"]


def resolve_cmd(cmd):
    """Absolute path to the queue command.

    On Windows the CLI is usually a `.cmd` shim, which CreateProcess cannot
    launch from a bare name: the child died on FileNotFoundError with its
    output going nowhere. Resolve once, in the terminal that starts the
    notifier, and fail there instead.
    """
    p = pathlib.Path(cmd)
    if p.exists():
        return str(p.resolve())
    found = shutil.which(cmd)
    if not found:
        raise SystemExit(f"queue command not found on PATH: {cmd}")
    return found


def find_on_path(name, path=None, pathext=None, exclude=()):
    """The absolute path of executable `name`, looked up in PATH entries only.

    Unlike `shutil.which` and `resolve_cmd`, it never looks in the current
    directory, and it skips empty, `.` and relative entries. A `codex` file in
    the working tree must never be what a post runs. On Windows it tries each
    PATHEXT extension in order, so an npm `.cmd` shim is found. An absolute
    entry naming the current directory, or any directory in `exclude` (the
    working tree, say), is skipped too. Returns None when nothing matches. It
    never changes the process environment.
    """
    entries = (os.environ.get("PATH", "") if path is None else path).split(os.pathsep)
    if os.name == "nt":
        exts = (os.environ.get("PATHEXT", ".COM;.EXE;.BAT;.CMD") if pathext is None else pathext).split(";")
        names = [name + e for e in exts if e.startswith(".")]
        if os.path.splitext(name)[1].upper() in (e.upper() for e in exts if e):
            names.insert(0, name)
    else:
        names = [name]
    skip = {_same(d) for d in (os.getcwd(), *exclude)}
    for entry in entries:
        entry = entry.strip().strip('"')
        if not entry or entry == "." or not os.path.isabs(entry) or _same(entry) in skip:
            continue
        for n in names:
            candidate = os.path.join(entry, n)
            if os.path.isfile(candidate) and (os.name == "nt" or os.access(candidate, os.X_OK)):
                return candidate
    return None


def _same(path):
    """A directory's identity for comparison: resolved, case-folded where the
    filesystem folds case."""
    return os.path.normcase(os.path.realpath(path))
