#!/usr/bin/env python3
"""Run the pair-programming conformance fixtures against a command-line
implementation (by default this skill's own `scripts/pair.py`).

Each fixture runs in a fresh, disposable repository under the system temp
directory, never in the checkout that invoked it. See README.md for the
fixture format, the two layers (STATE and CLI) and how to add a fixture.

    python run.py                          # every fixture, pair.py
    python run.py --profile two-party      # only fixtures tagged two-party
    python run.py --impl localpilot=<cmd>  # mix: that role's steps use <cmd>
    python run.py --capture <fixture>      # fill expected values from the reference
"""
from __future__ import annotations
import argparse, atexit, ctypes, functools, json, os, re, shlex, socket, stat, subprocess, sys, tempfile, threading, time, shutil, uuid
from pathlib import Path

HERE = Path(__file__).resolve().parent
FIXTURES = HERE / "fixtures"
# The reference implementation: the skill's own `scripts/pair.py`, or, in a
# vendored copy of this suite, the pinned test-only copy beside it
# (`reference/pair.py`, listed in MANIFEST.json). `--reference` overrides both.
_VENDORED_REFERENCE = HERE / "reference" / "pair.py"
REFERENCE = _VENDORED_REFERENCE if _VENDORED_REFERENCE.is_file() else HERE.parent / "scripts" / "pair.py"
MAILBOX = ".pair-programming"
STEP_TIMEOUT = 120
# A fixed date makes the base commit, and so `base_head`, the same on every run.
GIT_DATE = "2026-01-01T00:00:00Z"


class Refused(Exception):
    """A fixture asked for something the runner will not do."""


# --- normalisation ------------------------------------------------------------

SID = re.compile(r"\d{8}T\d{6}Z-[0-9a-f]{8}")
TS = re.compile(r"\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}Z")
UNIT_SUFFIX = re.compile(r"\b(\d+)-[0-9a-f]{8}\b")
SHOWN_UNIT = re.compile(r"#(\d+)-[0-9a-f]{8}")
SHA = re.compile(r"\b[0-9a-f]{40}\b")
# A path printed after a tree placeholder compares in POSIX form.
PLACED_PATH = re.compile(r"(<(?:REPO|COMP-PARENT|COMP:[a-z][a-z0-9-]*)>)(\\[^\s;,]*)")
# Per fixture: companion roots to show as `<COMP:name>`. Set by
# `apply_setup`, cleared after the fixture. No-VCS digests (`T:`) are never
# normalised: they are content-derived and exact.
_COMPANIONS: list = []
HEX64 = re.compile(r"\b[0-9a-f]{64}\b")
# A handoff offer's id (spec U-6, 1.1): drawn at random per offer.
OFFER_ID = re.compile(r"^[0-9a-f]{16}$")
OFFER_IN_TEXT = re.compile(r"\boffer=[0-9a-f]{16}\b")
# The impls key for steps that name no role (status, transcript): in
# participant mode they run on the implementation under test.
OBSERVER = "<observer>"
# The operations a participant-profile implementation provides (spec
# "Conformance"). Everything else (start, park, resume, purge, verify-request)
# stays with the reference.
PARTICIPANT_OPS = frozenset({"join", "post", "watch", "peek", "ack", "status", "transcript", "health",
                             "handoff-offer", "handoff-accept", "handoff-decline", "handoff-withdraw",
                             "next-unit", "complete", "guard-write", "endpoint", "accept", "record-push",
                             "usage", "takeover-authorize", "takeover", "reviewer-transfer",
                             "review-withdraw"})
# Commands that change a standby-seat session for the provider or on the
# user's word (spec T-6..T-8). In participant mode they run on the reference
# for every role: a participant reads what they record, and need not write it.
SEAT_OPS = frozenset({"quota-observe", "override-pause", "add-standby", "remove-standby"})
MANDATORY_FILE = HERE / "participant.json"
# Environment a step may set, from a value an earlier step printed. Nothing
# else: in particular never PAIR_REPO.
STEP_ENV = {"PAIR_ENDPOINT_TOKEN", "CODEX_THREAD_ID", "CLAUDE_CODE_SESSION_ID"}
# A fake `codex`, first on every step's PATH. A native-wake fixture binds a
# Codex thread, and a post then runs `codex queue`: the fake always exits 0 and
# does nothing, so no fixture can ever reach a real Codex CLI or start its
# daemon. child_env refuses to run a step where anything else would be found.
FAKE_BIN = Path(tempfile.mkdtemp(prefix="pc-bin-")).resolve()
atexit.register(shutil.rmtree, FAKE_BIN, True)
if os.name == "nt":
    (FAKE_BIN / "codex.cmd").write_text("@exit /b 0\r\n", encoding="ascii")
else:
    (FAKE_BIN / "codex").write_text("#!/bin/sh\nexit 0\n", encoding="ascii")
    (FAKE_BIN / "codex").chmod(0o755)


def normalise_text(text: str, root: Path) -> str:
    """Replace what differs between runs of the same build: the fixture root,
    session ids, times, unit id suffixes, commit ids and listener addresses.
    Nothing else."""
    for listener in _LISTENERS.values():
        text = text.replace(listener.address, f"<LISTEN:{listener.name}>")
    if _LISTENERS:
        # `status` prints the platform's transport; one capture holds on every OS.
        text = text.replace(f"transport={LISTEN_TRANSPORT}", "transport=<LISTEN-TRANSPORT>")
    for path, label in _COMPANIONS:
        for form in {str(path), str(path).replace("\\", "/"), path.as_posix()}:
            text = text.replace(form, label)
    for form in {str(root), str(root).replace("\\", "/"), root.as_posix()}:
        text = text.replace(form, "<REPO>")
    # A path under a normalised tree prints with the platform's separator;
    # compare it in POSIX form so a capture holds on every OS.
    text = PLACED_PATH.sub(lambda m: m.group(1) + m.group(2).replace("\\", "/"), text)
    text = SID.sub("<SID>", text)
    text = TS.sub("<TS>", text)
    text = SHOWN_UNIT.sub(r"#\1", text)
    text = UNIT_SUFFIX.sub(r"\1-<U>", text)
    text = HEX64.sub("<HEX64>", text)
    text = SHA.sub("<SHA>", text)
    text = OFFER_IN_TEXT.sub("offer=<OFFER>", text)
    return text.replace("\r\n", "\n")


def normalise_value(v, root: Path):
    if isinstance(v, str):
        return normalise_text(v, root)
    if isinstance(v, list):
        return [normalise_value(x, root) for x in v]
    if isinstance(v, dict):
        d = {normalise_text(k, root): normalise_value(x, root) for k, x in v.items()}
        if isinstance(d.get("offer_id"), str) and OFFER_ID.match(v.get("offer_id", "")):
            d["offer_id"] = "<OFFER>"
        # A listener's transport is the platform's (`pipe` on Windows, `unix`
        # elsewhere); one capture holds on every OS.
        if str(d.get("address", "")).startswith("<LISTEN:") and d.get("transport") == LISTEN_TRANSPORT:
            d["transport"] = "<LISTEN-TRANSPORT>"
        return d
    return v


def journal_entries(text: str, root: Path) -> list:
    """A journal as the STATE layer sees it: one entry per line, split on "\\n"
    only. A line that is not a JSON object is kept as {"$invalid": text}; a last
    line with no terminator is followed by the marker {"$no_eol": true}."""
    parts = text.split("\n")
    tail_open = parts[-1] != ""
    if not tail_open:
        parts = parts[:-1]
    out = []
    for line in parts:
        try:
            rec = json.loads(line)
        except json.JSONDecodeError:
            rec = None
        out.append(normalise_value(rec, root) if isinstance(rec, dict) else {"$invalid": normalise_text(line, root)})
    if tail_open:
        out.append({"$no_eol": True})
    return out


