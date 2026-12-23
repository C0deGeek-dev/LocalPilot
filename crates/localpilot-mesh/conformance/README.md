# Conformance suite

A language-neutral description of how a pair-programming mailbox must behave,
as fixtures any implementation can be run against. `pair.py` is the reference
implementation and passes every fixture. `run.py` is its runner, and
`self-test.py` runs it.

```sh
python run.py                         # every fixture against pair.py
python run.py --profile two-party     # the Claude+Codex-only profile
python run.py fixtures/<name>.json    # one fixture
python run.py --impl localpilot=<cmd> # mixed run: that role's steps use <cmd>
```

The exit code is 0 only when every selected fixture passes.

## Two layers

- **STATE** binds every implementation. After **every** command step (`state`)
  and at the end (`final_state`), the normalised mailbox tree must match: every
  file under `.pair-programming/` except the informational
  `sessions/<id>/builds/` records, JSON parsed, journals one entry per line.
  After concurrent writes the exact tree is not deterministic, so a `parallel`
  step's state contract is its invariants plus exact journal counts. No exact
  state check may follow a `parallel` step, and such a fixture has no
  `final_state`.
- **CLI** binds only an implementation that claims the `cli` profile, i.e. one
  that is a drop-in for `pair.py` on the command line. It covers each step's
  exit code, stdout and stderr.

A native library (for example LocalPilot's) maps each step's arguments onto its
own API and must pass STATE. It passes CLI only if it ships a compatible
command line.

## Fixture format

```json
{
  "id": "two-party-handoff",
  "profiles": ["two-party"],
  "layers": ["cli", "state"],
  "setup": {"vcs": "git"},
  "provenance": {"build": "<commit>:pair.py", "sha12": "...", "note": "..."},
  "steps": [ ... ],
  "final_state": { ... }
}
```

`setup` builds the trees before the first step:

- `vcs`: `git` (the default) or `none`. Start a no-VCS session with
  `start ... --no-vcs`.
- `files`: `{path: text}` written into the anchor (relative POSIX paths that
  stay inside it). In a Git anchor they are committed.
- `companions`: `[{name, vcs, files, write, why}]`. Each becomes a sibling
  tree, a Git repository or a plain directory, in its own contained temp
  directory. The anchor's `.pair-companion.json` declares them.

A step is exactly one of:

- `{"listen": {"name": "L", "reply": "ok"}}`: start a push listener (spec
  §8b) for the rest of the fixture. It records each request it receives and
  answers `ok` (`{"ok": true}`), `refuse` (`{"ok": false, ...}`), `garbage` (a
  line that is not JSON) or `silent` (it never answers). In a `cmd` argument,
  `<LISTEN:L>` is its address and `<LISTEN-TRANSPORT>` is the platform's
  transport (`pipe` on Windows, `unix` elsewhere). Both normalise back, as
  does `transport=<platform's>` in output while a fixture has a listener, so
  one capture holds on every OS.
- `{"heard": {"name": "L", "requests": [...]}}`: the requests listener `L` has
  received so far, normalised, in order.

- `{"cmd": [...], "rc": 0, "stdout": "...", "stderr": "...", "state": {...}}`:
  run a public command. The runner alone sets `--repo <fixture root>`, and
  replaces `<SID>` in an argument with the active session's id, and `<REPO>`
  and `<COMP:name>` with the fixture's trees (for a path such as
  `guard-write --path`). It
  refuses a step that does not start with a subcommand, and any argument that is
  `--repo` or a prefix argparse would expand to it (for example `--rep=`), even
  as another option's value. `compare` may be:
  - `"entries"` for `transcript`, compared as a set of entries;
  - `"blocks"` for peer mail from several senders, compared as a set of
    messages plus each sender's own order.

  Mail from different senders is ordered by a one-second timestamp and then by
  role, so how they interleave may differ between runs. Each sender's own order
  may not.
