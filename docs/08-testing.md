# Test Plan

CI portability controls use native path spellings for shell inspection. The
incognito delegation ledger and background-process lifecycle fixtures start
with existing project material, avoiding empty-project Git setup and any
dependency on a personal commit identity. The incognito fixture preserves its
bytes and directory entries. The background fixture asserts that no repository
is created and its project file survives process cleanup unchanged.

Existing-project broker, launch, claim, sizing, precondition, repetition,
recovery, handoff and verification fixtures likewise seed project material.
For the identity isolation control, run the harness suite with a process-local
`GIT_CONFIG_GLOBAL` naming a disposable file whose `[user]` section contains
only `useConfigOnly = true`, with `GIT_CONFIG_NOSYSTEM=1`. The configuration has
no author identity. Git initialization itself has dedicated isolated controls.

The verification limits controls execute the existing completion check with
different sizing caps, after disabling sizing, and with sizing absent at startup.
They compare durable check results and turn completion for passing, failing,
unavailable and missing checks. Related fixtures exercise unchanged read-only
work, opaque effects, partial errors, checkpoint continuation and planned
exemptions. Resume fixtures count the executed turn, step and phase checks.

Empty-project setup controls (`project_start::tests` and
`session::tests::empty_project_*`) use native Git, disposable homes/configs and
fake providers. They cover empty/runtime-only roots, unborn and existing HEADs,
parent ownership, untouched staged indexes, identity/executable failures,
ordinary/harness runtimes with the envelope both on and off, and terminal
permission denial. The new baseline contains zero tracked files; the first
write is uncommitted and the runtime captures a usable diff baseline. These
tests exercise orchestration, not model task quality.

Mesh renewal controls retain the endpoint's bytes and generation when its lease
expires while atomic replacement is blocked by a real Windows file handle.
Successful renewal rotates the token; expired leases and stale tokens cannot
renew. Store controls cover conditional creation/refusal, retry revalidation,
owned-temp cleanup and preservation of unrelated temporary files. The existing
CLI lease-expiry and lock-wait controls remain unchanged. These are offline
filesystem/protocol tests and require no model server.

Headless checkpoint controls distinguish host-ended and model-ended units.
Real CLI request assertions inspect the next provider boundary while the refused
site remains unapplied; failed-full feedback identifies that write as pending. Answer-led
checkpoint events do not claim a refused write. Original prompts and default-off
controls remain unchanged. Live completion requires independent frozen checks.
When the full check passes at a refused edit, a real-CLI control shows the
negative-assertion edit stays refused with no further unit, retaining the
original test bytes in both opt-in modes. Harness controls show the same for a
weak checker that passes early (global and selective), that a repeated refusal
in that unit neither ends it nor reruns the check, and that a failed check in a
unit the envelope never refused returns ordinary diagnostics first; the repair
is then refused (a second hunk), which ends the unit and lands in the next.
A pressure regression fills the preceding unit with oversized history and
inspects the actual provider request after compaction: the unchanged original
task and the complete synthetic review must both remain, in that order.
The review must also carry the unexecuted edit's identity when the original tool
exchange has been dropped. Pure controls bound the JSON to1024 bytes, preserve
small inputs, explicitly omit oversized inputs and redact credentials. A split
regression keeps the task/review prefix within the same token budget without
orphaning tool replies.

Real CLI controls place a permission-denied opaque shell call between rename
edits, assert its workspace marker was never created, and complete through
verified units in both opt-in modes. Default0 remains blocked. Successful shell
and actual Git exit1 controls still prevent unit checkpoints.

`localpilot-harness/tests/granularity.rs` drives real dispatch for implicit
oversized-line and explicit-range read refusals, oversized writes, permission
denials, a completed nonzero Git command, missing-file I/O and typed backend
absence. These controls keep host refusals neutral without hiding their error
results; policy-looking text from an ordinary failed tool still weakens
reliability. Evidence-counter controls prove neutral observations cannot earn
Strong and do not poison it, and that failure and malformed strikes narrow work
and decay with clean calls and verified units. Existing
failed changed-unit verification and active-unit monotonicity tests remain the
regression boundaries. All fixtures use disposable repositories and fake models.

Selective admission controls in `eval_multi_site.rs` begin with a whole-file
write, a whole-body edit and a single oversized patch. Each is refused before
source changes; following the suggested exact edit completes all four sites
through three verified checkpoints. Default-off controls retain their refusal.
`unit_continuation.rs` checks missing read authority and dirty bases; parser
controls reject mixed edits, ambiguous suggestions and a changed rename pair.
A batched control queues source and test mutations behind the oversized first
edit and proves those calls are not executed before the bounded retry.
The same control with callers queued first still requires a declaration-led
verified chain; caller-only edits cannot establish continuation authority.

`localpilot-patchgen` contract tests cover canonical field/argv boundaries,
stale/expired/partial receipts, denied and cancelled outcomes, legacy provenance,
private environment comparison, and all six forbidden token substitutions.
A separate child test process reserves an intent and holds the real file lock;
the parent observes contention, kills/waits for the child, then verifies lock
release and durable refusal to replay the unfinished intent. Linked worktrees
share the same authority identity. The ignored child helper runs through that
parent test, rather than representing skipped behavioural coverage. These test
the library contracts; the existing CLI is not yet migrated to them.

Native proposal fixtures install harmless hook/diff-helper markers and first
prove ordinary Git can execute them, then exercise actual proposal/summary/
promotion calls and verify the markers do not change. Active filter attributes
refuse before checkout; unused configured filters remain compatible. Sentinel-
named filters, bounded Unicode diffs, Windows directory junctions and Unix
committed symlink escapes have negative controls. These checks require Git
`check-attr --source` support for attributes in pinned source trees.

Inspection fixtures verify stable actual source identity, retained origin across
extra proposal commits, scope refusal, dirty/untracked/undeclared-cache refusal,
legacy origin refusal and target movement. A regression fixture first failed
because dropping a persisted review removed its worktree; both the corrected
handle lifecycle and real CLI display/reopen/promotion are tested. Preflight
tests resolve the base's Cargo plan while the proposed config requests a shell,
with no marker/build/authority event produced. CLI tests inspect the actual
installed trusted toolchain; pure report tests use nonexecutable host bytes to
prove no executable-version probe occurs.

Binary inspection also pins a filename beginning `--config=` as literal source,
not Git options. Newly created scoped files are staged inside the disposable
worktree before the produced-diff scope check, so untracked additions cannot
silently disappear from that comparison. No-op/out-of-scope refusal remains.

Context-accounting regressions in `localpilot-harness/tests/session.rs` cover
complete-input calibration, reset after model/provider switches, instruction
preservation and automatic/manual/forced compaction. `tests/broker.rs` verifies
that revealing a tool updates both the gauge and the next request's schema
estimate. `tests/repeat_guard.rs` covers consecutive observations, productive
edit/test loops, changing polling results, steering and explicit cost budgets.

Answer-only regressions in `localpilot-harness/tests/answer_only.rs` verify
adjacent current-turn context, stored-history isolation, audit equality,
attachments, repair retries, normal-session compatibility and unsolicited
tool refusal under bypass. Uplift tests verify real LocalBench receipt import
when `LOCALPILOT_TEST_LOCALBENCH` points at its binary, solver-mode binding,
and refusal to resume an answer-only run from a historical baseline.