def session_labels(base: Path) -> dict:
    """A distinct, run-independent label for each session in the mailbox.

    Every session id normalises to `<SID>`, which is right for one session but
    would merge two sessions' files under one key and hide one of them. The
    session the pointer names stays `<SID>`; any other is `<SID-2>`, `<SID-3>`,
    ordered by its record's `created_at`, then its work unit."""
    sessions = base / "sessions"
    if not sessions.is_dir():
        return {}
    active = None
    for name in ("active.v2.json", "active.json"):
        try:
            active = json.loads((base / name).read_text(encoding="utf-8")).get("session_id")
            break
        except (OSError, ValueError, AttributeError):
            continue
    if active is None:
        try:
            text = (base / "active.json").read_text(encoding="utf-8")
            active = SID.search(text).group(0) if SID.search(text) else None
        except OSError:
            pass
    def key(d):
        rec = {}
        for f in ("session.v2.json", "session.json"):
            try:
                rec = json.loads((d / f).read_text(encoding="utf-8")); break
            except (OSError, ValueError):
                continue
        rec = rec if isinstance(rec, dict) else {}
        return (str(rec.get("created_at", "")), str(rec.get("work_unit", "")), d.name)
    others = sorted((d for d in sessions.iterdir() if d.is_dir() and d.name != active), key=key)
    labels = {active: "<SID>"} if active and (sessions / active).is_dir() else {}
    for d in others:
        labels[d.name] = "<SID>" if not labels else f"<SID-{len(labels) + 1}>"
    return labels


def artifact_labels(base: Path) -> dict:
    """Run-independent labels for artifacts (spec §4a). An artifact's id
    hashes its manifest, whose `created_at` differs between runs, so every id
    would normalise to one `<HEX64>` and merge their files. Each is
    `<ART-n>`, in the order of its type and files, which no clock changes
    (two artifacts that tie hold the same normalised content). A stored
    file is named by the hash of its bytes, which is the same in every run,
    so it keeps a readable prefix: `<BLOB-xxxxxxxxxxxx>`."""
    labels, items = {}, []
    for store in sorted((base / "sessions").glob("*/artifacts")):
        for d in store.iterdir():
            if not d.is_dir() or not HEX64.fullmatch(d.name):
                continue
            try:
                m = json.loads((d / "artifact.json").read_text(encoding="utf-8"))
            except (OSError, ValueError):
                m = {}
            m = m if isinstance(m, dict) else {}
            items.append(((str(m.get("type", "")), json.dumps(m.get("files"), sort_keys=True),
                           json.dumps(m.get("generated"), sort_keys=True), d.name), d))
    for i, (_, d) in enumerate(sorted(items, key=lambda x: x[0]), 1):
        labels[d.name] = f"<ART-{i}>"
        if (d / "files").is_dir():
            for f in (d / "files").iterdir():
                if HEX64.fullmatch(f.name):
                    labels.setdefault(f.name, f"<BLOB-{f.name[:12]}>")
        # Generated material (a pack's review.diff) can carry run-dependent
        # text such as a companion's commit id, so its hash is labelled by its
        # name; its text is normalised like any other.
        try:
            m = json.loads((d / "artifact.json").read_text(encoding="utf-8"))
            for g in (m.get("generated") or []) if isinstance(m, dict) else []:
                if isinstance(g, dict) and HEX64.fullmatch(str(g.get("sha256", ""))):
                    labels[g["sha256"]] = f"<GEN-{g.get('name')}>"
        except (OSError, ValueError):
            pass
    return labels


def snapshot(root: Path) -> dict:
    """The normalised mailbox tree: relative path -> parsed content."""
    base = root / MAILBOX
    out = {}
    if not base.exists():
        return out
    labels = {**session_labels(base), **artifact_labels(base)}
    def relabel(text: str) -> str:
        for sid, label in labels.items():
            text = text.replace(sid, label)
        return text
    for p in sorted(base.rglob("*")):
        if not p.is_file():
            continue
        rel = normalise_text(relabel(p.relative_to(base).as_posix()), root)
        # Participant builds are informational, never protocol state, and
        # differ by install: no implementation is held to them here.
        if re.match(r"^sessions/[^/]+/builds/", rel):
            continue
        raw = relabel(p.read_bytes().decode("utf-8", errors="replace"))
        if p.suffix == ".jsonl":
            out[rel] = journal_entries(raw, root)
        elif p.suffix == ".json":
            try:
                out[rel] = normalise_value(json.loads(raw), root)
            except json.JSONDecodeError:
                out[rel] = {"$text": normalise_text(raw, root)}
        elif p.name.endswith(".lock"):
            out[rel] = "<LOCK>"
        else:
            out[rel] = {"$text": normalise_text(raw, root)}
    return out


# --- push listeners -----------------------------------------------------------
#
# A fixture endpoint for the push transport (spec §8b): it records each wake it
# receives and answers as the fixture says. Test code: it runs inside the
# runner, lives only for one fixture, and is not an endpoint host.

LISTEN_TRANSPORT = "pipe" if os.name == "nt" else "unix"
LISTEN_REPLIES = {"ok", "refuse", "silent", "garbage"}
# Per fixture: name -> Listener. Set by a `listen` step, closed after the fixture.
_LISTENERS: dict = {}


class Listener:
    def __init__(self, name: str, reply: str):
        self.name, self.reply = name, reply
        self.heard: list = []
        self.stop = threading.Event()
        self._lock = threading.Lock()
        tag = f"pair-conf-{os.getpid()}-{uuid.uuid4().hex[:8]}"
        if os.name == "nt":
            self.address = "\\\\.\\pipe\\" + tag
            self._dir = None
        else:
            self._dir = Path(tempfile.mkdtemp(prefix="pair-listen-"))
            os.chmod(self._dir, 0o700)
            self.address = str(self._dir / "wake.sock")
            self._sock = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
            self._sock.bind(self.address)
            self._sock.listen(16)
        threading.Thread(target=self._accept_loop, daemon=True).start()

    def _answer(self, line: bytes):
        try:
            req = json.loads(line.decode("utf-8"))
        except (ValueError, UnicodeDecodeError):
            req = {"$invalid": line.decode("utf-8", errors="replace")}
        with self._lock:
            self.heard.append(req)
        if self.reply == "ok":
            return b'{"ok":true}\n'
        if self.reply == "refuse":
            return b'{"ok":false,"reason":"wrong_session"}\n'
        if self.reply == "garbage":
            return b"not json\n"
        return None  # silent: hold the connection and never answer

    def _accept_loop(self):
        while not self.stop.is_set():
            try:
                conn = self._accept()
            except OSError:
                return
            if conn is None:
                return
            threading.Thread(target=self._serve, args=(conn,), daemon=True).start()

    def _serve(self, conn):
        try:
            buf = b""
            while b"\n" not in buf and len(buf) < 65536:
                d = conn.recv(4096)
                if not d:
                    return
                buf += d
            answer = self._answer(buf.split(b"\n", 1)[0])
            if answer is None:
                self.stop.wait()
            else:
                conn.send(answer)
        except OSError:
            pass
        finally:
            conn.close()

    if os.name == "nt":
        def _accept(self):
            k = ctypes.windll.kernel32
            k.CreateNamedPipeW.restype = ctypes.c_void_p
            h = k.CreateNamedPipeW(self.address, 3, 0, 255, 65536, 65536, 0, None)  # duplex, byte mode
            if h in (None, ctypes.c_void_p(-1).value):
                raise OSError("CreateNamedPipeW failed")
            if not k.ConnectNamedPipe(ctypes.c_void_p(h), None) and ctypes.GetLastError() != 535:
                k.CloseHandle(ctypes.c_void_p(h))
                raise OSError("ConnectNamedPipe failed")
            if self.stop.is_set():
                k.CloseHandle(ctypes.c_void_p(h))
                return None
            return _PipeConn(h)
    else:
        def _accept(self):
            conn, _ = self._sock.accept()
            if self.stop.is_set():
                conn.close()
                return None
            return conn

    def close(self):
        self.stop.set()
        if os.name == "nt":
            try:  # unblock the pending ConnectNamedPipe
                with open(self.address, "r+b", buffering=0):
                    pass
            except OSError:
                pass
        else:
            try:
                self._sock.close()
            finally:
                shutil.rmtree(self._dir, ignore_errors=True)