- `{"raw": {"op": ..., "path": ..., "data": ...}}`: a direct file operation for
  crash-point and malformed-file setups that no command can produce. `op` is
  one of `append_bytes`, `write_file`, `truncate`, `remove`, `make_lock`.
  `data_hex` in place of `data` writes exact bytes, for damage text cannot
  express, such as a multi-byte character cut in half. `make_lock` with
  `age_s` backdates the lock file's modification time by that many seconds, to
  model a lock left by a dead process.
  `json_set` (with `key` and `value`) sets one top-level key of an existing
  JSON object file, as a newer build or damage would leave it.
  `path` is relative to `.pair-programming/`, and `<SID>` stands for the active
  session's id: the one its pointer names, or, when there is no pointer (a
  parked or closed schema-2 session keeps none), the only session in the
  mailbox. `<RECORD>` stands for that session's record file,
  `session.v2.json` or `session.json`, whichever the build wrote: a legacy
  view's older build starts the historic pair on schema 1, so a step that
  damages the record must name it that way. The runner never guesses: a
  pointer that names no session, no pointer with zero or several sessions, or
  zero or two record files refuses the step. `"expect_refused": true` asserts
  that the runner refuses the step.
  `write_tree` (with `tree`: `anchor` or a companion's name, `path`, `data`)
  changes a work file, as a person editing the tree would. Its path is
  relative to that tree and may not enter the mailbox or `.git`.
- `{"parallel": [[...], ...], "invariants": [...], "journal_counts": {...}}`:
  run the commands at once and check only invariants, never exact output. The
  invariants are:
  - `rc_zero`: every command succeeded;
  - `no_invalid_lines`: every journal line is a JSON object with a
    terminator;
  - `journals_contiguous`: each journal holds seq 1..n exactly once.

  `journal_counts` gives the number of records each role's journal must hold.
  A key such as `receipts/codex` or `pushes/claude` counts that facts file
  instead. `receipts_unique` requires one receipt per `(msg_id, generation)`.
  A `parallel` step may carry `env` as well.

A `cmd` step may also carry:

- `max_seconds`: the step fails if the command takes longer (wall time);

- `capture`, `{NAME: regex}`: the first group of each regex, matched against
  the step's raw stdout, is kept as `NAME`;
- `env`, `{VAR: "...${NAME}..."}`: passed to the step, with captured values
  substituted.

Only `PAIR_ENDPOINT_TOKEN` may be set this way, never `PAIR_REPO`. Tokens and
other 64-hex values normalise to `<HEX64>`.

A step's arguments and a `raw` step's path may also say `${NAME}` for a value
an earlier step captured (an artifact id, say). A name never captured refuses
the step; the result is still checked as any argument (`--repo` is refused)
or raw path (confined to the mailbox) is.

A `cmd` step's `compare` chooses how its stdout is matched: exactly (the
default), `entries` (a transcript's entries as a set: same-second entries may
reorder), `blocks` (peer mail from several senders), or `lines` (the lines as
a set, for a listing whose order follows the clock).

### Normalisation

Only what differs between two runs of the same build is replaced: the fixture
root (`<REPO>`), session ids (`<SID>`), times (`<TS>`), unit-id suffixes
(`1-<U>`, and `#1` where shown), commit ids (`<SHA>`), and handoff offer ids
(`offer_id` values and `offer=` in note text become `<OFFER>`; they are drawn
at random per offer, spec U-6). The base commit uses
a fixed date and exact bytes, and every fixture repository sets
`core.autocrlf=false`, so the base is the same on every run and platform.
Artifacts (spec §4a) are labelled in the STATE layer: an artifact's id hashes
a manifest holding its creation time, so each is `<ART-n>`, ordered by its
type and files; a stored file is named by the hash of its bytes, which is
stable, so it keeps a prefix (`<BLOB-xxxxxxxxxxxx>`); generated material,
whose text can hold run-dependent values, is `<GEN-name>`. Line endings compare as `\n`.
In the STATE layer the session the pointer names is `<SID>`; any other
session in the mailbox is `<SID-2>`, `<SID-3>`, ordered by its `created_at`
and work unit, so two sessions never merge under one key.
A companion's root is `<COMP:name>` and their shared temp directory is
`<COMP-PARENT>`. A path printed under any of these placeholders compares in
POSIX form. No-VCS digests (`T:` and 12 hex digits) are content-derived and
always compared exactly. That is why a fixture's companions need a Git
anchor: `.pair-companion.json` names their absolute temp paths, and in a
no-VCS anchor it would be part of the digested content.