Mesh tool trace controls exercise wrapped success/error, raw predispatch refusal,
nonrecursive envelope handling, multiline output, control characters, sensitive
values and Unicode byte bounds. A native owner replay verifies an echo execution
and an opaque Python command refusal under the unchanged permission floor.

Native Python owner fixtures commit a small original `pytest.py` entry point
that discovers and runs their actual standard-library unittest cases. This is a
fixture adapter for the automatic verification command, not a pytest
implementation. Automatic production selection now uses layout evidence and
interpreter module availability; a discoverable fixture adapter follows the
same module lookup semantics as `python -m pytest`. Source-only units
still use native syntax fallback; final verification rejects zero discovered
tests and failing assertions. Runner/test markers prove execution. A control
disables site packages to prove the fixture needs no ambient pytest installation.
Real Python projects still need the dependencies required by their verifier.
Verification-target tests run actual Python with site packages disabled to prove
unittest pass, failure, missing imports and zero-case refusal, plus configured
missing-pytest failure. Parsed configuration distinguishes actual pytest tables
from comments. A controlled local module proves installed-module selection and
nonzero-exit propagation; it does not substitute for a real pytest quality run.
Stack/override precedence and the unchanged Unknown command class are pinned.
Failure assertions extract only the latest native verifier-retry message,
redact before a 2,048-byte UTF-8 cap, and exclude prompts and tool schemas.

Session scratch behavior is pinned through the sandbox profile/lease matrix,
canonical symlink/junction escapes and owned-directory lifecycle, real file and
foreground/background shell dispatch, exact structured-command grants, child
environment, host setup, session new/resume/fork/close/drop and prompt replacement.
Opaque expansion/provider targets remain gated, including under bypass. The
compaction fixtures reserve headroom for the scratch authority cue and assert
it appears once in the combined system message. No model endpoint or user store
is required for these checks; temporary parents and outside targets are owned
test fixtures.

Windows command cleanup is covered by the tools crate's drop/timeout
tests and `localpilot-harness`'s cancellation integration test. The Win32 shim's
`ffi::job::tests` additionally checks an exited parent's live descendant,
independent job isolation, and injected setup failures before/after assignment.
Run these under workspace parallel load as well as the package gate: the
original detached `taskkill` failure appeared only under load.
Background tests cover cancellation during startup grace, stop and session close.

## Automatic Work Sizing

`localpilot-cli/tests/eval_multi_site.rs` drives the actual CLI with an offline
scripted provider and isolated repositories/configuration. Selective rename
controls verify declaration-led four-site completion through three checkpoints
and an actual passing full check; call substitutions, mixed edits, dirty bases,
failed writes, opaque launches, missing verification, pair switching and unit
limits cannot gain completion. Configuration controls refuse project enablement
and values above the ceiling before provider requests. Legacy global-unit and
default-off behavior remain independently covered. Harness unit controls prove
that unavailable read authority and a verifier that moves material earn no
selective checkpoint. Parser tests distinguish code identifiers in f-strings
from string/comment content and reject unsupported/bounded input.

These deterministic checks establish the continuation mechanism and its refusal
boundaries. They do not establish a live model-quality improvement or authorize
changing the default.

The production-dispatch scenarios also cover short whole-file text larger in
bytes than its line count, byte-small files exceeding the line cap, tightened
line configuration, and denied reads preceding content-dependent limits.
Large files still require pages; the long-line scenario proves explicit-page
output remains bounded and retained. No user stores or model endpoints are used.

`localpilot-harness/tests/granularity.rs` drives the real shared runtime with
fake providers: oversized/whole-file requests, explicit pages, cumulative edits,
UTF-8 giant-line retention, unavailable verification, recorded passing checks,
oversized plan refusal with coverage/order intact, durable fresh-runtime resume,
opaque shell refusal before commit, malformed observations, stream truncation and
actual compaction. Pure `granularity::tests` cross context sizes independently
with weak/strong/unknown/malformed evidence, stricter caps and active-unit
monotonicity. No GPU or model name is required. Portable file/diff limits are the
same on Windows, Linux and macOS; platform shell fixtures use their existing
explicit platform branches. Live model checks remain opportunistic.

Artifact/binary controls in `resume::artifact_tests` cover narrow Windows/POSIX
path patterns, Git staging/tracking/ignores, initial dirty state, binary add,
modify/delete/revert/rename accounting, exact and aggregate byte limits, and
real symlink/junction paths refused before content hashing. The dispatch tests
also exercise Python artifact creation plus an explicit binary-content check,
generated-only opaque commands still requiring verification, and checkpoint
reinspection excluding artifacts produced by the passing check from its commit.
Durable inspection metadata must survive event-log replay; store migrations
preserve older payloads and reject unsupported future format versions.
Discard controls preserve excluded artifacts/execution evidence without ignore
rules while restoring/removing material attempts. Git pathspec-like file names
remain literal during diff accounting and cleanup, including over-budget binaries.

## Retrieval-Quality Measurement

Two harnesses measure whether retrieval returns the *right* things, as distinct
from how much it returns or how fast.

**Session spans** — `tests/span_retrieval_quality.rs`. Runs in CI, offline and
deterministic, over a **synthetic** corpus: a query built from a distinctive
string in a real transcript *is* transcript content, so a real-corpus query set
could not be committed. Reports recall, precision and MRR per query class, plus a
dense arm scored from a committed vector fixture.

**Accepted memory** — `examples/memory_retrieval_quality.rs`. Not a committed
test, because its judgment set names real memory ids and lives outside this
repository. It measures `context_hits` — the function that decides what the model
actually receives; measuring the store instead would score a component the model
never sees. With no embedding endpoint configured the path is pure keyword search,
which is the shipped default and deterministic.

Its scoring rules are fixed *before* any measurement, because a harness that
decides them while being written decides them to suit whatever it already
produces:

- A returned id absent from the frozen judgments is **`UNJUDGED`**, never counted
  as irrelevant. Scoring it wrong understates precision, because a genuinely
  relevant memory that never reached the candidate pool would be counted as a
  wrong answer.
- **Precision is reported as bounds**, never a point — a lower bound counting
  unjudged as wrong, an upper counting them as right. When they are far apart the
  honest statement is that the measurement is not precise enough, not that the
  truth is in the middle.
- **Judgment coverage ships with every number.** A precision at 40% coverage and
  one at 95% are not comparable, and a report omitting it invites that comparison.
- What is reported is **known-positive recall**, never "recall" unqualified. The
  denominator is the judged-relevant set, which is a floor: a relevant memory
  absent from the pool *and* never returned is invisible to every mechanism here.
- A judgment set is addressed by the **SHA-256 of its qrels file**, checked before
  any number taken against it is quoted. A top-up creates a new revision with a
  new hash rather than being folded in — adding judgments can change every number
  already reported.

Both harnesses include a **negative class**: queries whose correct answer is to
return nothing. Over-retrieval is invisible to recall — a system that answers
everything scores perfectly — so without it the other numbers cannot be trusted.

## Test Layers

### Unit Tests

Required for:

- parsers
- config precedence
- redaction
- path normalization
- command classification
- rule verdicts
- provider event parsing

### Integration Tests

Required for:

- fake provider + tool loop
- harness intake with fake provider
- harness plan with fake provider
- harness resume with fake provider
- permission prompts with scripted decisions
- session persistence
- cancellation during streaming/tool execution

### Terminal UI Tests

The full-screen UI is split at the terminal boundary so deterministic tests do
not need a real console:

- `cargo test -p localpilot-terminal-ui` covers stable content anchors,
  mixed framed/collapsed/pinned projection equivalence, 10k-item visible-row
  virtualization, grapheme/display-width editing, selection fidelity, lifecycle
  routing, held/new-output state, atomic text/image editor units, completion and
  search overlays, and 120x30/80x24/40x20 Ratatui `TestBackend` frames across
  semantic themes and no-color mode.
- Default-theme frame tests also lock the screenshot-measured application
  canvas, filled prompt/composer surfaces, one-edge composer focus, neutral
  scrollbar, outer margins, pending-prompt label, and identical in-flow/pinned
  prompt geometry.
- `cargo test -p localpilot --features tui --bin localpilot` covers the
  Crossterm host selector, provider-neutral runtime-event mapping, key mapping,
  ANSI terminal-mode ordering, best-effort workspace Git metadata, and recorded
  RuntimeEvent replay through FollowBottom and Held viewport states. Host-state
  tests also cover plain-submit versus newline, Escape cancellation, ordered
  pending typeahead, trust-gate Ctrl+C precedence, approval denial, local prompt
  timestamps, async workspace-file completion, reverse/timeline search routing,
  mouse selection/scrollbar gestures, contextual timeline-copy/composer-paste
  right-click routing, opt-in copy-on-select, isolated clipboard-image
  attachments, and
  external-editor command resolution plus terminal leave/re-entry ordering. The
  same host tests pin the truthful slash catalog, configured-provider `/model`
  values, contained quick/full help, help wheel/thumb navigation, cancelable
  whole-UI theme preview and mouse selection, contained settings and bounded
  two-pane tracked-diff review, role-labeled screen-reader frames and dialogs,
  bounded four-row/expanded tool details with target-aware lifecycle headlines,
  envelope-free muted output, elapsed time, source-versus-retained bounds,
  width-specific disclosure counts, wide metadata alignment with stable byte hits,
  F7/F8 reading-order focus, Enter/Escape and prefix-click parity, headline-row
  anchoring across expansion, deterministic bottom clamping, focus cues across
  color/no-color/screen-reader modes, ordinary-input focus release, and compact
  versus comfortable density without weakening the narration separator,
  fixed two-head/six-tail failure previews, state-change cache invalidation,
  omission-aware source-byte hits and visible-only copy markers, and narrow
  Unicode/no-color/screen-reader tail cues,
  opt-in three-success grouping boundaries, reversible collapsed/expanded
  geometry, group focus and prefix-click parity, collapsed-member anchors,
  search reveal, nonselectable synthetic summaries, counted cross-group copy,
  reasoning-row focus, expansion, prefix click, chevron and search reveal, with
  one-line and hidden reasoning left out of the focus order, the three `/think`
  states, with full also covering later text and surviving a clear,
  no-color/screen-reader disclosure, config propagation, and raw-item export,
  tool-proven assistant-progress reclassification across success, failure,
  cancellation, question, and reasoning boundaries; stable geometry/selection/
  search/export; grouped-tool integration; hollow-versus-filled no-color cues;
  explicit screen-reader progress labels; and final/no-tool answer invariants,
  Unicode wrapping, connector geometry, visible-only collapsed copy, bounded exit
  preview, full-result search reveal, and
  conservative unified-diff styling across default/no-color/colorblind modes,
  local refusal during
  active work, host-aware live profile/background/effort controls, Ctrl+Q slash
  routing without prompt enqueue, truthful no-handle refusal, and the full
  `ask_user` lifecycle: bounded typed schema, pending/
  resolved row identity, numbered modal, automatic Other editor, keyboard/mouse
  focus, Escape/closed-host cancellation, screen-reader projection and buffered
  reply cleanup. Backend-neutral question tests also pin long-answer growth,
  caret-following overflow at both ends, a visible scrollbar, grapheme-safe
  editing, exact stored-answer submission, and narrow resize/screen-reader
  reflow. Workspace-trust coverage separately pins full-width numbered
  rendering, keyboard/mouse focus, session-only versus persistent outcomes,
  deny-safe Escape, screen-reader current-selection text, selection-copy
  precedence, and double-Ctrl+C exit without touching the real trust store.
  Tests also preserve the invariant that slash input never enters the provider
  FIFO or prompt-history store.
- Active-operation pump tests use delayed synthetic key availability to prove
  input is serviced between activity frames and that scheduler-bunched text plus
  one Enter produces exactly one queued prompt. Paste seams separately pin a
  zero-timeout ordinary-key probe, permanent retirement after `Event::Paste`,
  and retained atomic multiline fallback behavior. Backend-neutral tests pin
  heartbeat motion, `MM:SS`/`HH:MM:SS` elapsed formatting, operation-label
  lifecycle, the silent 20 Hz redraw, and the `Compacting` footer contract.
- PTY checks support lifecycle diagnostics, but a physical Windows Terminal run
  gates visible terminal behavior. A snapshot or PTY result alone is not proof
  of mouse, clipboard, wide-glyph, or terminal-restore parity.

Ctrl+C has an explicit state-matrix test. Selected text copies first. With no
selection, a typed composer is atomically stashed and cleared without arming
exit; active work then cancels on the next empty-composer press and exits on the
following consecutive press. An idle typed composer clears before the ordinary
empty-composer arm/exit pair. Busy-empty and idle-empty retain their cancel/exit
and arm/exit pairs. Any other input disarms pending exit, and a host-level test
proves draft clearing does not cancel the active token.

Stream projection tests separately pin that leading CR/LF is removed only when
opening a new assistant/reasoning item, whitespace-only openers create no row,
raw byte accounting is retained, mid-segment newlines survive, post-tool
segments use the same rule, and Ratatui renders the item glyph beside first-row
prose.

Interactive-research tests pin the cross-layer completion contract: the next
provider history contains the topic, numbered finding, and source; the normal
event log persists exactly one named research-origin assistant message; resume
replays it once while still hiding unrelated synthetic repairs; and the chat
projection retains provenance, a report pointer, an open question, omission
counts, and pre-truncation redaction within 4 KiB while the disk report remains
complete. Blank, in-flight, failed, and partial-result boundaries are tested
separately.
Terminal restore tests must cover normal exit, partial setup, post-entry errors,
panic, and the later signal/suspension paths as those paths are added.

### Golden-Task Evals

The worker loop needs an eval suite before higher-level features are built. Unit
tests prove contracts; evals prove the agent actually completes work.

Golden tasks should be small, deterministic repositories with expected outcomes:

- create a tiny CLI
- add a parser branch
- fix a failing test
- edit docs and code together
- recover from a bad tool result
- pause/resume after a fake quota window

Each task records:

- success/failure
- number of model turns
- tool calls
- retries/recoveries
- token usage
- final git diff
- test output