class _PipeConn:
    """A connected server end of a Windows pipe, with the two calls _serve needs."""

    def __init__(self, h):
        self.h = ctypes.c_void_p(h)

    def recv(self, n: int) -> bytes:
        buf = ctypes.create_string_buffer(n)
        got = ctypes.c_ulong(0)
        if not ctypes.windll.kernel32.ReadFile(self.h, buf, n, ctypes.byref(got), None):
            return b""
        return buf.raw[:got.value]

    def send(self, data: bytes) -> None:
        put = ctypes.c_ulong(0)
        ctypes.windll.kernel32.WriteFile(self.h, data, len(data), ctypes.byref(put), None)
        ctypes.windll.kernel32.FlushFileBuffers(self.h)

    def close(self) -> None:
        ctypes.windll.kernel32.DisconnectNamedPipe(self.h)
        ctypes.windll.kernel32.CloseHandle(self.h)


def close_listeners() -> None:
    for listener in _LISTENERS.values():
        listener.close()
    _LISTENERS.clear()


# --- containment --------------------------------------------------------------

def remove_tree(p: Path) -> None:
    """Delete a scratch tree completely. Git writes its objects read-only, and
    on Windows a read-only file cannot be unlinked, so a plain
    `rmtree(ignore_errors=True)` left every Git fixture root behind. Clear the
    flag and retry; never follow a link out of the tree."""
    def retry(func, path, _exc):
        try:
            os.chmod(path, stat.S_IWRITE)
            func(path)
        except OSError:
            pass
    if sys.version_info >= (3, 12):
        shutil.rmtree(p, onexc=retry)
    else:
        shutil.rmtree(p, onerror=retry)


def _inside(child: Path, parent: Path) -> bool:
    try:
        child.relative_to(parent)
        return True
    except ValueError:
        return False


def _is_link(p: Path) -> bool:
    try:
        st = os.lstat(p)
    except FileNotFoundError:
        return False
    if stat.S_ISLNK(st.st_mode):
        return True
    attrs = getattr(st, "st_file_attributes", 0)
    return bool(attrs & getattr(stat, "FILE_ATTRIBUTE_REPARSE_POINT", 0x400))


def confine(root: Path, rel: str, base: Path | None = None) -> Path:
    """The absolute path of a `raw` step's target, or Refused. Checked before
    any I/O: only a relative path inside the fixture's mailbox (or `base`),
    reached without crossing a symlink, junction or other reparse point."""
    if not rel or "\0" in rel:
        raise Refused("RAW_PATH_REFUSED empty or NUL path")
    if rel.startswith(("/", "\\")) or re.match(r"^[A-Za-z]:", rel) or rel.startswith("\\\\"):
        raise Refused(f"RAW_PATH_REFUSED absolute path {rel!r}")
    parts = re.split(r"[\\/]+", rel)
    if ".." in parts:
        raise Refused(f"RAW_PATH_REFUSED parent segment in {rel!r}")
    base = base if base is not None else root / MAILBOX
    cur = base
    for part in [p for p in parts if p not in ("", ".")]:
        if _is_link(cur):
            raise Refused(f"RAW_PATH_REFUSED link on the way to {rel!r}")
        cur = cur / part
    if _is_link(cur):
        raise Refused(f"RAW_PATH_REFUSED link at {rel!r}")
    real_base = Path(os.path.realpath(base))
    if not _inside(Path(os.path.realpath(cur.parent)), real_base):
        raise Refused(f"RAW_PATH_REFUSED {rel!r} resolves outside the mailbox")
    return cur


def tree_write(root: Path, op: dict) -> None:
    """`write_tree`: change a work file in the anchor or a declared companion,
    as a person editing the tree would. Never the mailbox and never `.git`."""
    tree = op.get("tree", "anchor")
    if tree == "anchor":
        base = root
    else:
        found = [path for path, label in _COMPANIONS if label == f"<COMP:{tree}>"]
        if not found:
            raise Refused(f"RAW_PATH_REFUSED no companion named {tree!r}")
        base = found[0]
    rel = op.get("path", "")
    why = tree_path_problem(rel, anchor=tree == "anchor")
    if why:
        raise Refused(f"RAW_PATH_REFUSED write_tree path {rel!r} {why}")
    target = confine(root, rel, base)
    target.parent.mkdir(parents=True, exist_ok=True)
    target.write_bytes(op.get("data", "").encode("utf-8"))


def raw_step(root: Path, op: dict) -> None:
    target = confine(root, op.get("path", ""))
    kind = op.get("op")
    if kind in ("remove", "truncate") and target.exists() and not target.is_file():
        raise Refused(f"RAW_PATH_REFUSED {kind} of a non-file {op['path']!r}")
    # `data_hex` writes exact bytes, for damage text cannot express (a
    # multi-byte character cut in half by a crash).
    data = bytes.fromhex(op["data_hex"]) if "data_hex" in op else op.get("data", "").encode("utf-8")
    if kind == "append_bytes":
        target.parent.mkdir(parents=True, exist_ok=True)
        with open(target, "ab") as f:
            f.write(data)
    elif kind == "write_file":
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_bytes(data)
    elif kind == "truncate":
        if target.exists():
            with open(target, "r+b") as f:
                f.truncate(int(op.get("size", 0)))
    elif kind == "remove":
        if target.exists():
            target.unlink()
    elif kind == "json_set":
        # Set one top-level key of an existing JSON object file, as a newer
        # build (or damage) would leave it.
        if not target.is_file():
            raise Refused(f"RAW_PATH_REFUSED json_set needs an existing file {op['path']!r}")
        obj = json.loads(target.read_text(encoding="utf-8"))
        obj[op["key"]] = op["value"]
        target.write_text(json.dumps(obj, ensure_ascii=False, separators=(",", ":")) + "\n", encoding="utf-8")
    elif kind == "make_lock":
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_text(op.get("data", "0 1970-01-01T00:00:00Z\n"), encoding="utf-8")
        if op.get("age_s"):
            # A lock left by a dead holder: old enough to be reaped (spec L-5).
            import time
            t = time.time() - float(op["age_s"])
            os.utime(target, (t, t))
    else:
        raise Refused(f"RAW_OP_REFUSED unknown op {kind!r}")