Setup refuses paths into `.git` (at any depth) or into the anchor's mailbox
before writing anything, refuses a companion name used twice, and removes
whatever it built if it fails partway.

### Containment

Every fixture runs in a fresh repository under the system temp directory, which
is deleted afterwards. The runner refuses to start if that directory is inside
the invoking directory or a git work tree. It never passes `PAIR_REPO` to a
step, and no step can name its own `--repo`.

A fixture that claims a layer must carry that layer's checks: `rc`, `stdout` and
`stderr` for CLI, and `state` plus `final_state` for STATE. Otherwise it is
rejected before it runs.

Before any file I/O, a `raw` path is refused when it:

- is absolute, has a drive or UNC prefix, is empty or holds a NUL;
- has a `..` segment;
- crosses a symlink, junction or other reparse point;
- resolves outside the mailbox.

`remove` and `truncate` refuse directories.

## Adding a fixture

1. Write the steps only (commands with no expected values) in
   `fixtures/<id>.json`, with `profiles` and `layers`.
2. Capture the expected values from the reference:
   `python run.py --capture fixtures/<id>.json`. This fills `rc`, `stdout`,
   `stderr`, `final_state` and `provenance`.
3. **Read every captured value** and confirm it is the behaviour the protocol
   intends, not merely what the build did. A capture is never regenerated with a
   build under test; the expected values change only by a reviewed edit.
4. Run the fixture three times. It must pass every time.

A deliberate behaviour change keeps both the old and the new expectation, so
the change stays visible in review:

- `python run.py --capture-legacy <old pair.py> --legacy-label <commit>:pair.py
  <fixtures>` records, for each step where the older build behaves
  differently, a `legacy` block with its `rc`, `stdout` and `stderr`. It also
  sets the fixture's `legacy_build`. A crash is stored as the exception's last
  line only (`"stderr_compare": "last_line"`), since the traceback frames name
  the old build's path.
- `python run.py --check-legacy <old pair.py> <fixtures>` runs each fixture's
  legacy view (CLI layer only) against that build. `self-test.py` does this for
  every `legacy_build`, taking the old file from git history, so the recorded
  old behaviour is proven, not only asserted.

## The participant profile

An implementation that joins sessions but does not create or retire them (for
example LocalPilot's native mailbox) claims the **participant profile**:

```sh
python run.py --participant codex=<command> --participant localpilot=<command>
```

- Each named role's steps, and every step that names no role (`status`,
  `transcript`), run on `<command>`. The other roles run on the reference, and
  so does a role-less full-profile command (`replay`, `orphans`), which then
  reads what `<command>` wrote.
- A fixture is selected only when those steps use the participant operations
  (`participant.json` lists them). Every other fixture is reported as
  `SKIP <id>: <reason>`, and the run ends with
  `SELECTED s / TOTAL t / SKIPPED k / FAILED f`.
- `participant.json` also lists the **mandatory** fixtures. It is generated
  from the selection rule and checked in, so a change to it is reviewed. A
  mandatory fixture that is skipped or not run fails the run
  (`MANDATORY_NOT_RUN <id>`).
- The commands that change a standby-seat session (`quota-observe`,
  `override-pause`, `add-standby`, `remove-standby`) run on the reference for
  every role: a participant must honour what they record, and need not offer
  them.
