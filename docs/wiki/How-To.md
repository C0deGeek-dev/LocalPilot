# How-To guides

Task-oriented recipes — each answers a single "how do I…?" against shipped
behaviour at the current `VERSION`. See **[[Getting-Started]]** first.

> **Do not edit on github.com.** This wiki is generated from in-repo Markdown
> under `docs/wiki/` and synced one-way on every push to `main`. Edit the source
> in `docs/wiki/`; web edits are overwritten on the next sync.

## Follow a session from your phone

LocalPilot can show a session you share from the full-screen terminal on your
phone, through LocalLink, a web app your own computer serves. Nothing goes
through a LocalX server. It is off until you turn it on.

1. **Give the phone an HTTPS address.** With Tailscale installed and signed in
   on the computer and the phone, run `localpilot remote setup` and accept.
   It sets `[remote] enabled = true` and `advertised_url` in your user config.
   With your own tunnel or reverse proxy, set both by hand
   ([configuration](https://github.com/C0deGeek-dev/LocalPilot/blob/main/docs/configuration.md#remote)).
2. **Start the gateway** and keep it running: `localpilot remote gateway`.
3. **Pair the phone.** In the full-screen terminal run `/remote pair`, or run
   `localpilot devices pair --url <your HTTPS address>`. Scan the QR code with
   the phone, check that the address shown matches yours, and choose
   **Pair this phone**. Without a camera, paste the link, or type the code and
   the workspace id the computer prints.
4. **Share a session.** In the full-screen terminal run `/remote share`. If no
   background server runs for the project yet, `/remote` offers to start one.
5. **Open it on the phone.** Sessions lists every project this phone may
   reach, each marked online or offline. Open a project to load its shared
   sessions, then choose one. You can read the conversation, send a message
   (or a follow-up while a turn runs), stop the turn, and run the slash
   commands the computer offers. A phone paired with `observe` can only watch.
6. **Answer permission requests.** When the session asks to run a tool, the
   request appears under **Attention**. Open it to see the exact request and
   choose **Allow once** or **Deny**. The project and session are named on the
   request and beside **Stop**, with the project's ID when two projects share
   a folder name. If the outcome is unclear (for example the connection
   dropped), the phone says so and never resends; check the computer.
7. **Turn on notifications (optional).** Under **Devices**, choose the project,
   then **Enable notifications** and allow the browser prompt. **Test
   notification** sends one through the real push path. Notifications show
   generic text only, and tapping one opens the app; it never approves
   anything. **Turn notifications off** stops them.

Browsing another project leaves the session you are in connected, and drafts
are kept per project and session while the app stays open. If the computer
becomes unreachable while the app is open, it keeps the last view, marked
stale, with controls locked; it reconnects with a fresh copy of the session
and never resends what you typed. Session content and drafts live only in that
open window: after the app is closed or reloaded, it can still open while the
computer is unreachable, but it shows no conversation until it reconnects. A new LocalLink version takes over once every LocalLink
window on the phone is closed. **Devices** also shows this phone's access, lets
it revoke itself, and has an **Appearance** setting (Follow system, Light or
Dark).

`/remote stop` ends sharing. `/remote devices` (or `localpilot devices list` and
`localpilot devices revoke <id>`) shows and revokes paired devices.
`localpilot remote status` reports the gateway, the address, the served
projects and the paired devices.

## Initialize a project

```sh
localpilot init                 # writes .localpilot.toml + .gitignore entries
localpilot doctor               # version, platform, config, providers, tools, trust
```

## Configure a provider

Add a provider block to `.localpilot.toml` and set the default. A hosted API
reads its key from an environment variable named by `api_key_env`; a local server
needs only `base_url` + `model`:

```toml
[provider]
default = "local"

[providers.local]
kind = "openai-compatible"
base_url = "http://localhost:8080/v1"
model = "your-local-model"
```

List what a configured server actually has loaded:

```sh
localpilot models
```

Per-model context windows and reasoning effort:
[providers.md](https://github.com/C0deGeek-dev/LocalPilot/blob/main/docs/providers.md);
full config reference + stability policy:
[configuration.md](https://github.com/C0deGeek-dev/LocalPilot/blob/main/docs/configuration.md).

## Store an API key, or switch model mid-chat

Store a key without an environment variable (bring-your-own-key — it goes to the
OS keychain or a `0600` file, never config):

```sh
localpilot login anthropic      # deep-link → paste → validate → store
localpilot logout anthropic     # remove it
```

In `chat`, `/model` switches the active provider/model without losing the
conversation (`/model` lists them; `/model <provider> [model]` switches). Details
and the credential resolution order:
[providers.md](https://github.com/C0deGeek-dev/LocalPilot/blob/main/docs/providers.md)
§Storing credentials and §Switching provider/model.

For Google Cloud projects that require ADC instead of an API key, configure a
`google-vertex-openai` provider with `auth = "google_adc"`; see
[providers.md](https://github.com/C0deGeek-dev/LocalPilot/blob/main/docs/providers.md)
§Google Cloud Vertex AI Gemini with ADC.

## Control a chat while the model is working

Full-screen chat keeps these commands live during a model turn:

- `/default`, `/relaxed`, `/bypass`, or `/unrestricted` changes permissions for
  the next tool call.
- `/effort minimal|low|medium|high` changes the next provider request, including
  a later request in the current turn.
- `/bg` (plus `stop <id>` / `stop all`) manages the session's background jobs.
- `/think` cycles reasoning: hidden, in full, first line only (the default).
  Full-screen `/help`, `/theme`, `/search`, and `/quit` also remain available.

Other slash commands wait for idle and produce a notice instead of becoming a
model prompt. Enter and Ctrl+Q follow the same slash rules; Ctrl+Q queues an
ordinary typed follow-up.

Ctrl+C is staged when no text is selected. If the composer contains a draft,
the first press stashes and clears it (Ctrl+S restores it). With work active, the
next empty-composer press cancels the turn and the following consecutive press
exits. With no draft, cancel is the first rung. Selected timeline text still
copies first.

The working footer animates and shows elapsed time while a turn or long-running
operation is active. `/compact` uses the high-level label `Compacting`; the timer
is elapsed operation time, not an estimated completion percentage. After a
request is sent and before the model's first output, the label reads
`Waiting for model`; a local server may spend minutes evaluating a long prompt
there. A llama.cpp provider with `prompt_progress = true` also shows how many
prompt tokens it has evaluated. Typing and
Enter are serviced independently from the animation refresh, including when a
local LocalBox server is consuming the same machine.

## Inspect tool activity without losing the conversation

Tool work stays compact in the timeline: the action names its target and a
completed tool shows up to three indented result rows beneath its outcome. Click
the tool's status glyph to expand or collapse the complete bounded result.
Timeline search includes collapsed result text and expands a tool automatically
when the selected match would otherwise be hidden.
Set `[terminal] group_successful_tools = true` to summarize runs of three or
more successful tools; expand the summary to inspect the original rows. This is
off by default and never replaces stored or exported tool activity.
Assistant prose that leads into a tool call changes to a hollow `○` progress cue
once that tool starts. The final answer keeps the filled `●` cue; screen readers
hear `Progress update:`. The text itself remains searchable, selectable, and
unchanged in exported transcripts.

When LocalPilot asks a multiple-choice question, select **Other** and press Enter
to type a custom answer. Long answers wrap and expand the dialog; after the
available height is filled, a scrollbar shows the visible position and the view
follows the caret. Use Home/End to review the beginning or end, Enter to confirm,
or Esc to return to the choices.

## Name a conversation and resume it by name

Every session has a UUID, but a name is easier to remember. Name the current
conversation from inside `chat`:

```text
/name my-refactor        # or the alias: /rename my-refactor
```

The name shows in the header and status line, and beside the id in `/sessions`
and `localpilot session list`. Names are unique per workspace.

Resume by name (or id) from the shell — no flag needed to tell them apart, since a
session id is a UUID:

```sh
localpilot chat --resume my-refactor    # reopen it interactively
localpilot chat --continue              # reopen the most recent session
localpilot session resume my-refactor --prompt "..." --model <m>
localpilot print --resume my-refactor "..." --model <m>
```

You can also name or rename a session from outside a chat:

```sh
localpilot session name <id-or-name> my-refactor
```

## Work privately with incognito

An incognito session saves nothing: no transcript, session index, prompt
history, or LocalMind learning. Start one from the shell, or turn it on inside a
chat:

```sh
localpilot chat --incognito     # start incognito
```

```text
/incognito        # turn it on mid-session (starts a fresh, non-persistent session)
/incognito off    # turn it off and see what was created
```

While incognito:

- **Every file the session creates needs your approval** — a `write_file` to a
  new path, or a shell command that can write. A headless run (no one to ask)
  denies instead. The floor holds even under `--permission bypass`. The footer
  and empty composer keep the incognito state visible, and each applicable
  approval reminds you that created files persist and that shell writes outside
  the workspace cannot be enumerated.
- **Commands that would write something durable are refused** — research
  reports, `/ingest`, knowledge-index builds, `/localbox adopt`/`serve`, the
  self-improvement loop, skill installs, LocalMind Graph reindex, and LocalMind
  review decisions — with a message naming what they would have written.
- **When it ends** (`/incognito off`, or you quit) it reports every file it
  created: files under the workspace (found by a full snapshot, so build output
  under `target/` counts too), files a tool wrote outside the workspace, and the
  shell/background command attempts presented for permission, including denied,
  cancelled, failed, and timed-out attempts. One boundary to know: a shell
  command's writes *outside* the workspace cannot be listed, so only the command
  attempt is shown.

A prior, persisted session is never touched by starting incognito — `/incognito`
begins a fresh session and leaves the old one on disk exactly as it was.

## Add an MCP tool server

Configure a Model Context Protocol server so its tools become available to the
agent. The setup and transport details are in
[mcp.md](https://github.com/C0deGeek-dev/LocalPilot/blob/main/docs/mcp.md).

## Use tools safely

Tools run through a permission-gated registry; risky actions need explicit
approval and `bypass` is never the default. The tool model and its contracts are
in [05-tool-system.md](https://github.com/C0deGeek-dev/LocalPilot/blob/main/docs/05-tool-system.md);
security boundaries in
[07-security-and-privacy.md](https://github.com/C0deGeek-dev/LocalPilot/blob/main/docs/07-security-and-privacy.md).

## Ingest a folder and query its knowledge

```sh
localpilot ingest run                        # walk the workspace and build the index
localpilot ingest refresh                    # re-index only changed files
localpilot ingest status                     # current job + what the next run will do
localpilot knowledge search "retry policy"   # query the ingested knowledge
localpilot knowledge pack "fix the parser"   # package a task-specific context bundle
```

Each subcommand is required — bare `localpilot ingest` prints the subcommand
list. Inside the `chat` REPL the same actions are `/ingest run`, `/ingest
refresh`, and `/ingest resume`; the walking actions show a live progress loader
(discovering → parsing → indexing → writing) while they run, and Ctrl-C pauses
the job so `/ingest resume` can continue it.

## Research a topic

Research pulls together local sources and (by default) the web to answer a topic,
with a loud egress disclosure shown before any request. From inside `chat`:

- `/research <topic>` runs one pass and returns to your prior mode. Long output
  opens a scrollable report — `Ctrl+C` copies it, `Esc` closes it. A single
  `Ctrl+C` during a run ends it early with a partial report rather than losing it.
- Bare `/research` enters a persistent research mode: every plain prompt is a new
  topic. The footer, settings, and composer show the mode; `/agent` exits back to
  agent mode.

When a run completes, its bounded result appears as an assistant message and is
kept in the active session. You can immediately ask about a numbered finding
(`F1`), source (`F1:S1`), or open question (`Q1`), including after resuming the
conversation. The chat result is a compact redacted index; use its **Full
report** path for all findings and detailed evidence. A clean Ctrl+C result is
labelled **Partial**; a failed run is not added to the conversation.

Research is text-only — if you submit a prompt with an attached image while in
research mode, it is declined with a notice and your draft and attachment are kept.
In ordinary chat the agent can read a web page or search the web too, after
asking you once per site or search server in that session; searching needs a
search backend. `localpilot search setup` sets one up (see
[configuration](../configuration.md) `[search.managed.<id>]`), or you can name your
own MCP search tool (see [MCP](../mcp.md) "Research search tools"). Without
one, research reviews local knowledge only and says so. Web research is on by default and disclosed; `[research.web] enabled = false` runs
local-only, and `[research] enabled = false` turns research off entirely (see
[configuration.md](../configuration.md)). The headless equivalent is
`localpilot research <topic>`.

## Run the rule-enforced harness

```sh
localpilot harness intake       # idea -> brief.md
localpilot harness plan         # brief.md -> PROGRESS.md
localpilot harness status       # which lifecycle state this project is in
localpilot harness resume       # worked, committed steps; resume on quota
```

Inside full-screen chat, `/harness-intake` turns an idea into a brief you review
before it is saved: discuss it in ordinary messages, then `/harness-brief approve`
to write it, `reject` to discard it, or `cancel` to walk away. `/harness-brief`
on its own opens the saved brief for the same kind of conversation, and
`/harness-brief no-change` leaves it exactly as it is and tells you what the
project needs next — plan it, resume it, replan a stale one — rather than ending
in silence. Nothing reaches the project until you approve, and a draft does not
survive `/agent`, a session change, or the session itself.

A plan records the revision of the brief it was generated from, so editing
`brief.md` marks `PROGRESS.md` stale and the harness stops resuming it until you
replan. Completed steps keep their commits and attempt counts throughout.
Reformatting a brief — or converting it to CRLF — is not a change to its
requirements and does not make the plan stale.

A plan created before LocalPilot recorded that revision has no binding, so
whether it still matches its brief is unknown and it will not run. Bind it once
with `localpilot harness adopt`, which writes only that line.

Inside full-screen chat, start with `/harness`: describe the idea, review and
approve the brief with `/harness-brief approve`, then review and approve the plan
with `/harness-plan approve`. It shows the next step and execution settings before
you reply `resume`. Existing briefs first ask whether changes are needed; reply
`no` to keep the brief unchanged. Use `/harness-status` for read-only inspection,
`/harness-feature <description>` to extend approved current work, or
`/harness-stop` to cancel harness work and discard unapproved drafts. `/agent`
leaves the guided flow. `/disable-envelope` and `/enable-envelope` switch the work
envelope's size limits off and on for the session; leave them on unless you have
a reason, because they are what keeps a small model's edits small. Entering `/harness` executes no plan step.

The direct `/harness-resume` command also asks for confirmation before it
continues plan steps and `/wait-resume` waits for quota and then
resumes, both entering Harness mode (the footer shows it; `/agent` exits). They use the
model, provider, and permission profile in force when you invoke them, tool approvals
appear in the normal dialog, a single Ctrl+C stops gracefully, and the result opens as a
bounded report.

Intake can optionally gate on a guidance score (`[harness.guidance]` or
`--guidance`): when the idea leaves load-bearing product decisions open,
intake asks about them before writing `brief.md` instead of guessing — see
[06-harness-spec.md](https://github.com/C0deGeek-dev/LocalPilot/blob/main/docs/06-harness-spec.md)
§`localpilot harness intake`.

The nine harness gates are specified in
[06-harness-spec.md](https://github.com/C0deGeek-dev/LocalPilot/blob/main/docs/06-harness-spec.md).

## Test a lesson before accepting it

A completed harness run may offer a lesson for review. Read it, and what the lab
already knows about it:

```sh
localpilot learning review list
localpilot learning review show <item>
```

The output has two cards. **Hindsight** shows what was intended and observed,
the facts recorded by the run, the cause the analysis proposed, and where the
lesson applies. **Experiments** shows each test that ran. Most lessons have none,
and that says nothing about their quality.

To re-run the project's own check on the commits the lesson came from (no model
is used), enable Replay for the project by committing this to `.localpilot.toml`,
then run it:

```toml
[lab]
replay = true
```

```sh
localpilot lab list
localpilot lab replay <lesson>
```

It shows the command, the environment and the time limit, and runs only after
you confirm. A check and an uplift solver run with your access to the machine: a
temporary worktree is not a sandbox.

To compare a model with and without the lesson, set `uplift = true` under
`[lab]` as well, have a model draft test questions, read and approve them, and
run:

```sh
localpilot lab tasks draft <lesson> --model <model>
localpilot lab tasks approve <lesson> --reviewer <your name>
localpilot lab uplift <lesson> --model <model>
```

The run shows its ceilings first (3 trials, 30 minutes and 400 000 tokens by
default) and is cancelled if one is passed. A turn has no time limit unless you
pass `--turn-timeout`; a slow local model may need a longer `--wall-minutes`. A result of `Supported` is about those questions and
that model, not a general claim.

Then decide: `localpilot learning review accept`, `reject`, `defer`, or rewrite
it with `edit`. A rewrite is a new lesson and starts untested. See the
[command list](https://github.com/C0deGeek-dev/LocalPilot/blob/main/docs/wiki/Reference.md#lesson-lab).

## Validate a proposed self-improvement before promotion

For an existing proposal, inspect its committed-base command plan first:

```sh
localpilot self-review preflight --id <proposal>
localpilot self-review validate --id <proposal>
```

Both commands inspect without granting execution consent. After reviewing the
exact argv, limits and host-access risks, run that displayed plan deliberately:

```sh
localpilot self-review validate --id <proposal> --approve-execution --reviewer <you> --review <execution-digest>
localpilot self-review evidence --id <proposal>
localpilot self-review promote --id <proposal> --approve --reviewer <you> --review <promotion-digest>
```

Use the distinct digests displayed by each review. A changed plan/proposal needs
a new review; failed, incomplete or stale evidence cannot authorize promotion.
In chat, use `/selfimprove preflight`, `validate <you>`, `evidence`, then
`approve <you>`; execution and promotion ask different questions. Escape cancels
validation and waits for cleanup; it does not undo effects already performed.
These checks select no model or GPU, but approved project code has the host
user's filesystem, credentials, network and process access. See the
[authorization and recovery limits](https://github.com/C0deGeek-dev/LocalPilot/blob/main/docs/07-security-and-privacy.md#self-improvement-patch-generation).

## Keep work units small

Agent mode automatically uses bounded reads and edits; Harness mode validates
planned scope before approval and stops constrained runs at a durable checkpoint.
Inspect the current strategy with `/harness-status`. Tighten it in
`.localpilot.toml`, for example `[harness.granularity]` with `max_read_lines = 40`
and `max_changed_lines = 30`. Run `harness resume` again to start the persisted
next step with fresh context. See
[automatic work sizing](https://github.com/C0deGeek-dev/LocalPilot/blob/main/docs/06-harness-spec.md#automatic-work-granularity)
for scope, verification, conservative unknown evidence and compatibility.