def resolve_session_path(root: Path, rel: str) -> str:
    """`raw` paths may say <SID> for the active session's id, and <RECORD> for
    that session's record file: `session.v2.json` or `session.json`, whichever
    the build that started it wrote. One step then damages the real record in a
    legacy view too, where an older build starts the same pair on schema 1."""
    if "<SID>" not in rel and "<RECORD>" not in rel:
        return rel
    base = root / MAILBOX
    ptr = base / "active.v2.json"
    if not ptr.exists():
        ptr = base / "active.json"
    if ptr.exists():
        try:
            sid = json.loads(ptr.read_text(encoding="utf-8")).get("session_id")
        except (ValueError, AttributeError):
            sid = None
        # A schema-2 sentinel left without its pointer, or a damaged pointer:
        # following it would be a guess.
        if not isinstance(sid, str) or not sid:
            raise Refused(f"RAW_PATH_REFUSED <SID>: {ptr.name} names no session")
    else:
        # A schema-2 session that is parked or closed holds no pointer at all
        # (spec S-7); with one session in the mailbox it is still unambiguous.
        found = sorted(d.name for d in (base / "sessions").iterdir() if d.is_dir()) if (base / "sessions").is_dir() else []
        if len(found) != 1:
            raise Refused(f"RAW_PATH_REFUSED <SID> has no pointer to follow and {len(found)} sessions to choose from")
        sid = found[0]
    if "<RECORD>" in rel:
        found = [n for n in ("session.v2.json", "session.json") if (base / "sessions" / sid / n).is_file()]
        if len(found) != 1:
            raise Refused(f"RAW_PATH_REFUSED <RECORD> needs exactly one session record for the active session, found {found}")
        rel = rel.replace("<RECORD>", found[0])
    return rel.replace("<SID>", sid)


def new_root(vcs: str) -> Path:
    # Keep the prefix short. A stored artifact blob lies about 200 characters
    # below this root, and with the default Windows temp directory a longer
    # prefix pushes that path past the 260-character Win32 limit, where readers
    # can no longer open it.
    root = Path(tempfile.mkdtemp(prefix="pc-")).resolve()
    here = Path.cwd().resolve()
    if _inside(root, here):
        remove_tree(root)
        raise Refused(f"ROOT_REFUSED {root} is inside the invoking directory")
    probe = subprocess.run(["git", "-C", str(root), "rev-parse", "--is-inside-work-tree"],
                           capture_output=True, text=True)
    if probe.returncode == 0:
        remove_tree(root)
        raise Refused(f"ROOT_REFUSED {root} is inside a git work tree")
    if vcs == "git":
        env = dict(os.environ, GIT_AUTHOR_DATE=GIT_DATE, GIT_COMMITTER_DATE=GIT_DATE)
        subprocess.run(["git", "init", "-q", str(root)], check=True)
        for k, v in (("user.email", "pair@example.invalid"), ("user.name", "pair-test"), ("core.autocrlf", "false")):
            subprocess.run(["git", "-C", str(root), "config", k, v], check=True)
        # Exact bytes: text mode would write CRLF on Windows, and the base
        # would then differ by platform (a pack's diff would show it).
        (root / "README.md").write_bytes(b"base\n")
        subprocess.run(["git", "-C", str(root), "add", "README.md"], check=True)
        subprocess.run(["git", "-C", str(root), "commit", "-qm", "base"], check=True, env=env)
    return root


SETUP_KEYS = {"vcs", "files", "companions"}
COMPANION_KEYS = {"name", "vcs", "files", "write", "why"}
NAME = re.compile(r"^[a-z][a-z0-9-]*$")


SHORT_NAME = re.compile(r"~\d")


def tree_path_problem(rel: str, anchor: bool) -> str | None:
    """Why a work-file path is not allowed, or None. Checked on every segment,
    not just the first, and in the forms a filesystem treats as equal: the
    comparison ignores case and trailing dots and spaces (Windows), and 8.3
    short names (`PAIR-P~1`) are refused outright, so no spelling of `.git` or
    the mailbox gets through."""
    if not rel or "\0" in rel:
        return "is empty"
    if rel.startswith(("/", "\\")) or ":" in rel:
        return "must be relative, with no drive or stream"
    parts = re.split(r"[\\/]", rel)
    for seg in parts:
        if seg in ("", ".", ".."):
            return "has an empty, '.' or '..' segment"
        if SHORT_NAME.search(seg):
            return "has a short-name (8.3) segment"
        canon = seg.rstrip(". ").casefold()
        if canon == ".git":
            return "reaches into .git"
    if anchor and parts[0].rstrip(". ").casefold() == MAILBOX:
        return "reaches into the mailbox"
    return None


def _check_files(files: dict, anchor: bool) -> None:
    """Refuse a setup path before anything is written: relative paths that
    stay inside their tree, never into `.git` (at any depth, in any spelling)
    and never into the anchor's mailbox. Mailbox state comes only from
    commands and the guarded `raw` steps."""
    for rel in (files or {}):
        why = tree_path_problem(rel, anchor)
        if why:
            raise Refused(f"SETUP_REFUSED file path {rel!r} {why}")


def _write_files(base: Path, files: dict) -> None:
    """Plain files for a setup tree, already checked by `_check_files`."""
    for rel, text in (files or {}).items():
        parts = rel.split("/")
        target = base.joinpath(*parts)
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_text(text, encoding="utf-8", newline="\n")


def _commit_all(tree: Path, message: str) -> None:
    env = dict(os.environ, GIT_AUTHOR_DATE=GIT_DATE, GIT_COMMITTER_DATE=GIT_DATE)
    # Setup bytes are committed exactly as written, whatever the machine's
    # line-ending settings, so the base is the same everywhere.
    git = ["git", "-c", "core.autocrlf=false", "-C", str(tree)]
    subprocess.run([*git, "add", "-A"], check=True)
    subprocess.run([*git, "commit", "-qm", message, "--allow-empty"], check=True, env=env)


def apply_setup(root: Path, setup: dict) -> list:
    """Build what `setup` asks for around a fresh root; return what to delete.

    `files` are written into the anchor. Each of `companions` becomes a sibling
    tree in its own contained temp directory, a Git repository or a plain one,
    and `.pair-companion.json` in the anchor declares them. The anchor's new
    files are committed when it is a Git repository."""
    bad = set(setup) - SETUP_KEYS
    if bad:
        raise Refused(f"SETUP_REFUSED unknown setup key(s) {sorted(bad)}")
    comps = setup.get("companions") or []
    # Everything is validated before anything is built.
    _check_files(setup.get("files"), anchor=True)
    for c in comps:
        bad = set(c) - COMPANION_KEYS
        if bad or not NAME.match(c.get("name", "")) or c.get("vcs", "git") not in ("git", "none"):
            raise Refused(f"SETUP_REFUSED companion {c!r}")
        _check_files(c.get("files"), anchor=False)
    names = [c["name"] for c in comps]
    if len(set(names)) != len(names):
        raise Refused(f"SETUP_REFUSED a companion name is used twice: {names}")
    if comps and setup.get("vcs", "git") == "none":
        # `.pair-companion.json` names the companions' absolute temp paths and
        # is part of a no-VCS anchor's content, so its digest would differ on
        # every run; exact digests are what these fixtures check.
        raise Refused("SETUP_REFUSED companions need a Git anchor in a fixture")
    cleanup = []
    try:
        _build(root, setup, comps, cleanup)
    except BaseException:
        for d in cleanup:
            remove_tree(d)
        clear_setup()
        raise
    return cleanup