The eval provider can be fake at first, then optional live-provider runs can be
added behind credentials. The scorecard should be tracked over time.

#### Machine-readable scorecard

Pair-seat evaluation retains its own result rows and independent adjudication;
it does not emit this harness scorecard (ADR-0212). Review delivery/provenance,
missing verdicts and submitted versus fallback trees need distinct fields.
Unavailable harness quality/process facts must not be substituted with verdict
acceptance or scripted agreement. Synthetic native controls are excluded from
live model-quality counts. See [mesh-model-evaluation.md](mesh-model-evaluation.md).

Each golden-task run emits a structured `Scorecard` (JSON) so a benchmark can
grade the *harness* on more than a single pass/fail bit. It is the cross-corpus
contract: an in-repo runner and an external runner both produce the same shape.
The blocks are derived deterministically from artefacts the loop already
produces — the captured diff and the session event trace — so the offline path
stays reproducible.

| Layer | Fields | Source |
| --- | --- | --- |
| `results` | `passed`, `regression_safe`, `partial_credit`, `tests_total`, `tests_passed` | the task's own grading |
| `quality` | `diff_added`/`diff_removed`/`diff_files`, `vs_gold_ratio`, `format_clean`/`lint_clean`/`typecheck_clean`, `complexity_delta`, `tests_added` | the captured `git diff` + the quality gate's check outcomes |
| `process` | `tool_calls`, `redundant_calls`, `reproduce_before_fix`, `test_before_done`, `retrieval_used`/`retrieval_count`, `exit_reason`, `recovered_after_failure`, `discipline` | the session event log via `EvidenceLedger` |
| `speed` | `wall_ms`, `input_tokens`, `output_tokens` | runner-measured + reported usage |