- A fixture that turns on an optional session feature at `start` (listed in
  the runner's `OPTIONAL_FEATURE_FLAGS`) is not selected (`uses
  the optional feature ...`): a participant that does not implement the
  feature refuses such a session by design. It becomes mandatory once the
  participant claims the feature. `--review-snapshot` and `--standby` did so: two
  mandatory fixtures of each have LocalPilot as the unit's owner.
- A fixture `start` that names neither `--review-snapshot` nor
  `--no-review-snapshot` means a session without review snapshots. The
  reference would turn them on by itself for some participant sets, so the
  runner adds `--no-review-snapshot` to such a step; the fixture's own `cmd`
  is unchanged. A `--reference` build must therefore know that flag (skill
  3.17.0 or later). `--check-legacy` and `--capture-legacy` builds get the
  step as written.
- Checking uses the STATE layer plus **obs** instead of the full CLI layer:
  - the exit code of every step;
  - peer mail from `watch` and `peek`, compared as blocks;
  - the `ENDPOINT`, `ENDPOINT_TOKEN`, `ACCEPTED` and `PUSH_RECORDED` lines;
  - for a `status` that succeeds, a required subset: the `SESSION`,
    `AUTHORITY`, `PAUSE`, `ENDPOINT`, `JOURNAL_INVALID` and `WAITING` lines,
    and one health line per participant. For a `status` that refuses, the
    stdout lines it printed before refusing are not part of the contract;
    its exit code and any `REFUSED` or `WRITE_DENIED` line still are;
  - any `REFUSED` or `WRITE_DENIED` line.

  A self-test proves that an implementation with correct state but broken
  output fails.

## Scanner boundary cases

A no-VCS session is owned through a content digest of its files, and that
digest is a boundary only if the scan records links without following them,
fails on anything it cannot read, and prunes exactly what `.pairignore` says.
The fixture format cannot build links or unreadable paths without weakening
its own containment, so `scan_cases.py` holds those cases:

```sh
python scan_cases.py list              # the cases this platform can build
python scan_cases.py build CASE DIR    # CASE's tree under DIR/tree (and DIR/outside)
python scan_cases.py expect CASE DIR   # the reference's outcome on it, as JSON
python scan_cases.py check             # the reference against every case
```

The cases are: a plain tree; the mailbox and `.git` skipped (a nested
`.pair-programming` is not the mailbox); `.pairignore` pruning (`build/**`,
`out/` and a literal prune whole subtrees; `foo/*` never reaches
`foo/bar/x`); a link to an outside directory (a junction on Windows), which
is one `l` row and is never descended; and, on POSIX, an unreadable file, an
unlistable directory, and a file name holding a newline. Another
implementation builds each case, scans `DIR/tree` itself, and compares its
rows and digest (or the path it refused on) with `expect` on the same tree.
A self-test proves that a scanner which follows links or skips unreadable
paths fails.

## Mixed-writer soak

`python soak.py --impl-b "<command>"` runs two implementations against one live
mailbox at once (the reference is `--impl-a` and, by default, `--impl-b`).
Two sessions run in turn, a two-party pair and a three-party session. Each role
has two posters and two readers, one of each per implementation, so each role's
journal, latest record and cursor are written by both builds under the shared
locks. The three-party session also registers an endpoint and accepts and
records pushes through either build, and `status` runs throughout.

A bounded `mailbox lock busy` is retried a few times and reported
(`busy=`, `retried=`); any command that still fails fails the run. An oracle
then checks every journal: no invalid line, a newline-terminated tail,
contiguous sequence numbers, and `latest` naming the last record. It also
checks that every successful post is present exactly once, that every message
was delivered to each recipient and acknowledged, that cursors stay within the
journals, and that receipts are unique. The result is `SOAK ok ...`, or
`SOAK FAIL <check>: <detail>` with exit 1. `--posts` sets the posts per poster
per session (default 200); `--seed` fixes the random choices, not the
interleaving. A self-test proves that a writer which reports success without
writing fails the soak.

## Vendoring

`python vendor.py <dest>` copies the runner, the soak, the scanner cases, README, `participant.json`,
fixtures and a pinned, test-only copy of the reference implementation
(`reference/pair.py`, which the runner uses when present; `--reference`
overrides it) into another repository with `MANIFEST.json` (the source commit and
the sha256 of each file). `python vendor.py --check <dest>` reports any
changed, missing or unlisted file.

## Claiming conformance

An implementation conforms to a profile when every fixture tagged with that
profile passes on the STATE layer. It also passes CLI if it claims the `cli`
profile. Record the suite's commit and the command in the claim. The
`two-party` profile is the Claude+Codex-only behaviour, and it must stay green
in every repository that implements the protocol.

A copy of the fixtures vendored into another repository carries a manifest: the
source commit and the sha256 of each file. It fails its own check when the
manifest and the files disagree.