def _build(root: Path, setup: dict, comps: list, cleanup: list) -> None:
    _write_files(root, setup.get("files"))
    decl = []
    if comps:
        parent = Path(tempfile.mkdtemp(prefix="pair-conformance-comp-")).resolve()
        cleanup.append(parent)
        if _inside(parent, Path.cwd().resolve()) or _inside(parent, root) or _inside(root, parent):
            raise Refused(f"SETUP_REFUSED companion root {parent} is not contained")
        for c in comps:
            name = c["name"]
            tree = parent / name
            tree.mkdir()
            probe = subprocess.run(["git", "-C", str(tree), "rev-parse", "--is-inside-work-tree"],
                                   capture_output=True, text=True)
            if probe.returncode == 0:
                raise Refused(f"SETUP_REFUSED companion {tree} is inside a git work tree")
            _write_files(tree, c.get("files"))
            if c.get("vcs", "git") == "git":
                subprocess.run(["git", "init", "-q", str(tree)], check=True)
                for k, v in (("user.email", "pair@example.invalid"), ("user.name", "pair-test"), ("core.autocrlf", "false")):
                    subprocess.run(["git", "-C", str(tree), "config", k, v], check=True)
                _commit_all(tree, "companion base")
            _COMPANIONS.append((tree, f"<COMP:{name}>"))
            decl.append({"name": name, "repo": str(tree), "write": c.get("write") or [], "why": c.get("why") or ""})
        # After every companion root, so the longer paths are replaced first.
        _COMPANIONS.append((parent, "<COMP-PARENT>"))
        (root / ".pair-companion.json").write_text(json.dumps({"companions": decl}, indent=1) + "\n",
                                                   encoding="utf-8", newline="\n")
    if (setup.get("files") or comps) and setup.get("vcs", "git") == "git":
        _commit_all(root, "fixture setup")


def clear_setup() -> None:
    _COMPANIONS.clear()


# --- running ------------------------------------------------------------------

def child_env(extra: dict | None = None) -> dict:
    e = dict(os.environ)
    e.pop("PAIR_REPO", None)  # never let a step reach the live repository
    e["PAIR_HOST_USAGE"] = "off"  # nor the user's host-usage recording
    e.pop("CODEX_THREAD_ID", None)  # inside Codex, start/join would add a notifier hint to pinned stderr
    e.pop("ANTIGRAVITY_AGENT", None)  # inside agy, join would add the quota-reader hint likewise
    for k in STEP_ENV:
        e.pop(k, None)
    for k, v in (extra or {}).items():
        if k not in STEP_ENV:
            raise Refused(f"ENV_REFUSED a step may not set {k!r}")
        e[k] = v
    e["PATH"] = str(FAKE_BIN) + os.pathsep + e.get("PATH", "")
    found = codex_lookup(e["PATH"])
    if found is None or Path(found).parent != FAKE_BIN:
        raise Refused(f"FAKE_CODEX_REFUSED the step's PATH finds {found!r}, not the fixture's fake codex")
    return e


@functools.lru_cache(maxsize=None)
def codex_lookup(path: str):
    """What the reference would run as `codex` on `path`, by its own lookup
    (the `codex_cli.py` beside it), or None when it has none."""
    import importlib.util
    mod_path = REFERENCE.parent / "codex_cli.py"
    if not mod_path.is_file():
        return str(FAKE_BIN / ("codex.cmd" if os.name == "nt" else "codex"))
    spec = importlib.util.spec_from_file_location("codex_cli_for_fixtures", mod_path)
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod.find_on_path("codex", path=path)


def with_vars(text: str, vars_: dict) -> str:
    """`${NAME}` in a step's argument or raw path, replaced by the value an
    earlier step captured (an artifact id, say). An unknown name is refused:
    an empty substitution would silently test something else. The result is
    still checked as any argument or raw path is (check_argv, confine)."""
    def one(m):
        if m.group(1) not in vars_:
            raise Refused(f"VAR_REFUSED ${{{m.group(1)}}} was never captured")
        return vars_[m.group(1)]
    return re.sub(r"\$\{(\w+)\}", one, text)


def step_env(st: dict, vars_: dict) -> dict:
    """A step's `env`, with `${NAME}` replaced by what an earlier step captured."""
    out = {}
    for k, v in (st.get("env") or {}).items():
        out[k] = re.sub(r"\$\{(\w+)\}", lambda m: vars_.get(m.group(1), ""), v)
    return out


# Marks an impls mapping whose reference is an older build. Not a role name.
LEGACY_BUILD = "<legacy>"
SNAPSHOT_FLAGS: frozenset = frozenset({"--review-snapshot", "--no-review-snapshot"})


def baseline_start(impls: dict, cmd: list) -> list:
    """A fixture's `start` that names neither snapshot flag means the protocol
    baseline, a session without review snapshots. The reference's own default
    for some participant sets is a CLI convenience, so the runner declines it
    explicitly. An older build predates the flag and has no such default."""
    if cmd[0] == "start" and not SNAPSHOT_FLAGS & set(cmd) and not impls.get(LEGACY_BUILD):
        return [*cmd, "--no-review-snapshot"]
    return cmd


def argv_for(impls: dict, root: Path, cmd: list) -> list:
    """The implementation chosen for the step's --role (or '*'), then
    --repo <fixture root>, then the step's own arguments."""
    check_argv(cmd)
    cmd = baseline_start(impls, cmd)
    role = cmd[cmd.index("--role") + 1] if "--role" in cmd else OBSERVER
    if OBSERVER in impls and cmd[0] in SEAT_OPS:
        return [*impls["*"], "--repo", str(root), *cmd]
    if role == OBSERVER and cmd[0] not in PARTICIPANT_OPS:
        # A full-profile command that takes no role (replay, orphans) belongs
        # to the reference, as `start` does; it reads what the participant
        # under test wrote.
        return [*impls["*"], "--repo", str(root), *cmd]
    return [*(impls.get(role) or impls["*"]), "--repo", str(root), *cmd]


def invoke(impls: dict, root: Path, cmd: list, env: dict | None = None):
    # `<SID>` in an argument stands for the active session's id, as in raw paths.
    if any("<SID>" in x for x in cmd):
        cmd = [resolve_session_path(root, x) for x in cmd]
    # `<REPO>` and `<COMP:name>` stand for the fixture's trees, for arguments
    # that name a path (guard-write --path).
    cmd = [x.replace("<REPO>", str(root)) for x in cmd]
    # `<LISTEN:name>` and `<LISTEN-TRANSPORT>` stand for a fixture listener
    # (`endpoint --register --transport <LISTEN-TRANSPORT> --address <LISTEN:L>`).
    cmd = [x.replace("<LISTEN-TRANSPORT>", LISTEN_TRANSPORT) for x in cmd]
    for listener in _LISTENERS.values():
        cmd = [x.replace(f"<LISTEN:{listener.name}>", listener.address) for x in cmd]
    for path, label in _COMPANIONS:
        cmd = [x.replace(label, str(path)) for x in cmd]
    return subprocess.run(argv_for(impls, root, cmd), text=True, encoding="utf-8", errors="replace",
                          stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                          env=child_env(env), timeout=STEP_TIMEOUT)


# `"compare": "lines"`: the step's lines as a set, for a listing whose order
# depends on the clock (artifacts created within one second, spec R-7).


def entries(t: str) -> list:
    """A transcript as a set of entries: it orders by a one-second timestamp,
    then role, so same-second entries may reorder between runs."""
    return sorted(("\n\n" + t.rstrip("\n")).split("\n\n## ")[1:])


PEER_HEAD = re.compile(r"^(?=PEER [a-z][a-z0-9-]* #\d+ )", re.M)
PEER_ID = re.compile(r"^PEER ([a-z][a-z0-9-]*) #(\d+) ")