`speed` is a reported guardrail, never the headline metric — correctness gates,
then quality and process rank. Nullable fields (`vs_gold_ratio`,
`complexity_delta`, `discipline`) serialize as `null` rather than being omitted,
so the shape is stable. The one-line discipline scorecard
(`tool-discipline scorecard: …`, consumed by LocalBench's TDS pipeline) is
unchanged; the JSON scorecard is the structured superset. Run it with:

```powershell
cargo test -p localpilot-harness --test evals -- --nocapture
```

#### Emitting a scorecard headless (`localpilot eval`)

`localpilot eval` runs the agent on one problem in the current workspace (a git
repository) and prints the capability scorecard JSON to stdout — the solver entry
point an external benchmark runner drives. It uses the same harness a real
session does, captures the produced diff + the session event trace, and assembles
the scorecard via the shared `build_scorecard`. Only the JSON reaches stdout
(model output is suppressed), so the line is pipe-safe.

```powershell
localpilot eval "<problem statement>" --model <m> --arm full --task <id> `
    --test "cargo test -q" --gold-diff gold.diff
```

`--test <cmd>` grades `results` (exit 0 = passed); omit it to emit an **ungraded**
run for an external grader (a benchmark's own container) to fill `results` after
applying the diff. `--gold-diff` supplies the gold patch for the `vs_gold_ratio`.

#### First-party capability corpus

A second corpus of original tasks lives under
`crates/localpilot-harness/tests/corpus/<id>/`. Each task is a small, buggy,
self-contained Rust unit with its own failing→passing test:

- `task.json` — `id`, `entry` file name, and a reworded `problem` statement;
- `base/<entry>` — the workspace with the bug present (its test is red);
- `gold/<entry>` — the reference fix (its test is green).

These fixtures are **authored for this repository** — never copied from an
external benchmark — so the corpus is clean-room-clean and contamination-proof.
The runner materializes a task's base workspace, drives the harness loop
headless to produce a fix, captures the diff and emits the scorecard, then grades
by building and running the task's own test **in isolation** (a throwaway crate
graded with `cargo test`, so grading never pollutes the loop's workspace). The
`vs_gold_ratio` is computed against the gold patch.

Offline (default) the loop is driven by the scripted fake provider applying the
gold solution, which proves the runner mechanics deterministically; a live model
path is gated behind `LOCALPILOT_LIVE_TESTS`. A companion extraction helper scans
a repository's history for the commit that flips a grader red→green and emits a
reviewable fixture stub for a human to curate into a task.

```powershell
cargo test -p localpilot-harness --test first_party -- --nocapture
```

#### Pair-seat evaluation

`crates/localpilot-mesh/seat-eval/` measures a model in LocalPilot's pair
seat (`localpilot mesh run`), where the golden tasks above measure a single
agent. A pair session needs a second participant and a review protocol, so
it has its own driver:

- `owner` cells hand a frozen task to LocalPilot and grade the result with a
  hidden test;
- `review-bad` and `review-good` cells ask LocalPilot to review a change with a
  planted defect, and the same change done correctly, and count false AGREEs
  and false REVISEs.

Live evaluation is run by hand (see its README). CI runs `drive.py check`
and the driver unittests through `mesh_seat_eval`. Checks verify frozen hashes,
passing visible suites, hidden clean/planted discrimination, and the versioned
control's bool assertions against the planted implementation. Driver tests
exercise version selection, legacy run names, recorded identity on successful
and failed reviews, refusal of unknown cases, and existing cleanup safety.

Legacy `roman-v1` remains the default; explicit `--review-case roman-v2` adds
bool coverage to the clean control without changing historical fixtures. Raw
false-revision flags compare expected decisions; finding truth/severity is
adjudicated separately under the criteria in the driver README.

Owner driver controls use real children that write their final journal and exit
before the next poll. They cover final escalation, late submission without a
scripted agreement, and absent journals and session records. Stub lifecycle
controls cover normal live submission, one hidden measurement, actual session
completion, independent escalation/request facts, and exit during hidden testing
or delivery wait. Final-tree fallback and the first live-request observed tree
have separate provenance; neither a passing hidden test nor exit zero implies
protocol completion. Frozen fixtures and historical rows stay unchanged.

Owner deadline controls exercise actual child completion during exit grace and
termination with zero grace. An injected monotonic clock makes slow synchronous
pair/hidden work and remaining-budget polling deterministic while cleanup still
stops real children. Controls separate loop overrun, actual exit wait, live
hidden testing and fallback assessment, verify the successful completion path,
and preserve selected timing settings on failed rows without invented elapsed
times. CLI help, nonnegative owner-only grace and unchanged defaults are checked;
review wait semantics remain independent of native turn timeouts.

Review provenance controls cover native malformed, wrong and stale manifests
without a model turn, valid zero-tool model judgement, integrity recheck after
tree mutation, and skipped stale-unit posts. Capture remains disabled in these
controls. Fixed-category traces are redacted and bounded; privacy/bounds controls
exercise the production formatter. Driver controls reject missing/legacy,
malformed, oversized, duplicate and mismatched post evidence, preserve raw
protocol scoring, and exclude unknown/incomplete origins from model-only counts.
The full driver/native replay verifies actual rows for clean and planted
automatic refusals; these controls are plumbing evidence, not model quality.

Review diagnostic capture is opt-in. CLI tests exercise the production judgement
and native mock-provider timeout/repair path. Resolved deadline metadata is
tested for builtin and explicit configuration, including zero. Driver controls
separate a repaired runtime timeout, exhausted repair and a real child-process
wall kill, preserve failed-row metadata, and mark legacy/incomplete traces.
These checks do not require response capture or a live model. CLI tests also
exercise the production judgement and observer seams with scripted initial/repair responses: valid repair,
both failures, empty/syntax/schema/validation distinctions, absent turn text,
disabled capture and injected write failure. Capture tests cover canonical
redaction before UTF-8 truncation, prompt exclusion, fresh-file/mailbox refusal
and the 1 MiB cap even with JSON-escaped text. Driver tests verify explicit
forwarding, retained artifact identity on failure and refusal to reuse an
orphan diagnostic filename. Live reruns preserve captures with each run's case
and fixture hashes; they are not required for these offline invariants.

```powershell
python crates/localpilot-mesh/seat-eval/drive.py check
```

#### LLM-as-judge quality rubric

A judge model scores the quality dimensions static signals cannot see —
readability, idiomatic style, the right abstraction, and latent-bug risk — and
records the result in the scorecard's optional `judge` block (`null` when no
judge ran). The rubric and prompt are **original** artefacts (in
`crates/localpilot-harness/src/judge.rs`); each dimension is scored `1..=5`,
higher is better, and `overall` is their mean.

The discipline that makes the scores trustworthy is built in:

- **Blinded.** Single-solution scoring puts no arm identity in the prompt, so the
  judge cannot tell LocalPilot from a baseline. A comparative preference call
  presents the two solutions in a **seed-randomized order** and maps the verdict
  back, so position is not a tell.
- **Stronger judge.** The judge model must be stronger than the subject model;
  the caller configures it. (Pairing a weak judge with the subject is a known
  failure mode — the scores would be meaningless.)
- **Offline-deterministic.** Scoring answers from a prompt-addressed cache (a
  stable FNV key), so CI never calls a model; the live path is opportunistic and
  caches its response.
- **Calibrated.** `cohens_kappa` scores the judge's labels against a
  human-labelled sample, so agreement is **reported, not assumed**. Pair the
  judge with the deterministic static signals — never rely on it alone.
- **Ranking self-test (prove the instrument before trusting it).** A cheap,
  per-run gate that complements calibration: `ranking_selftest_offline` scores a
  set of **authored** fixture pairs (`RANKING_FIXTURES` — each a `better` and a
  `worse` solution to the same task, original to this repo) and requires the judge
  to score every `better` strictly above its `worse`. If it cannot — an inverted
  or a flat judge — `score_offline_gated` refuses to score
  (`JudgeError::Untrustworthy`, naming the failed fixture) rather than emit a
  believed-but-wrong number. This runs **offline with no model** (the fixtures are
  scored from the cache), so it is the CI gate; `ranking_selftest_live` runs the
  same check against a real judge model and is **opportunistic** (the offline
  gate-logic test is the accepted bar — D008). Calibration answers "does the judge
  agree with a human?"; the ranking self-test answers the cheaper, always-checked
  "can the judge tell better from worse at all?"

The judge is a complement to, not a replacement for, the deterministic `quality`
block. Treat its absolute scores with caution and prefer **deltas between
blinded arms**.

### Snapshot Tests

Useful for:

- CLI help
- error messages
- TUI render output
- `brief.md` rendering
- `PROGRESS.md` rendering
- generated prompts
- worker loop event traces

### Live Tests

Live provider tests must be opt-in:

```powershell
$env:LOCALPILOT_LIVE_TESTS = "1"
cargo test --test live_provider
```

Live tests must:

- skip when credentials are absent
- avoid destructive tools
- keep prompts minimal
- never run in default CI

## Lesson Lab Acceptance Corpus

The lesson lab is accepted on deterministic, offline tests. No model, network
or download is needed to run them. Each row names the situation, where it is
proven, and how far up the real call path the test starts.

Entry points, from the outside in:
- **run** — a real completed harness run (`harness_cmd` tests, through
  `resume_with_provider` with a scripted provider);
- **command** — the function behind a `localpilot lab …` or `learning review …`
  command (`lab_cmd` tests);
- **adapter** — the function that command calls, with the external program
  replaced by a stand-in (`localpilot-localmind/tests/`);
- **engine** — LocalMind's own tests at the pinned revision
  (`external/localmind`).

| Situation | Proven by | Entry |
|---|---|---|
| An earned lesson: facts, hindsight, candidate, Logic result, review cards | `a_completed_run_offers_an_earned_lesson_with_its_hindsight_and_facts` | run |
| No lesson / unknown cause (safe abstention), recorded only on request | `a_completed_run_that_earns_no_lesson_queues_nothing_by_default`; `an_abstention_queues_nothing_unless_the_project_asks`; engine `case_*` in `hindsight_distillation.rs` | run, adapter, engine |
| Needs review (a lesson over a damaged or incomplete record) | `a_lesson_over_a_damaged_log_is_kept_for_review_not_queued_as_a_lesson` | adapter |
| Malformed or invented evidence from the model | `a_reply_that_keeps_breaking_the_contract_gets_one_repair_and_no_more`; engine `an_invented_id_is_refused_and_named_in_the_repair`, `truncated_json_twice_ends_in_a_fallback_that_invents_nothing` | adapter, engine |
| No model or unreachable model (fallback) | `an_unreachable_model_is_recorded_for_review_with_the_facts_and_no_cause`; `a_project_with_learning_off_spends_no_model_call` | adapter |
| Redaction | `nothing_the_logic_run_stores_carries_what_capture_redacted`; `capture_redacts_what_the_event_store_does_not_know_to` | adapter |
| Not executable (preference, intent, unsafe, style) | `preferences_intent_unsafe_actions_and_unverifiable_style_are_honestly_not_executable`; `a_lesson_no_test_can_judge_says_why_in_review_and_keeps_its_review_path` | adapter |
| Logic verdicts and the full reason table | `verdict_table`; `logic_can_never_claim_supported_contradicted_or_inconclusive` | adapter |
| Replay valid, and each way it is invalid | `yes_runs_the_previewed_replay_and_the_result_reaches_review`; `replay_lab.rs` | command, adapter |
| Supported | `a_confirmed_uplift_run_reaches_review_through_the_real_localbench` (real `localbench`, local only); `the_arms_differ_only_in_the_seeded_lesson_and_a_passing_treatment_is_supported` | command, adapter |
| Harmful, both-pass, both-fail | `no_effect_and_harm_are_results_and_stay_distinct_from_invalid`; `a_harmful_result_routes_accepted_memory_to_review_only_when_asked`; engine `a_harmful_result_holds_a_lesson_for_a_person_in_every_mode` | adapter, engine |
| The verdict interpretation table | `review_verdict_mapping`; engine `every_verdict_is_named_and_explained_and_no_tier_overclaims` | adapter, engine |
| Infrastructure failure | `a_missing_program_is_an_infrastructure_failure`; `a_root_that_cannot_be_made_is_an_infrastructure_failure`; `half_a_pair_or_a_stopped_run_is_invalid_with_its_reason` | adapter |
| Cancelled, timed out, over a ceiling | `a_cancelled_run_is_an_invalid_experiment_not_a_finding`; `a_timeout_is_a_breached_budget_and_the_worktree_goes`; `a_breached_ceiling_cancels_the_run_and_is_never_a_partial_verdict`; `a_run_cancelled_between_the_arms_is_invalid_and_its_baseline_is_only_offered` | adapter |
| Process-tree cleanup on cancel | `cancelling_reaps_the_whole_tree_as_its_effect_shows`; `cancelling_the_real_runner_reaps_the_process_tree` | adapter |
| Stale results, rewrite, split, history | `a_changed_candidate_leaves_its_result_stale_and_its_assignment_unusable`; `a_rewritten_lesson_is_history_to_the_lab_and_the_rewrite_starts_untested`; engine `review_cards.rs`, `experiment_persistence.rs` | adapter, command, engine |
| A result cannot promote itself | engine `a_supported_result_cannot_promote_itself_through_any_entry_point`, `no_tool_decides_rewrites_or_promotes_a_review_item` | engine |
| Authorization, opt-in and headless refusal | `an_uplift_run_starts_only_from_an_explicit_confirmed_command`; `nothing_runs_without_a_confirmation`; `the_permission_gate_still_decides_and_a_headless_ask_is_denied` | command, adapter |
| A rerun request runs nothing | `a_rerun_request_is_shown_and_starts_nothing_until_a_person_runs_it` | command |

Limits of this corpus, stated plainly:
- The uplift outcomes other than `Supported` are proven at the adapter, with a
  stand-in for the `localbench` program. Only `Supported` and a denied command
  go through the real binary.
- The real-binary tests run only where `LOCALPILOT_TEST_LOCALBENCH` names a
  `localbench` with the per-arm surface. CI does not build one, so there they
  print a notice and skip.
- Everything here proves the contracts, the runners and the review path. None
  of it shows that a lesson helps a model.

Live, opt-in tests (they reach a model server and are never required):

| Test | Environment |
|---|---|
| `run_hindsight_live` — the distiller over six frozen cases, both strategies, with latency | `LOCALPILOT_LIVE_TESTS`, `LOCALPILOT_LIVE_BASE_URL`, `LOCALPILOT_LIVE_MODEL` |
| `a_live_uplift_project_is_laid_down_on_request`, `a_live_uplift_run_is_confirmed_at_the_prompt_on_request` | `LOCALPILOT_LIVE_TESTS`, `LOCALPILOT_LIVE_UPLIFT_DIR`, `LOCALPILOT_LIVE_MODEL`, `LOCALPILOT_TEST_LOCALBENCH`, `LOCALPILOT_LIVE_SOLVER` |

The terminal-review tests build only with the `tui` feature. Run
`cargo test -p localpilot --features tui --bin localpilot` as well as
`cargo test --workspace`; the workspace run alone does not compile them.

## Fixture Policy

Fixtures must be authored for this repository. Do not copy fixtures from
closed-source tools or leaked projects.

Allowed fixtures:

- hand-written API responses based on public docs
- fake provider event streams
- small temporary repos
- generated files used only for tests

## Required MVP Tests

### Config

- default config loads
- project config overrides user config
- env overrides project config
- CLI overrides env
- secrets are redacted in debug output

### Provider

- text request translates correctly
- tool schema translates correctly
- streaming text parses correctly
- streaming tool call parses correctly
- reasoning/thinking events parse correctly
- malformed stream returns typed error
- quota reset metadata is classified correctly

### Tools

- read file in workspace
- deny read outside workspace
- write file in workspace
- deny write outside workspace
- edit exact match
- reject ambiguous edit
- shell read-only allowed
- shell destructive denied in non-interactive mode

### Harness

- parse valid brief
- reject brief missing required section
- parse valid progress
- reject progress with duplicate step number
- next incomplete step selection
- mark step complete
- attempt counter increment
- rule retry path
- rule discard path
- replan cap
- golden-task smoke scenario
- quota pause/resume at a step boundary

### Recovery

- slash flood outside code is detected
- slash-like content inside fenced code is not detected
- repeated-token loop is detected only after a threshold
- malformed tool calls trigger recovery
- exhausted recovery cannot complete a harness step

### Context

- compaction preserves tool-result pairing
- compaction preserves current step contract
- memory injection respects token caps
- stale memory is not injected when relevance is below threshold

### Store

- transcript write/read round trip
- interrupted write leaves no corrupt session
- redaction before persistence

## CI Matrix

Platforms:

- Windows latest
- Ubuntu latest
- macOS latest

Commands:

```powershell
cargo fmt --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo check --workspace
```

Linux executes every workspace package in a named, resource-capped nextest
step; process-heavy tools and the harness corpus retain their serial execution.
`cargo test -p localpilot --test linux_ci_coverage` compares the gating job's
Linux test steps with `cargo metadata --offline --no-deps`. Adding or removing a
workspace package requires the matching workflow change. Build-only steps,
comments, other platforms, and the separate coverage job do not satisfy this
guard.

The `proposal-validation` nextest group permits at most two execution fixtures at
once. These fixtures hash real installed toolchains and run dependency-free Cargo
tests; debug builds can take over a minute. Crash boundaries run as separate
tests with actual subprocess exit, bounded by the existing five-minute test
deadline. Execution workers have a three-minute controller timeout; common-service
crash/concurrency workers have a four-minute controller timeout. Ignored helpers are
invoked by those tests. Coverage includes a crash after writing Passed evidence
but before journal completion: the stored receipt alone must never authorize a
new run or promotion reservation.

Windows CI jobs allow60 minutes for the complete workspace, embedded workspace
and TUI sequence. The previous45-minute whole-job cap interrupted runs after
all4033 workspace tests passed. This job budget does not change the five-minute
individual test deadline, child-controller limits or proposal execution budgets;
Linux/macOS retain their45-minute whole-job cap.

Patch-generation tests also terminate subprocesses before promotion reservation,
before Git, after Git, after the associated state write and after journal finish.
These fixtures check the durable ref goal and unfinished-authority behavior.
Receipt regressions reject modified output and failed runs relabeled as passing;
the common-service integration runs real Cargo validation, promotes through the
shared transaction and checks the existing build/reload stages separately.
A compiled marker executable verifies that static Git ignores a project-local
program placed first on PATH. Ignored worker tests are invoked only by their
own parent fixtures, rather than as standalone checks.

Common-service subprocess tests cover reservation before Git, source change
before application-state persistence, and state persistence before journal
completion. Recovery refuses stale reviews, changed/missing state and dirty
targets, then reconciles only exact journaled checkpoints. Competing direct and
orchestrated callers yield one promotion. State-writer tests cover unfinished
authority and reload handoff before child wait. A deleted lock-file control must
fail closed. Historical-evidence tests change output while preserving a valid run
UUID and verify that the actual display refuses a currently-verified label.

Actual TUI pump tests require separate execution and promotion dialogs, enforce a
live ReadOnly downgrade despite a project bypass profile, cancel an open dialog,
and cancel a running Cargo heartbeat while waiting for cleanup and its final
receipt. The heartbeat fixture is finite even if its controller is terminated.
Recovery dialogs also refuse stale answers. These are native process/interaction
tests without a model or network, not model-quality measurements.

An owned disposable sentinel fixture demonstrates the host-access limit: approved
proposal tests write outside the worktree while the target remains at its clean
base and the loop remains Proposed. Separate promotion consent then permits the
real self-dev builder, gauntlet and immutable store to run. Its compiled local
protocol stand-in reports embedded identity and answers a hello; it is not the
actual LocalPilot RPC implementation. Wrong-source vetting is rejected, the real
activation rollback restores the previous channel, and explicit sentinel cleanup
must succeed. Existing self-dev gauntlet integration tests against the actual CLI
remain a separate check.

Supply-chain hygiene:

```powershell
cargo audit
cargo deny check
cargo machete
```

These are blocking before public release and run in CI's supply-chain job.

### Review search progress and safe completion

`cargo test -p localpilot-harness --test readonly_verification --test granularity --test verify_gate`
covers refused review writes retaining their attempt-budget cost, explicit
optional checks staying permission-gated, and authorized successful/partial
writes retaining required verification after a readonly downgrade. The partial
write fixture reports no touches and has no Git baseline. Existing changed-unit,
verification-failure and refused-checkpoint controls remain required.
`cargo test -p localpilot --bin localpilot mesh_run::tests::readonly_review_denied_mutation`
replays refused writes/test attempts through runtime and production review
judgement, asserting unchanged fixture SHA-256 and a valid verdict with Done.
This is offline protocol evidence, not a live model-quality claim.

`cargo test -p localpilot --bin localpilot mesh_run::tests::review_search_replay`
runs three offline fake-provider scenarios through real readonly tool dispatch
and production review judgement. Equivalent-query variants reach the 200-call
ceiling and malformed repair escalates; discovery of 185 new lines completes;
exact-repeat detection stops early and a valid repair can still post a verdict.
All start with legitimate explicit over-cap read ranges under the automatic envelope.
These tests pin heuristic limitations and protocol safety, not live model
quality. See [the evaluation findings](mesh-model-evaluation.md#search-stall-investigation).

### Context metadata and budget parity

`cargo test -p localpilot-llm context_` exercises mock-server props/listing
precedence, model routing without autoload, authentication, per-slot capacity,
invalid/training-only metadata, timeout and redirect refusal.
`cargo test -p localpilot --bin localpilot context_` checks caps, output reserves,
concurrent cache reuse, failed/disabled probes, and actual headless and synchronous
server/worker runtime budgets. These checks make no live model calls.

### Bounded paging recovery

`cargo test -p localpilot-tools paging_hint` checks escaped/Unicode paths,
retained arguments and bounded/saturating retry ranges.
`cargo test -p localpilot-tools --test tools implicit_page` checks actual read
ranges, custom line/byte bounds, exact EOF, CRLF and a UTF-8 byte cut; unseen
trailing invalid bytes are not decoded or claimed as inspected.
`cargo test -p localpilot-harness --test granularity` exercises implicit first
pages, oversized-line refusals, explicit retries, missing-path errors and
permission denial before content. Native synthetic-provider recovery advances
the returned next-page calls and checks successful dispatches and actual ranges;
this is protocol evidence, not live model quality. A provider that blindly
repeats the same first page can still hit the repeat guard.

### Backend availability observations

`cargo test -p localpilot-harness --test backend_availability --test repeat_guard
--test broker` covers hidden advertisement, broker search/load/graduation,
zero invocations for stale calls, useful work after refusal, consecutive attempt
stops and unaffected interleaved work, fresh-turn resets, real index creation and
recovery within a single
response. Typed absence from actual invocations retains varied-query detection,
restoration and scripted replay controls. Ordinary empty searches, advancing
polls and changed idempotent results remain covered.
`cargo test -p localpilot-localmind knowledge_tool::tests` verifies missing,
present/corrupt and genuinely newly created indexes and their probe eligibility.
These are offline mechanism tests, not a live model benchmark claim.

### File scope and partial patch errors

The tools integration suite compares readonly direct-secret denial with directory
search, nested protected content and explicitly authorized file searches. It
rejects duplicate patch destinations including lexical aliases before mutation.
Windows probes an ordinary junction to a protected target and checks write
path-effects retain the same protection. A sharing-locked deletion after a
successful create verifies typed reported failure, the retained completed touch,
unchanged locked file and monotone mutation obligation. These tests use synthetic
fixture content and no live provider.

### Task guidance record

`cargo test -p localpilot-harness --test task_guidance` builds a synthetic project
and a synthetic home in one temporary directory, runs a real session with the
scripted provider and the real skill tools, and compares the session's guidance
record with the requests the provider received. It covers an unscoped and a
path-scoped instruction file with their reasons, a scoped rule that matches
nothing, a file cut by the character budget, a search recorded as metadata and a
load as a body, a listing, a user-only package, an untrusted workspace, discovery
switched off, and a project with no guidance. A delivery is only accepted when the
text is found in the request independently of the record. The global skill
baseline and instruction discovery are given the fixture's directories, so the
tests read no host home directory, user store, credential or network.
`cargo test -p localpilot-harness --lib task_guidance` covers the delivery rules
and the bounded window; `cargo test -p localpilot-localmind active_skills` covers
the learned-skill sources. These are offline mechanism tests and say nothing about
whether guidance improves a model's work.

### Project facts

`cargo test -p localpilot-harness --test project_facts` writes small projects into
a temporary directory and reads their facts back: a Cargo workspace with a binary
and a library member and a root toolchain pin, a solution with an ASP.NET Core
API and a React frontend side by side, Godot and Unity projects with their
generated project files, a WPF app with a test project, a lockfile version beside
a declared range, an empty project with declared intent, unreadable and
unsupported manifests, the dependency and build directories that are never
components, and a path outside the workspace. One test lists the whole tree
before and after detection of a project whose scripts and build script would
create files, and requires it unchanged. The cache test edits files and counts
detections. Tool presence is decided by a stand-in, not the host's `PATH`.
`cargo test -p localpilot-harness --lib project_facts` covers version and XML
reading and path bounds.

### Skill applicability metadata

`cargo test -p localpilot-skills --lib guidance` covers each way a `[guidance]`
section can be unusable and the reason given, the rejection of permission, tool
and hook keys, and heading sections. `cargo test -p localpilot-skills --test
guidance_metadata` reads packages through ordinary discovery: a valid section
beside an unchanged manifest, an unusable one whose package is still listed,
loadable and ranked exactly as the same package without it, a `SKILL.md`-only
package, and (on Unix) a section file that links outside its package.

### Guidance selection

`cargo test -p localpilot-harness --lib task_selection` reads the six intents and
a defect fix from paired English and Dutch requests, and checks quoted material,
negation, ordered phases, separable Dutch verbs and words inside other words.
`cargo test -p localpilot-harness --test task_selection` selects from a synthetic
catalog for synthetic projects: a CLI defect fix, an explanation that keeps the
Rust supplement and leaves out the CLI one, every intent in both languages, a
missing capability, a solution with an API and a web frontend scoped by a named
path, work across two components left tentative, a Godot C# project where the
engine outranks the generated project file, a user-only package reached only by
name, an unclear request, a declared stack, tied procedures and an unusable
section. These test the rules, not natural-language accuracy.

### Guidance report

`cargo test -p localpilot-harness --test guidance_report` runs a session with a
selection recorded and one selected body contributed by a hook. The report calls
that body active only because the provider request holds it, calls a selected
supplement that nothing sent stale, lists a missing capability, suggestions and
exclusions with reasons, and the project instructions the request held. Without a
selection it lists what the request held; reading it twice changes neither the
record nor the next request.

### Task guidance modes

`cargo test -p localpilot-harness --test task_guidance_modes` runs sessions with
the guidance hook over a synthetic catalog. Assisted mode puts the procedure and
supplement bodies (only a declared section where one is named) beside the
question, records them as delivered bodies and reports them active; suggest mode
puts names and reasons and no body text; an unclear request gets names only; a
body over the budget is offered by name with the reason. With the mode off the
request carries no guidance; across off and assisted the tools, the system prompt
(apart from the per-session scratch path), trust and work limits are equal, even
though a body asks for network access. `cargo test -p localpilot-config --test
config task_guidance_mode` covers the key, its default and the tool registration.

### Task guidance lifecycle

`cargo test -p localpilot-harness --test task_guidance_lifecycle` runs sessions in
assisted mode: a turn that reads a web file gets the web guidance in its second
request and not its first; guidance appears exactly once per request over several
turns and after a forced compaction; a session resumed from its log continues the
earlier request on "ga door" while a new session does not; and a package whose
text changes, one that is removed, and a project package after trust is revoked
are never reused.

### Built-in guidance

`cargo test -p localpilot-skills --lib builtin` parses every built-in package,
requires usable metadata and declared sections, one procedure per intent, no edit
or launch in explanation and review, and evidence plus a claim capability in each
runtime supplement. `cargo test -p localpilot-harness --test builtin_guidance`
selects them for a Rust CLI defect and explanation, an ASP.NET Core service, a WPF
app, a Godot game and a Three.js browser game, a Python project outside the set, a
missing capability, a project package that replaces a built-in one, an installed
procedure that outranks the built-in one, and a catalog without guidance. These
check selection and content shape, not model behaviour.

### Project run recipes

`cargo test -p localpilot-skills --lib recipe` covers a reviewed recipe, the
rejection of credential-like arguments, values in `env`, permission or check keys,
paths outside the workspace, remote readiness URLs and unknown cleanup, the
validation state before and after a recorded file changes, and a draft that masks
a credential and writes nothing. `cargo test -p localpilot-harness --test
project_recipes` runs suggest-mode sessions: the API component's recipe reaches the
request with its source; another component, an explanation and an untrusted
workspace get none; a global package's recipe is left out; a stale recipe says
which file changed; and the tools are unchanged with no command run.

### Guidance evidence

`cargo test -p localpilot-harness --lib task_evidence` keeps reading and guidance
tools out of the record, decides states from exit codes and refusals, and keeps an
image captured for a text-only provider while one for an image-capable provider
becomes delivered and then inspected. `cargo test -p localpilot-harness --test
task_evidence` runs real shell commands under assisted guidance: exit 3 then exit
0 decide the CLI guidance's process evidence, a turn with only loaded guidance
leaves it planned, a read-only profile makes it denied, a Godot project's engine
evidence stays unavailable after an unrelated command, and the recorded session
events and completion check are identical with guidance off and on.

### Routing corpus

`cargo test -p localpilot-harness --test routing_corpus -- --nocapture` checks the
frozen corpus digest, runs all 30 cases as real sessions in temporary projects
(see ADR-0283 for what each assertion reads), and runs ten held-out paraphrases
whose misses are printed. A miss in the frozen cases fails; a held-out miss only
fails when it breaks a hard invariant (a tool-set change, user-only or untrusted
text in a request).

### Reference projects

`cargo test -p localpilot-harness --test reference_projects -- --nocapture` builds
`tests/reference/rust-cli` and `tests/reference/dotnet-api` in temporary
directories through a session's `run_shell`, applies the fix with `write_file`,
and grades both states independently, printing every check. The Rust test needs
only the pinned toolchain and runs offline. The .NET test needs a .NET SDK of the
pinned major and is skipped with a message without one; restore is limited to no
package sources, so it never reaches a network.

### Observation routes

`cargo test -p localpilot-mcp client::tests` covers forwarding an MCP image block,
the note for an image-only result, and refusing non-image types, non-base64 data
and missing data. `cargo test -p localpilot-harness --test observation_routes`
drives a controlled MCP browser server through a session: the calls reach the
server in order and come back, interaction is observed, and a screenshot is
inspected for an image-capable provider but only captured for a text-only one;
without browser tools the claim is unavailable; a call the approver refuses never
reaches the server and is denied; WPF desktop and Godot engine claims are deferred
with their reasons while the turn still runs. No real browser, desktop session or
engine is used.

### Recipe drafts and the skills commands

`cargo test -p localpilot-harness --test recipe_drafts` runs a session that builds
a small crate and checks the draft: it reads back as a valid recipe with the
directory the command ran in, a separate component, hashes taken when the command
finished and the run it came from named; a version probe, a failed command and a
command with `;` are not drafted and the reason lists them; a run can be picked by
number; a file changed after the run is left out with a note; asking for a draft
writes nothing. `cargo test -p localpilot-harness --lib argv_tests` covers plain
and shell-syntax commands and redaction. `cargo test -p localpilot --features tui
--bin localpilot skills_` drives `/skills guidance` and `/skills recipe-draft`
through the real dispatch, including a committed project where the build runs and
is listed and drafted.

### Real browser, desktop and game runs

Three tests use real programs instead of scripted ones and skip with a message when
their environment is missing (Node and a global `@playwright/mcp` with its browser;
Windows, an interactive desktop and a .NET SDK; a Godot 4 console build in `C:\Godot`,
`LOCALPILOT_GODOT` or on `PATH`, plus OpenGL). Set `LOCALPILOT_REQUIRE_REAL_TESTS=1`
to make a skip a failure, as a gate that has to prove these routes should.

`cargo test -p localpilot --features tui --bin localpilot -- --nocapture
real_browser_route` starts the real Playwright MCP server from an
`[mcp.servers.browser]` configuration through `McpTools::load` and the broker, and
drives it with the real OpenAI-compatible adapter against a recording local server.
It prints what was advertised and what the page's own web server saw, and checks
the request bodies on the wire (a real PNG, two different screenshots, the console
error as text), the failed-then-corrected click, the route before and after the
tools are loaded, that no `.playwright-mcp` directory is written and that no
browser process is left behind (Windows).

`cargo test -p localpilot-harness --test desktop_reference -- --nocapture` builds a
WPF reference app, starts it with `run_background`, reads and presses its Save
button through UI Automation with `run_shell`, stops it, and checks the window is
gone. The window opens on the desktop for a few seconds. The `desktop.interact`
route stays deferred.

`cargo test -p localpilot-harness --test game_reference -- --nocapture` runs the
reference Godot game through the tools: loading the project, a headless play
(press `move_right` through the engine's input actions, print the state after 60
fixed frames), a windowed run that saves the viewport and is read with
`read_image`, the fix written with `write_file`, and the same again. The test reads
the PNG pixels itself with GDI+. A window opens for a few seconds, twice. The
`engine.run` route stays deferred.