def blocks(t: str) -> tuple:
    """Peer mail as (sorted blocks, per-sender seq order). Mail from different
    senders is ordered by a one-second timestamp, then role, so its interleaving
    may differ between runs; each sender's own order may not."""
    parts = [x for x in PEER_HEAD.split(t) if x]
    order = {}
    for x in parts:
        m = PEER_ID.match(x)
        if m:
            order.setdefault(m.group(1), []).append(int(m.group(2)))
    return sorted(x.rstrip("\n") for x in parts), order


OBS_LINES = ("ENDPOINT ", "ENDPOINT_TOKEN=", "ACCEPTED ", "PUSH_RECORDED ")
STATUS_LINES = ("SESSION ", "ENDPOINT ", "JOURNAL_INVALID ", "WAITING ", "AUTHORITY ", "PAUSE ")
HEALTH_LINE = re.compile(r"^[a-z]+: \S+ updated=")
ERR_LINES = ("REFUSED ", "WRITE_DENIED ")


def obs_check(st: dict, rc: int, out: str, err: str) -> list:
    """The observable checks for an implementation that is not a CLI drop-in:
    what a model reads or a caller acts on must match, even where the full
    output need not. Exit codes always; peer mail as blocks; plumbing lines;
    status's required lines as a subset when it succeeds; refusal lines."""
    op = st["cmd"][0]
    bad = []
    if st["rc"] != rc:
        bad.append(f"rc {rc} != {st['rc']}")
    if op in ("watch", "peek") and blocks(st["stdout"]) != blocks(out):
        bad.append(f"peer mail differs\n--- expected\n{st['stdout']}--- got\n{out}")
    pick = lambda t, pre: sorted(l for l in t.splitlines() if l.startswith(pre))
    if op in ("endpoint", "accept", "record-push") and pick(st["stdout"], OBS_LINES) != pick(out, OBS_LINES):
        bad.append(f"plumbing lines differ\n--- expected\n{st['stdout']}--- got\n{out}")
    # A status that refused may have printed some lines first; that stdout
    # is not part of the contract. Its exit code and refusal lines are, below.
    if op == "status" and st["rc"] == 0:
        need = {l for l in st["stdout"].splitlines() if l.startswith(STATUS_LINES) or HEALTH_LINE.match(l)}
        missing = sorted(need - set(out.splitlines()))
        if missing:
            bad.append("status lacks required lines: " + " | ".join(missing))
    if pick(st["stderr"], ERR_LINES) != pick(err, ERR_LINES):
        bad.append(f"refusal lines differ\n--- expected\n{st['stderr']}--- got\n{err}")
    return bad


def fixture_roles(fx: dict) -> set:
    roles = set()
    for st in fx["steps"]:
        for cmd in ([st["cmd"]] if "cmd" in st else st.get("parallel", [])):
            if "--role" in cmd:
                roles.add(cmd[cmd.index("--role") + 1])
    return roles


# start flags that turn on a session feature a native participant need not
# implement yet (the session then requires it, and such a participant refuses).
# review-snapshot and the standby seat joined the participant profile once
# LocalPilot's native participant implemented them. Native wake (`--wake`) is
# host-specific and optional for a participant.
OPTIONAL_FEATURE_FLAGS: frozenset = frozenset({"--wake", "--host-name"})


def participant_selection(fx: dict, native: list) -> tuple:
    """(roles run natively, None) when the fixture fits the participant
    profile, or (None, reason) when it does not."""
    roles = [r for r in native if r in fixture_roles(fx)]
    if not roles:
        return None, f"none of {','.join(native)} takes part"
    # A session feature that a native participant may not implement yet is
    # opt-in at start, so its fixtures are not mandatory for that profile.
    for st in fx["steps"]:
        for cmd in ([st["cmd"]] if "cmd" in st else st.get("parallel", [])):
            used = sorted(OPTIONAL_FEATURE_FLAGS & set(cmd))
            if used:
                return None, f"uses the optional feature {used[0]}"
    for st in fx["steps"]:
        for cmd in ([st["cmd"]] if "cmd" in st else st.get("parallel", [])):
            role = cmd[cmd.index("--role") + 1] if "--role" in cmd else OBSERVER
            # An observer step running a full-profile command goes to the
            # reference (argv_for), so only a native role's own step counts.
            if role in roles and cmd[0] not in PARTICIPANT_OPS | SEAT_OPS:
                return None, f"{role} runs {cmd[0]!r}"
    return roles, None


def check_invariants(root: Path, names: list, rcs: list) -> list:
    bad = []
    snap = snapshot(root)
    for name in names:
        if name == "rc_zero":
            if any(rcs):
                bad.append(f"rc_zero: {rcs}")
        elif name == "no_invalid_lines":
            for rel, v in snap.items():
                if rel.endswith(".jsonl") and any("$invalid" in e or "$no_eol" in e for e in v):
                    bad.append(f"no_invalid_lines: {rel}")
        elif name == "receipts_unique":
            for rel, v in snap.items():
                if rel.split("/")[-2:-1] == ["receipts"]:
                    keys = [(e.get("msg_id"), e.get("generation")) for e in v if "msg_id" in e]
                    if len(keys) != len(set(keys)):
                        bad.append(f"receipts_unique: {rel} {keys}")
        elif name == "journals_contiguous":
            for rel, v in snap.items():
                if rel.split("/")[-2:-1] == ["journal"]:
                    seqs = [e.get("seq") for e in v if "seq" in e]
                    if seqs != list(range(1, len(seqs) + 1)):
                        bad.append(f"journals_contiguous: {rel} {seqs}")
        else:
            bad.append(f"unknown invariant {name}")
    return bad


SUBCOMMAND = re.compile(r"^[a-z][a-z-]*$")


def check_argv(cmd: list) -> None:
    """Refuse a step whose arguments could redirect it away from the fixture
    root: it must start with a subcommand (so no global option precedes it), and
    no argument may be --repo or any prefix argparse would expand to it."""
    if not cmd or not isinstance(cmd, list) or not all(isinstance(x, str) for x in cmd):
        raise Refused("ARGV_REFUSED a step's arguments must be a non-empty list of strings")
    if not SUBCOMMAND.match(cmd[0]):
        raise Refused(f"ARGV_REFUSED {cmd[0]!r} is not a subcommand; nothing may precede it")
    for arg in cmd:
        flag = arg.split("=", 1)[0]
        if len(flag) > 2 and flag.startswith("--") and "--repo".startswith(flag):
            raise Refused(f"ARGV_REFUSED {arg!r}: the runner alone sets --repo")


def validate(fx: dict, capture: bool) -> None:
    """A fixture that claims a layer must carry that layer's checks."""
    layers = set(fx.get("layers", []))
    if not layers or not layers <= {"cli", "state"}:
        raise ValueError(f"{fx['id']}: layers must be a non-empty subset of cli, state")
    concurrent = False
    for i, st in enumerate(fx["steps"]):
        kinds = [k for k in ("cmd", "raw", "parallel", "listen", "heard") if k in st]
        if len(kinds) != 1:
            raise ValueError(f"{fx['id']} step {i}: exactly one of cmd, raw, parallel, listen, heard")
        if "listen" in st and st["listen"].get("reply") not in LISTEN_REPLIES:
            raise ValueError(f"{fx['id']} step {i}: listen reply must be one of {sorted(LISTEN_REPLIES)}")
        if "cmd" in st:
            check_argv(st["cmd"])
            bad_env = set(st.get("env") or {}) - STEP_ENV
            if bad_env:
                raise Refused(f"ENV_REFUSED a step may not set {sorted(bad_env)}")
        if "parallel" in st:
            for cmd in st["parallel"]:
                check_argv(cmd)
            bad_env = set(st.get("env") or {}) - STEP_ENV
            if bad_env:
                raise Refused(f"ENV_REFUSED a step may not set {sorted(bad_env)}")
            # Concurrent output is nondeterministic; its state contract is the
            # invariants plus exact journal counts, and both are required.
            if not st.get("invariants") or not st.get("journal_counts"):
                raise ValueError(f"{fx['id']} step {i}: a parallel step needs invariants and journal_counts")
            concurrent = True
        elif "cmd" in st and concurrent and "state" in layers:
            # After concurrent writes the exact tree is not deterministic.
            raise ValueError(f"{fx['id']} step {i}: no exact state check may follow a parallel step")
        if capture or "cmd" not in st:
            continue
        missing = [k for k in ("rc", "stdout", "stderr") if k not in st]
        if "cli" in layers and missing:
            raise ValueError(f"{fx['id']} step {i}: cli layer but no expected {', '.join(missing)}")
        if "state" in layers and "state" not in st:
            raise ValueError(f"{fx['id']} step {i}: state layer but no expected state")
    if concurrent and "final_state" in fx and not capture:
        raise ValueError(f"{fx['id']}: a fixture with a parallel step has no exact final_state")
    if "state" in layers and not capture and not concurrent and "final_state" not in fx:
        raise ValueError(f"{fx['id']}: state layer but no final_state")


def run_fixture(fx: dict, impls: dict, capture: bool = False, obs: bool = False) -> list:
    """Failures as strings; empty means the fixture passed. With `capture`,
    the fixture's expected values are filled in place instead of checked.
    With `obs`, the CLI layer is checked by `obs_check` instead of exactly."""
    try:
        validate(fx, capture)
    except (ValueError, Refused) as e:
        return [str(e)]
    layers = set(fx["layers"])
    fails = []
    vars_ = {}
    setup = fx.get("setup", {})
    root = new_root(setup.get("vcs", "git"))
    cleanup = []
    try:
        try:
            cleanup = apply_setup(root, setup)
        except Refused as e:
            return [str(e)]
        except (OSError, subprocess.CalledProcessError) as e:
            return [f"SETUP_FAILED {type(e).__name__}: {e}"]
        for i, st in enumerate(fx["steps"]):
            where = f"step {i}"
            if "listen" in st:
                spec = st["listen"]
                _LISTENERS[spec["name"]] = Listener(spec["name"], spec["reply"])
                continue
            if "heard" in st:
                spec = st["heard"]
                got = normalise_value(list(_LISTENERS[spec["name"]].heard), root)
                if capture:
                    spec["requests"] = got
                elif spec["requests"] != got:
                    fails.append(f"{where}: listener {spec['name']} heard {got}, expected {spec['requests']}")
                continue
            if "raw" in st:
                op = dict(st["raw"])
                try:
                    if op.get("op") == "write_tree":
                        tree_write(root, op)
                    else:
                        op["path"] = resolve_session_path(root, with_vars(op.get("path", ""), vars_))
                        raw_step(root, op)
                except Refused as e:
                    if st.get("expect_refused"):
                        continue
                    fails.append(f"{where}: {e}")
                    return fails
                if st.get("expect_refused"):
                    fails.append(f"{where}: raw step was not refused")
                continue
            if "parallel" in st:
                env = child_env(step_env(st, vars_))
                procs = [subprocess.Popen(argv_for(impls, root, cmd), stdout=subprocess.DEVNULL,
                                          stderr=subprocess.DEVNULL, env=env) for cmd in st["parallel"]]
                rcs = [p.wait(timeout=STEP_TIMEOUT) for p in procs]
                fails += [f"{where}: {b}" for b in check_invariants(root, st["invariants"], rcs)]
                snap = snapshot(root)
                for role, n in st["journal_counts"].items():
                    area, _, who = role.rpartition("/")
                    got = [len(v) for k, v in snap.items() if k.split("/")[-2:] == [area or "journal", f"{who}.jsonl"]]
                    if got != [n]:
                        fails.append(f"{where}: journal {role} has {got} records, expected {n}")
                continue
            started = time.monotonic()
            try:
                cmd = [with_vars(x, vars_) for x in st["cmd"]]
            except Refused as e:
                fails.append(f"{where}: {e}")
                return fails
            p = invoke(impls, root, cmd, step_env(st, vars_))
            took = time.monotonic() - started
            if "max_seconds" in st and took > st["max_seconds"]:
                fails.append(f"{where}: took {took:.1f}s, more than {st['max_seconds']}s")
            for name, rx in (st.get("capture") or {}).items():
                m = re.search(rx, p.stdout)
                vars_[name] = m.group(1) if m else ""
            out, err = normalise_text(p.stdout, root), normalise_text(p.stderr, root)
            state = snapshot(root) if "state" in layers else None
            if capture:
                if "cli" in layers:
                    st.update(rc=p.returncode, stdout=out, stderr=err)
                if state is not None:
                    st["state"] = state
                continue
            where = f"step {i} {st['cmd'][:3]}"
            if "cli" in layers and obs:
                fails += [f"{where}: {b}" for b in obs_check(st, p.returncode, out, err)]
            elif "cli" in layers:
                if st["rc"] != p.returncode:
                    fails.append(f"{where}: rc {p.returncode} != {st['rc']}\n{err}")
                if st.get("compare") == "entries":
                    if entries(st["stdout"]) != entries(out) or len(st["stdout"]) != len(out):
                        fails.append(f"{where}: transcript entries differ")
                elif st.get("compare") == "lines":
                    if sorted(st["stdout"].splitlines()) != sorted(out.splitlines()):
                        fails.append(f"{where}: lines differ\n--- expected\n{st['stdout']}--- got\n{out}")
                elif st.get("compare") == "blocks":
                    if blocks(st["stdout"]) != blocks(out):
                        fails.append(f"{where}: peer mail differs\n--- expected\n{st['stdout']}--- got\n{out}")
                elif st["stdout"] != out:
                    fails.append(f"{where}: stdout differs\n--- expected\n{st['stdout']}--- got\n{out}")
                if (last_line(st["stderr"]) != last_line(err) if st.get("stderr_compare") == "last_line"
                        else st["stderr"] != err):
                    fails.append(f"{where}: stderr differs\n--- expected\n{st['stderr']}--- got\n{err}")
            if state is not None and st["state"] != state:
                diff = sorted(k for k in set(st["state"]) | set(state) if st["state"].get(k) != state.get(k))
                fails.append(f"{where}: state differs in {diff}")
        if "state" in layers and not any("parallel" in st for st in fx["steps"]):
            got = snapshot(root)
            if capture:
                fx["final_state"] = got
            elif fx["final_state"] != got:
                exp = fx["final_state"]
                diff = sorted(k for k in set(exp) | set(got) if exp.get(k) != got.get(k))
                fails.append(f"final state differs in {diff}")
    finally:
        close_listeners()
        remove_tree(root)
        for d in cleanup:
            remove_tree(d)
        clear_setup()
    return fails


def load(path: Path) -> dict:
    fx = json.loads(path.read_text(encoding="utf-8"))
    for k in ("id", "profiles", "steps"):
        if k not in fx:
            raise ValueError(f"{path.name}: missing {k!r}")
    return fx


def fixtures(profile: str | None, names: list) -> list:
    paths = [Path(n) for n in names] if names else sorted(FIXTURES.glob("*.json"))
    out = []
    for p in paths:
        fx = load(p)
        if profile is None or profile in fx["profiles"]:
            out.append((p, fx))
    return out


def provenance(impls: dict) -> dict:
    """Which build a capture came from: the reviewed reference, never the build
    under test (a capture is checked in only after someone reads it)."""
    import hashlib
    ref = Path(impls["*"][-1])
    rev = subprocess.run(["git", "-C", str(ref.parent), "rev-parse", "--short=12", "HEAD"],
                         capture_output=True, text=True).stdout.strip()
    dirty = subprocess.run(["git", "-C", str(ref.parent), "status", "--porcelain", "--", ref.name],
                           capture_output=True, text=True).stdout.strip()
    return {"build": f"{rev}{'+dirty' if dirty else ''}:{ref.name}",
            "sha12": hashlib.sha256(ref.read_bytes()).hexdigest()[:12],
            "note": "captured from the reference and reviewed; never regenerate with a build under test"}


def parse_impls(pairs: list, reference: Path | None = None) -> dict:
    impls = {"*": [sys.executable, str(reference or REFERENCE)]}
    for item in pairs or []:
        role, _, cmd = item.partition("=")
        impls[role] = shlex.split(cmd, posix=os.name != "nt")
    return impls


def last_line(text: str) -> str:
    lines = [x for x in text.splitlines() if x.strip()]
    return lines[-1] if lines else ""


def legacy_view(fx: dict) -> dict:
    """The fixture as an older build should run it: each step's `legacy`
    expectation (where the behaviour deliberately changed) replaces the
    current one, and only the CLI layer is checked."""
    old = json.loads(json.dumps(fx))
    old["layers"] = ["cli"]
    old.pop("final_state", None)
    for st in old["steps"]:
        st.pop("state", None)
        st.update(st.pop("legacy", {}))
    return old


def capture_legacy(fx: dict, impls: dict, label: str) -> int:
    """Record, per step, how an older build behaves where it differs from the
    current expectation. Returns the number of differing steps."""
    old = json.loads(json.dumps(fx))
    old["layers"] = ["cli"]
    for st in old["steps"]:
        for k in ("rc", "stdout", "stderr", "state", "legacy"):
            st.pop(k, None)
    run_fixture(old, impls, capture=True)
    n = 0
    for st, was in zip(fx["steps"], old["steps"]):
        st.pop("legacy", None)
        if "cmd" not in st:
            continue
        same_out = (blocks(st["stdout"]) == blocks(was["stdout"]) if st.get("compare") == "blocks"
                    else sorted(st["stdout"].splitlines()) == sorted(was["stdout"].splitlines()) if st.get("compare") == "lines"
                    else entries(st["stdout"]) == entries(was["stdout"]) if st.get("compare") == "entries"
                    else st["stdout"] == was["stdout"])
        if st["rc"] != was["rc"] or not same_out or st["stderr"] != was["stderr"]:
            st["legacy"] = {"rc": was["rc"], "stdout": was["stdout"], "stderr": was["stderr"]}
            if "Traceback (most recent call last)" in was["stderr"]:
                # A crash's frames name the old build's path and line numbers;
                # only the exception itself is the behaviour worth recording.
                st["legacy"].update(stderr=last_line(was["stderr"]), stderr_compare="last_line")
            n += 1
    fx.pop("legacy_build", None)
    if n:
        fx["legacy_build"] = label
    return n


def main(argv=None) -> int:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("fixtures", nargs="*")
    ap.add_argument("--profile")
    ap.add_argument("--impl", action="append", help="ROLE=COMMAND; '*' for every role")
    ap.add_argument("--capture", action="store_true",
                    help="fill expected values from the reference and write the fixture back")
    ap.add_argument("--capture-legacy", metavar="OLD_PAIR_PY",
                    help="record where an older build differs, as each step's `legacy` block")
    ap.add_argument("--legacy-label", default="", help="the older build's name, stored as legacy_build")
    ap.add_argument("--check-legacy", metavar="OLD_PAIR_PY",
                    help="run the fixtures' legacy view (CLI only) against an older build")
    ap.add_argument("--reference", type=Path, help="the reference pair.py (default: the skill's, or a vendored copy's)")
    ap.add_argument("--participant", action="append", metavar="ROLE=COMMAND",
                    help="participant profile: that role's steps, and steps naming no role, run on COMMAND; "
                         "checked on the STATE and obs layers; prints selected/total/skipped")
    a = ap.parse_args(argv)
    if a.reference and not a.reference.is_file():
        print(f"no reference implementation at {a.reference}", file=sys.stderr)
        return 2
    if a.participant:
        return run_participant(a)
    impls = parse_impls(a.impl, a.reference)
    failed = 0
    for path, fx in fixtures(a.profile, a.fixtures):
        if a.capture_legacy:
            n = capture_legacy(fx, {"*": [sys.executable, a.capture_legacy], LEGACY_BUILD: True}, a.legacy_label or a.capture_legacy)
            path.write_text(json.dumps(fx, indent=1, ensure_ascii=False) + "\n", encoding="utf-8", newline="\n")
            print(f"LEGACY {fx['id']} differs_in={n}")
            continue
        if a.check_legacy:
            fx = legacy_view(fx)
            impls = {"*": [sys.executable, a.check_legacy], LEGACY_BUILD: True}
        if a.capture:
            run_fixture(fx, impls, capture=True)
            fx["provenance"] = provenance(impls)
            path.write_text(json.dumps(fx, indent=1, ensure_ascii=False) + "\n", encoding="utf-8", newline="\n")
            print(f"CAPTURED {fx['id']}")
            continue
        try:
            fails = run_fixture(fx, impls)
        except Refused as e:
            fails = [str(e)]
        if fails:
            failed += 1
            print(f"FAIL {fx['id']}")
            for f in fails:
                print("  " + f.replace("\n", "\n  "))
        else:
            print(f"PASS {fx['id']}")
    return 1 if failed else 0


def run_participant(a) -> int:
    """The participant-profile run: select, report every skip, enforce the
    mandatory list, and check STATE plus obs."""
    native = parse_impls(a.participant, a.reference)
    roles = [r for r in native if r != "*"]
    mandatory = set(json.loads(MANDATORY_FILE.read_text(encoding="utf-8"))["mandatory"])
    selected, skipped, failed = 0, [], 0
    all_fx = fixtures(a.profile, a.fixtures)
    for path, fx in all_fx:
        use, why = participant_selection(fx, roles)
        if use is None:
            skipped.append((fx["id"], why))
            continue
        selected += 1
        impls = {"*": native["*"], OBSERVER: native[use[0]], **{r: native[r] for r in use}}
        try:
            fails = run_fixture(fx, impls, obs=True)
        except Refused as e:
            fails = [str(e)]
        if fails:
            failed += 1
            print(f"FAIL {fx['id']} (native: {','.join(use)})")
            for f in fails:
                print("  " + f.replace("\n", "\n  "))
        else:
            print(f"PASS {fx['id']} (native: {','.join(use)})")
    for fid, why in skipped:
        print(f"SKIP {fid}: {why}")
    ran = {fx["id"] for _, fx in all_fx}
    missing = sorted(m for m in mandatory if m in {i for i, _ in skipped} or (not a.fixtures and m not in ran))
    for m in missing:
        print(f"MANDATORY_NOT_RUN {m}")
    print(f"SELECTED {selected} / TOTAL {len(all_fx)} / SKIPPED {len(skipped)} / FAILED {failed}")
    return 1 if failed or missing else 0


if __name__ == "__main__":
    sys.exit(main())
