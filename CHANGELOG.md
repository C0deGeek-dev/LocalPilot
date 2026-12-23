# Changelog

Notable changes per release. As of 1.0.0 the public CLI/config/provider surface
is SemVer-stable; the configuration schema stability policy is in
[docs/configuration.md](docs/configuration.md).

## Unreleased

- **The mesh participant works with a shared reviewer seat and with
  Antigravity CLI.** A pair session whose reviewer seat is shared by several
  accounts (the reference's `--standby`, `add-standby`), or that has an `agy`
  participant, was refused outright. LocalPilot can now own a unit in one:
  after a seat move, `mesh run --own` asks the current holder for a new review
  and keeps its write access. ADR-0299.
- **`mesh guard-write --ack-through`** acknowledges mail before the write
  check, in one command. ADR-0299.
- **Message ids of named participants work.** `--reply-to codex-a:3` and
  `ack --through codex-a:3` were refused as malformed. ADR-0299.
- **`mesh complete` is refused while a handoff is pending**, as the mailbox
  specification requires. ADR-0299.
- **The mesh participant joins sessions where a peer runs without a waiter.**
  A pair session started with the reference's `--wake native
  --allow-waiter-off` was refused outright, `status` included. LocalPilot now
  takes part as a `localpilot` role; `localpilot mesh` still refuses to act as
  a `claude` or `codex` role there, because it sends no native wake. A
  delivered review request now names its snapshot digest in the heading. The
  vendored conformance suite moves to the reference's current commit.
  ADR-0298.
- **A file read no longer comes back twice.** A `read_file` page filled its
  byte bound and then added its continuation note, so it passed the context
  bound by a few bytes, was cut and saved, and the model fetched it again with
  `read_tool_output`. The page and its note now fit the bound together.
  ADR-0297.
- **`read_tool_output` can no longer loop.** Under a lowered context bound a
  read-back was cut and saved under a new id, and the model chased the same
  text through new ids. A read-back now pages itself and names the next
  `start_line`. ADR-0297.
- **Reading past the end says so.** A `start_line` past the end of a file or a
  saved output returned nothing, which a model retried until the repeat guard
  stopped it. It now returns a note with the line count. ADR-0297.
- **Unrestricted runs scripts in a folder without Git.** A command that could
  change files was refused when the workspace had no Git baseline. Under the
  unrestricted profile it now runs with a warning that its changes are not
  measured; other profiles keep the refusal. ADR-0297.
- **Tabs no longer scramble the full-screen terminal.** A tab in tool output
  moved the cursor to a tab stop while the screen model counted one column,
  which left stale text on screen. Such a cell is now drawn as a space; copied
  text keeps its tabs. ADR-0297.
- **Tests no longer read the user's global instruction file.** The context
  inventory, the project-instructions hook tests and the ingest budget tests
  picked up `~/.localpilot/AGENTS.md` on a machine that has one.

- **`/think` can show all reasoning.** It only hid or showed the rows. It now
  cycles through hidden, full and first line only, which stays the default, and
  the notice names the state. LocalHub#309.
- **Reasoning rows can be opened in full-screen chat.** A reasoning block showed
  its first line and nothing expanded it. One that holds more now carries a
  chevron and takes the same F7/F8, Enter and prefix click as a tool row, and
  timeline search expands it on a match. LocalHub#309.
- **A `/model` switch sizes the session for the model it switched to.** The
  switch left the context capacity unknown for the rest of the session, which
  held the work envelope at its small tier, and the context budget stayed that
  of the previous model, so the gauge and compaction used the wrong window. The
  budget is now resolved again for the new target, also after
  `/localbox adopt`. LocalHub#308.
- **Reasoning nobody sends no longer compacts history away.** The compactor and
  the per-request context figure counted every reasoning block. Both now count
  only what the active provider replays. LocalHub#308.
- **The work envelope no longer narrows because of reasoning nobody sends.**
  Context pressure was estimated from every stored message, including a local
  model's reasoning blocks, which an Anthropic-style provider drops from the
  request unless they are signed. A long session of thinking could read as 70%
  full while the provider reported about 30%, and the envelope fell to its
  small tier (300 changed lines, 600 new-file lines, 80 read lines). The
  pressure is now the provider's reported prompt size plus an estimate of what
  came after, and providers declare which reasoning they replay
  (`ModelProvider::replays_reasoning`). LocalHub#308.
- **A page deep in a large file can be read under the work limits.** `read_file`
  read only the first `max_bytes` of a file and paged inside that, so a request
  for line 470 of a 17 KB file failed with a hint that repeated the same call,
  and four such refusals ended the turn. It now starts at the requested line,
  clamps a page wider than the read limit instead of refusing it, and returns a
  line longer than the byte budget cut with a note. LocalHub#308.
- After a refused write, a read-only check of the form
  `(Get-Content f | Measure-Object -Line).Lines` is no longer blocked as opaque;
  a method call, subexpression, script block or redirection still is.
  Permission classification is unchanged. LocalHub#308.
- A device that attaches while a turn is still thinking sees the prompt the
  turn is answering, and the running turn's reasoning so far in a new optional
  snapshot field `turn_reasoning`. Before, the prompt appeared only after the
  turn ended. The embedded companion app is LocalLink 0.1.7: it reconnects by
  itself after a lost connection and has a Show thinking setting (off by
  default). LocalHub#255.
- `localpilot remote setup` says what to do when it cannot reach Tailscale:
  Tailscale is not installed or not running, setup needs it installed and
  signed in (MagicDNS and HTTPS Certificates on), where to get it, and to run
  `remote setup --check` afterwards. LocalHub#255.
- Windows: `localpilot.exe` and `localx.exe` link the C runtime statically,
  so they start on a Windows without the Visual C++ Redistributable; the
  release checks every shipped binary for runtime imports, and a source
  install builds from the checkout so it links the same way. Because
  llama.cpp's Windows builds still need that redistributable, the installer
  offers to download it from Microsoft when it is missing (asks first,
  default No; runs it only when Microsoft's signature checks out; never
  restarts the computer; `-InstallVCRuntime` installs it unattended and
  `-NoRuntime` skips the check), and names it when an older `localx` cannot
  start.

- Docs: the README and the wiki's Getting Started lead with the one-line
  installer and `localx setup` (including `--existing` and safe re-runs);
  the wiki's Troubleshooting explains a stopped setup step and the
  start/readiness/first-reply stages of an unusable local model. The docs say
  that the installer hands over only from a release that includes setup, and
  that restarting the model needs a setup-made default with a saved launch.

- A chat, `print` or `ask` on the LocalBox model you adopted with
  `localpilot localbox adopt --user` starts it again when its address does not answer,
  for example after a restart: LocalPilot asks LocalBox to start the launch
  it saved for that port (`localbox serve --again`) and waits for it. Only
  that adoption, on this computer, is started; an override, another provider
  or another model on the port is left alone. A failed start, a model that
  never answers and a failed first request name the stage, the log and the
  commands to retry, check or set up again. On Windows, `localpilot` and
  `localx setup` keep their own standard streams from the model server they
  start, so a pipe reading their output ends when they do.

- `localpilot localbox` commands find LocalBox in the LocalX bin directory
  before searching PATH, so they work from a shell whose PATH does not list
  it yet, such as the first run right after an install. `localx setup` goes
  on with the installed engine when an update cannot replace it because a
  model is running, and reports the error LocalPilot gave when adopting the
  server fails.

- `localx setup` is the guided first run: it checks the tools, keeps an
  existing provider or sets up a local one, installs the engine, offers the
  starter model LocalBox sizes for this computer (with its download size),
  finds the engine build that runs it (CUDA, then Vulkan, then CPU), serves it
  on LocalBox's proxy port with the same settings, makes it LocalPilot's
  default with `adopt --user` and reads the config back, asks for a first
  reply, and opens chat. Each step looks before it acts, so it is safe to run
  again; a failure names the step, its log and the command to retry. `--yes`
  never replaces a different default provider; `--replace-provider` does.

- `localpilot localbox adopt --user` makes a LocalBox server your default in
  every folder: it writes `[provider] default` and `[providers.local]` into
  your user config under its lock, keeping the rest of the file unchanged, and
  records the model key LocalBox reports for that proxy as `[localbox] model`
  (a new user-only key). The same server again writes nothing. Replacing a
  different default provider, `[providers.local]` or recorded key takes a yes
  at the terminal or `--replace-existing`, never `--yes` alone, and the old
  file is backed up first. `--endpoint` adopts a LocalBox proxy on another
  loopback port, and `adopt --serve <model>` now reuses a server LocalBox
  reports as serving that model instead of trying to start it again.

- Windows installer: `install.ps1` now puts the LocalX `bin` directory on PATH
  itself — appended to the saved user PATH (kept as written, `%VARIABLES%`
  unexpanded, never the machine PATH), announced to running programs so new
  terminals see it, and added to the current window — instead of printing a
  snippet to paste; a rerun moves it to the front of the current window's PATH.
  It warns, with both paths and the way out, when an older program named like a
  LocalX tool would run in its place, in this window or in new terminals. After a successful
  install it continues into `localx setup` when the installed `localx` has
  one; `-NoSetup` skips that.

- Dependencies: `time` 0.3.55 and `url` 2.5.9 fix RUSTSEC-2026-0009 and
  RUSTSEC-2026-0592, so `cargo audit` and `cargo deny` no longer waive them.
  The bundled LocalMind and the shared localx-llama crates move to their
  matching releases, which build on the same Rust 1.89 floor.

- Chat: the working footer reads `Waiting for model` from sending a request
  until the model's first output, so you can see that the turn is waiting on
  the model server, not on LocalPilot. The label alone cannot show whether the
  server is still working. With `prompt_progress = true` on an
  OpenAI-compatible llama.cpp provider, the footer also shows the server's
  prompt progress, such as `prompt 4096/6380 tokens (64%)`; a count that
  keeps rising shows the server is working (LocalHub#297).

- Update notice: a cached once-a-day check is compared with the running version
  again, so bare `localpilot` no longer advertises the release you just
  installed while the cached check is still fresh (LocalHub#296).

- Search setup: SearXNG now runs with Docker that is only inside WSL, when WSL
  uses its default NAT networking with localhost forwarding (a `127.0.0.1`
  publish then reaches only Windows' own loopback; other modes are refused with
  the reason). The container joins its own labelled Docker network, and while
  LocalPilot uses SearXNG it keeps the distribution from idling out; WSL stops
  it about 30 seconds after LocalPilot is done, and the next search starts it
  again. `localpilot search start` and a search refuse to start SearXNG onto a
  port something else took. `search stop` and `remove` work whatever WSL's
  networking is.

- Search setup: picking a backend that cannot be set up from where you are (a
  SearXNG with no usable Docker, or a key backend from the full-screen session)
  now says why and offers the choice again, instead of ending setup and running
  `/research` as a local review.

- Managed search backends (LocalPilot#11, ADR-0291). A new `[search.managed.<id>]`
  table in the user config holds search backends LocalPilot manages itself.
  They are search-only: never one of the session's MCP tools, never started at
  session start or by `doctor`, and started by chat `web_search` or `/research`
  only at the first search, with per-backend timeouts and query limits. A
  project file or environment variable cannot set them (ignored and reported by
  `doctor`), a changed launch is refused, and `/research` asks once per run
  before starting one (unattended runs only with the `unattended` opt-in). A
  run whose backend was not allowed or could not start is a labelled local
  knowledge review.

- `localpilot search setup` sets up a managed search backend: DuckDuckGo with
  no key (needs `uv`), or Brave or Tavily with your own key (needs Node.js 22
  or later), each pinned to an exact package version. It shows what it will run
  and write, asks twice, starts the backend once to download it and check its
  search tool, then writes the config in one locked edit and reads it back. A
  key is read without being shown and kept in a new credential alias, never in
  the config. Each run is recorded in `~/.localpilot/search/setup-audit.log`.
- `localpilot search setup` can also run SearXNG on this computer in Docker
  (Docker Engine 28 or later, the local daemon only; every Docker command is
  bound to the endpoint it checked). The image is pinned by digest, published
  on `127.0.0.1` only, labelled and recorded as LocalPilot's, with settings in
  a folder LocalPilot owns. Setup waits for it to answer, shows the engines it
  has enabled and that queries leave from your IP address, and removes what it
  created if anything fails before the config is written. Podman and Docker
  that runs only inside WSL are reported but not used yet.
- When the local SearXNG container is stopped, the first search that uses it
  starts it again (checked as LocalPilot's, recorded first, up to 60 seconds to
  answer). New commands `localpilot search status|start|stop|update|remove`
  manage it; `update` gives the new container its own copy of the settings and
  switches to it only after it answers and passes the bridge check. An
  interrupted update is finished or undone only after you confirm it, and only
  when the config table is exactly one LocalPilot wrote. Config edits by
  `update` and `remove` leave a hand-edited table alone.
- `localpilot doctor` lists each managed search backend: the order web search
  tries it in, whether its launch identity is valid, whether its command exists,
  and for the local SearXNG the container state and whether it answers on
  `127.0.0.1`. It starts nothing and sends no query (`managed_search` in
  `--json`).
- The full-screen session offers that setup when a search finds no backend:
  after a chat turn whose `web_search` found none, and before `/research`. Only
  for a prompt typed at this terminal, never in incognito; keys stay in the
  terminal command. "No, and don't offer again" is remembered until
  `localpilot search setup` runs. A backend set up there is used right away.
- Consent dialogs in the full-screen session start on their refusal: "Deny" for
  a research page request, "Cancel" when confirming every request for a run,
  and "No" in search setup, so Enter alone never sends or allows anything.

- Fixed: `/research` in the fullscreen session no longer freezes the screen
  when a page or skill-discovery request needs your approval. The question
  used to be read from the raw terminal behind the session; it is now asked in
  the session's own question dialog with the same three answers (allow once,
  deny, allow every request for the run, confirmed by a second question).
  Dismissing it or closing the session denies the request.

- `/research` takes candidate URLs only from real search results
  (LocalPilot#12, ADR-0290). The model no longer lists URLs from its own
  memory, which often invented or outdated links. With no search tool set up in
  `[research.mcp] tools`, a run makes no web search or page fetch (skill
  discovery's repository search included), prints `NoSearchBackend` with setup
  guidance, and its report is titled "Local knowledge review" with the reason,
  never presented as web research. The research disclosure, the research mode
  notice and a new `research web:` line in `localpilot doctor` say when web
  research is unavailable.

- Ordinary chat can reach the web (LocalPilot#9). In the fullscreen session
  `fetch` reads a page from the internet and the new `web_search` tool searches
  through the MCP search tools named in `[research.mcp] tools`, returning links
  to read with `fetch`. Every session starts with no web access: you are asked
  before the first request to each site and the first query to each search
  server, the question says a yes lasts for the session, and nothing else (a
  permission profile, a pre-approval, a paired device) can answer it. Requests
  use `[research.web]`'s deny list and audit log (searches are recorded without
  the query); `[tools] web = "off"` or `[research.web] enabled = false` turns
  it off, and incognito sessions have none. With no search tool set up,
  `web_search` explains how to add one instead of the model saying it has no
  internet. A short request such as "search online" or "open this URL" now
  reveals the matching tool, the system prompt says what web access the
  session has, and `localpilot doctor` shows a `chat web:` status (ADR-0289).

- Embed LocalLink 0.1.6: the companion app meets WCAG 2.2 AA from the
  LocalHub#292 audit. On a phone the chat under the session list is no longer
  reachable with a screen reader, focus no longer disappears after pairing or
  revoking, component borders and focus outlines are easier to see, and the
  page title names where you are.

- A gateway started in the background stops itself once no workspace has been
  served for 5 minutes, so it ends after the last session and its background
  server. A server crash no longer keeps it running (LocalHub#293).

- The terminal offers to start the phone gateway when it is needed: pairing
  that stops because the gateway is not running shows "Start gateway" and then
  continues with the same name and access, and `/remote share` asks once
  whether to start it. Nothing starts without that choice. `remote status`
  says whether a running gateway was started in a terminal or in the
  background (LocalHub#293).

- A finished-turn notification is no longer dropped by the resync the terminal
  sends devices right after a turn ends; only the share ending cancels it.
  `LOCALPILOT_LOG=localpilot::remote_push=debug` traces every notification
  decision (LocalHub#290).

- Embed LocalLink 0.1.5: the app says when this device's notifications
  stopped and need turning on again (LocalHub#290).

- A finished-turn notification is kept by the push service for 6 hours
  instead of 15 minutes, so a dozing phone still gets it when it wakes. A
  device can ask whether its notifications are on, off or lapsed
  (`{"op": "status"}` on `/api/push`); lapsed means the push service ended the
  subscription or the key was rotated, and the app asks to turn them on again
  (LocalHub#290).

- A `/name` or `/rename` in the terminal that shares a session reaches devices
  while they watch: the snapshot carries the session's name, and a rename sends
  attached devices a fresh one (LocalHub#289).

- The pairing form suggests a name no paired device has yet: `device`, then
  `device-2`, `device-3`, ... (LocalHub#287).

- Embed LocalLink 0.1.4: a message sent from a device stays in view while the
  PC works on it, also through the resync at the start of a turn
  (LocalHub#285).

- A session shared from the terminal now marks each turn's start for devices,
  as the server's own sessions do: the companion shows the turn as running
  before its first text, and a device that opens the session mid-turn sees it
  running (LocalHub#285). Timing tests pin that a device's prompt is
  acknowledged, and its turn's records arrive, while the answer still streams.
  `LOCALPILOT_LOG=localpilot::remote_timing=debug` logs those steps with
  timestamps for a live measurement.

- Keep existing-project harness fixtures independent of machine Git identity
  and empty-project initialization. The background-process lifecycle fixture
  also asserts that it creates no repository.

- Upgrade bundled SQLite through rusqlite 0.41.0 and libsqlite3-sys 0.39.1
  to resolve RUSTSEC-2026-0459. Source builds now require Rust 1.89
  (ADR-0286). Refresh inactive QUIC dependencies for newer advisories.
- Keep PowerShell command-inspection fixtures compatible with Unix paths and
  isolate the incognito delegation ledger fixture from empty-project Git setup.
- Embed LocalLink 0.1.3: it says "device" instead of "phone", keeps a renamed
  session's name current (LocalHub#287, LocalHub#289), sends with Ctrl/Cmd+Enter
  on every device (LocalHub#286), and a notification tap
  opens Attention for an approval request, Sessions for a finished turn and
  Devices for a test (LocalHub#290).

- `localpilot remote gateway start` runs the gateway in the background, so phone
  access no longer needs a terminal window kept open, and `localpilot remote
  gateway stop` ends it from any terminal (ADR-0288, LocalHub#293). Setup,
  pairing and `remote status` name these commands.

- `localpilot remote push on` / `off` turn device notifications on or off in the
  user config, so nobody has to edit `[remote.push]` by hand. `remote status`
  and a device's refused request name that command, and a config that cannot be
  read shows notifications as `unknown` instead of `off` (LocalHub#291).

- Pairing, notification and access messages say "device" instead of "phone",
  the pairing form suggests the name `device`, and a remote prompt reads
  `(device: <name>)` (LocalHub#287).

- A device's session list shows the name set with `/name` or `/rename`; it
  showed every shared session as unnamed (LocalHub#289).

- `localpilot serve --stop` stops this workspace's server cleanly (sessions are
  saved first, as on Ctrl-C), and a `SIGTERM` now does the same on Unix. A
  server started in the background by `/remote` or `connect --server` stops by
  itself after 30 minutes with no live sessions and no attached clients, instead
  of running until reboot; the remote gateway's connection does not keep it
  alive. `localpilot serve` started by hand still runs until stopped (ADR-0287).

- Embed LocalLink 0.1.2: the companion app follows the LocalX site's look
  (dark surfaces, teal accents, monospace labels, new icon) with a refreshed
  light theme. On phones the conversation gets most of the screen: a compact
  header, a one-row session header whose back button opens the session list as
  a sheet, a single-row composer that grows with the draft, and the bottom
  navigation hidden while typing.

- Embed LocalLink 0.1.1: verified app updates refresh open companion windows
  automatically, including CSS and scripts after version-only bumps. Preserve
  drafts during an update without replaying actions; retain a complete offline
  shell when an update cannot finish. Show the app version under App status.

- Embed the updated LocalLink companion with a tablet/desktop project sidebar,
  automatic latest-message scrolling, loading placeholders, immediate message
  delivery feedback and visible activity while LocalPilot works.

- MCP tool results now pass their first image on to the model (an image-only
  result no longer arrives empty). Sessions report which observation routes they
  can provide: browser interaction when navigate and click tools are connected,
  image inspection only for a provider that reads images, and desktop, engine and
  terminal interaction as not yet qualified, so guidance claims that need them are
  shown as unavailable. A browser route whose tools are registered but not yet
  advertised is reported as hidden, with the tools to load. A real Playwright
  browser and a real WPF window are driven through the tools in tests that skip
  loudly when their environment is missing. A Godot 4 game is loaded, played
  through the engine's input actions and rendered through the tools, with the
  rendered pixels read independently (ADR-0285, LocalHub#282).
- Reference projects qualify the Rust CLI and .NET service workflows: a session
  builds and fixes a defective CLI and a defective minimal API through the
  ordinary tools, and an independent grader checks exit codes, output, HTTP
  responses and stored state before and after, keeping the build-passes,
  behaviour-fails result (ADR-0284, LocalHub#281).
- The 30 task-guidance routing and lifecycle cases from the research corpus run
  end to end against real sessions and fail the suite on any miss; a separate
  held-out paraphrase set reports its misses. Selection now keeps a refactor's
  intent when it says what must not change, treats "do not fix" and "los ... niet
  op" as no fix, reads the declared stack of a project that does not exist yet,
  and adds no stack guidance at a mixed root without a path (ADR-0283,
  LocalHub#280).
- Sessions record the evidence task guidance asks for against what tools observed:
  command exit codes, refusals, fetches, and images as captured, delivered or
  inspected by an image-capable model. `/skills guidance` shows each requested
  capability as planned, unavailable, denied, failed or passed. Checks, gates and
  permissions are unchanged (ADR-0282, LocalHub#279).
- Project packages can declare reviewed run recipes (`[[recipe]]` in
  `skill.toml`): directory, program and arguments, readiness, scenario, cleanup,
  variable and credential names, and the files they were validated against. With
  task guidance on, the recipe for the task's component is offered with whether
  it is still validated. Recipes hold no secrets, grant nothing and are never run
  by the host. `/skills recipe-draft [list | N] [component]` turns a command that
  succeeded in the session into a draft to review; nothing is written (ADR-0281,
  LocalHub#278).
- Built-in task guidance: six short procedures (explain, investigate, implement,
  refactor, review, measure) and supplements for Rust, .NET, web, Three.js,
  Tailwind, Godot 4, CLIs, libraries, services, desktop apps and games. They are
  available only with `[skills.guidance]` on, rank below any installed package,
  and are replaced by a package of the same name (ADR-0280, LocalHub#277).
- Task guidance follows the work: when a turn moves to another component, the
  next provider request gets that component's guidance; a follow-up such as "go
  on" keeps the task in progress, also after a resume; changed, removed or no
  longer trusted packages are never reused. Guidance appears once per request and
  survives compaction (ADR-0279, LocalHub#276).
- `[skills.guidance] mode = "suggest" | "assisted"` (default `"off"`): before each
  turn the host chooses task guidance and puts matching packages beside the
  question, by name and reason, or, in assisted mode and for a clear match, the
  procedure's own text. It registers the skill tools, changes no permission,
  check or limit, and never picks a user-only package (ADR-0278, LocalHub#275).
- `/skills guidance` shows which task guidance is active, stale, suggested,
  excluded or unable to support a claim, with the intent, component and reason
  behind each. "Active" means the last provider request held it. The Settings
  row for skill discovery now also reflects a guidance mode (ADR-0277,
  LocalHub#274).
- `select_guidance` chooses one procedure and up to two supplements from the
  user's intent (English or Dutch), the component the work is about and its
  facts, with every exclusion explained. Ambiguity falls back to metadata-only
  suggestions; missing capabilities narrow claims without blocking work
  (ADR-0276, LocalHub#273).
- Skill packages can declare in an optional `[guidance]` section of `skill.toml`
  which intents, stacks, products, paths and capabilities their guidance is for,
  and which `SKILL.md` headings or package files can be loaded on their own.
  Packages without it are unchanged; an unusable section is shown with its reason
  by `localpilot skills show` and never hides the package (ADR-0275, LocalHub#272).
- `localpilot remote setup` says when it starts checking the new address from
  this computer, and gives that check up to 90 seconds per request instead
  of 15. Right after a new machine name, Tailscale first gets the HTTPS
  certificate, so the step could look stuck or fail.
- `localpilot remote setup` (including `--check` and `--undo`) works on a Mac
  with the Tailscale app downloaded from tailscale.com, not only with the
  open-source `tailscaled`. It needs an administrator account. The App Store
  version of the app is not supported yet.
- `/localbox` with no arguments now opens a list of LocalBox models. Choosing a
  model asks what to do with it: serve it (start, adopt and switch to it) or
  benchmark it with LocalBench. To adopt a server that is already running,
  use `/localbox adopt`; bare `/localbox` no longer does this.
- The embedded companion app groups shared sessions by project. Every project
  this phone may reach is listed with its online or offline state, and a
  project's sessions load only when you open it; browsing another project
  leaves the session you are in connected. Drafts are kept per project and
  session, and the project (name and ID, so two folders with the same name are
  told apart) is shown on the approval sheet and beside Stop. A permission ask
  without a deadline can now be answered as soon as it arrives instead of only
  after the next resynchronisation.
- The embedded companion app is easier to use with a screen reader, keyboard
  and large text: replies update in place without moving your reading
  position, a finished reply is announced once (never word by word), the
  approval sheet opens on the request and returns focus where you were, and
  controls meet the 48px touch size. Appearance follows the system light or
  dark setting, with a System/Light/Dark choice under Devices.
- The embedded companion app opens while your computer is unreachable (only
  its static files are kept; no session, device or pairing data), keeps the
  last view, drafts and sync time when the connection drops, and reconnects
  with a fresh snapshot without resending anything. App updates are announced
  and take over once every LocalLink window is closed. A phone app that does
  not match the computer's protocol says which side to update before any
  action.
- A shared session whose copy on the background server lost its order (a gap,
  or a snapshot that did not verify) now recovers by itself: the server asks
  the terminal for one fresh snapshot instead of waiting until the terminal
  happens to send one. A terminal that keeps losing it still ends sharing.
  Phones see the usual resynchronisation.
- `ProjectFacts` reads bounded, read-only facts about the component a path
  belongs to: Cargo, .NET, Node, Godot, Unity, Unreal, Python and Go manifests,
  versions and toolchain pins, existing test targets and scripts, and tools on
  `PATH`. Each fact names its source file and whether it is confirmed, declared
  by the user or tentative; what cannot be read is reported as unknown. Facts
  are cached until a file they came from changes. Nothing runs, and sessions and
  prompts are unchanged (ADR-0272, LocalHub#271).
- The embedded companion app can answer permission asks from a phone (with
  clear answered-elsewhere, expired and unknown-outcome states), shows an
  Attention view and this phone's device record with a revoke action, and can
  turn phone notifications on, test them through the real push path, and turn
  them off. Its notification worker is served at `/push-worker.js`.
- A session records which task guidance each provider request held: every
  project instruction file, skill summary or skill body on offer, why it was
  chosen, and whether its text was in the assembled request (intact, altered or
  absent). The record is read from the request after budget and compaction, kept
  in memory, and available to hosts and tests as `SessionRuntime::task_guidance()`.
  Requests themselves are unchanged (ADR-0271, LocalHub#270).
- `/settings` has Work limits and Actions rows. Enter opens the real choices,
  starting on the one in force, and applying one runs `/limits` or `/actions`, so
  read-only, incognito and between-turn rules are the same as when typed. A refused
  choice leaves the row on the real value, Esc cancels with no effect, and nothing
  is written to configuration (ADR-0270, LocalHub#269).
- The remote gateway gives the companion app what its Devices and
  notification screens need: `GET /api/device` (this device's own record:
  name, scope, workspace limit, paired date; never other devices),
  `POST /api/device/revoke` (the device revokes itself and its cookie is
  cleared), and a test notification (`POST /api/push` with `{"op": "test"}`,
  once every 30 seconds, through the real push path). Answers to permission
  asks from a phone now say why they were refused (`already_resolved`,
  `expired`, `unknown_ask`). A device limited to one workspace is now told its
  scope in `GET /api/workspaces`; it was reported as unknown.

- The embedded companion app can now follow a shared session: pick a project
  and a session shared from the PC terminal, read the conversation, send a
  message (or a follow-up while a turn runs), stop the turn, and run the slash
  commands the PC offers. Controls stay locked for an observe-only device.
- `GET /api/workspaces` on the remote gateway also returns the device's own
  scope (`observe` or `control`), so the companion app knows after a reload
  which controls to offer. The server still decides every action.
- The embedded companion app can now pair a phone: scan the QR code from
  `localpilot devices pair --url <address>` or the full-screen pairing screen,
  or enter the link, or the code and workspace id, by hand. The app confirms
  the address first, exchanges the code once, and checks that the browser kept
  the device credential. Session viewing and controls are not in the app yet.
- The remote gateway's read requests (`/api/workspaces`, `/api/sessions`, and
  reading the `/api/push` key) now work from a browser. Browsers send no
  `Origin` on a same-origin `GET`, so those reads were always refused. A read
  that names another origin, or comes from another site, is still refused.
  Pairing a device without `--url` also prints the workspace id, which the
  companion app needs to pair by hand.
- The remote gateway serves the LocalLink companion app from the binary: one
  pinned, verified release build (`crates/localpilot-cli/client.pin`). The
  build stops if the copy is missing or differs from the pin. `localpilot
  remote status` shows the app's version. See `docs/companion-app.md`.
- Phone notifications (`[remote.push] enabled`, off by default): a paired
  phone can turn them on or off through the gateway (`/api/push`), and while
  a session is shared the workspace server sends it a content-free,
  end-to-end encrypted Web Push when the session waits on a permission ask or
  stops. Only known browser push services, only public addresses, at most one
  of a kind per 30 s; subscriptions are removed on revoke, rotation
  (`localpilot remote push rotate`) or a "gone" answer (ADR-0267).
- `/limits [automatic|wide|very-wide|off]` and `/actions [normal|accept-all]` show
  and change the work-limit mode and the action mode of a running full-screen
  session. They last for the session, never write `.localpilot.toml` or a grant,
  and leave permission, verification and earlier evidence alone. `/actions` also
  works during a turn; a read-only session is never changed by it. The older
  profile and envelope commands keep working (ADR-0266, LocalHub#268).

- A shared session now says which device did what: phone prompts read
  `(phone: Pixel [a19c]) …`, a permission ask answered from a phone says
  "Allowed once from Pixel [a19c]." (and, while shared, "Denied on this
  PC.", "Permission ask expired." and the like), and a phone's cancel says
  "Turn cancellation requested from …" and then "Turn cancelled from …". The
  close confirmation lists the attached devices, and the terminal says when
  the phone disconnect could not be confirmed at exit (ADR-0265).
- `[harness] verification = "advisory"` or `"manual"` lets a project keep verification
  from forcing repair or blocking completion, on every path (turn, step, phase and
  bounded unit). Advisory still runs and records the checks; manual runs none and
  records them as not run. The default `current` changes nothing. A harness step
  whose verification did not pass is committed only with the user-only
  `[harness] commit_unverified = true`; otherwise it stops with the work left in
  place (ADR-0264, LocalHub#267).

- Every host now resolves its action setting the same way. `rpc`, `acp`, `mcp serve`,
  `swarm`, `session resume`, `harness resume` and pairing honor the configured
  profile and Accept all, and a configured `readonly` profile now also protects
  `serve` and its daemon. A session other devices can drive does not take a
  configured `bypass`, `unrestricted` or Accept all, and says so at launch.
  `localpilot doctor` reports the action mode, any pending project request and
  what each kind of host runs with (ADR-0263, LocalHub#266).

- A project can ask for Accept all but only you can authorize it. A project file
  that sets `permissions.requested_action_mode = "accept_all"`, or the legacy
  `profile = "bypass"` or `"unrestricted"`, is now a request instead of a setting:
  the project's profile no longer applies. `localpilot chat` asks once (this session
  or remembered for the project), a stored grant in `project-grants.json` is bound
  to the project path and the requested mode, and a launch with nobody to ask
  declines it unless `LOCALPILOT_ACCEPT_PROJECT_ACTIONS=accept_all` is set. List or
  revoke grants with `localpilot trust actions list|revoke` (ADR-0262, #265).

- `/remote share` without a background server for the workspace no longer
  just ends: `/remote` offers "Start server and share", and starts it only
  when chosen. When the server stops under a shared session, sharing waits
  instead of giving up, with phone access closed, and `/remote` offers
  "Start server and reconnect". While a connection is down, `/remote` offers
  "Reconnect now". A start only acts for the share it was chosen for, never
  starts a second server while one may still be starting, and never stops a
  server. The start choice steps aside for a permission request or question
  (ADR-0261).
- Choose Normal or Accept all action authorization through the user-owned
  `[permissions].action_mode` setting for chat, print and eval. Accept all
  uses the existing Unrestricted profile (ADR-0260, #264).

- `localpilot remote setup` gives your phone an HTTPS address for the gateway
  through Tailscale on this computer (`https://<machine>.<tailnet>.ts.net/`).
  It changes nothing else in your Serve settings and sets `[remote]
  advertised_url`. It offers a random name for the computer first, because
  the certificate publishes the name. It then checks the gateway and the
  address from this computer.
  - It sends a test save that Tailscale must refuse before any change, and
    only accepts changes on settings that have not changed since it read them.
  - It records only what it confirmed. `--undo` removes it, each part only
    while unchanged. A result it could not confirm blocks further changes
    until you check Tailscale and run `--resolve`.
  - `--check` reports what it would do and changes nothing. `--random-name`,
    `--keep-name` and `--yes` work without a prompt.
  - The gateway answers `GET /identify` with its version, only for requests
    addressed to `127.0.0.1:<port>` or `[::1]:<port>` on its own port, so setup can recognise the gateway
    whatever address it was started with (ADR-0259).
- `/remote` in the full-screen terminal now opens a status canvas: relay,
  config, gateway, phone address, whether a phone could pair, this session and
  what it is doing, who is attached here, and the device counts, with actions
  to pair, list devices, share or stop, and refresh. A probed row that could
  not be checked keeps its last known value, labelled with when it was
  observed, next to the current error, and nothing unknown is shown as zero or
  healthy. The status
  line reads "Shared: yes | Devices: 2 | Relay: connected" (or "Sharing
  interrupted | Devices: unknown | Relay: reconnecting in 12s"), with a short
  form in narrow windows (ADR-0258).
- `/remote devices` in the full-screen terminal lists your paired devices (with
  their access, whether they reach this workspace and whether they are
  attached to this session) and revokes one after a confirmation that names it
  by its full id and starts on Cancel. The terminal says only what it knows: a
  revoke the registry could not take in time changed nothing, one still
  waiting is "result unknown" until the registry answers, and a disconnect is
  reported only for this session. Revoking works in incognito (and says that
  the revocation and its audit entry are saved). `localpilot devices revoke`
  now says when a device was already revoked or does not exist (ADR-0257).
- Pair a phone from the full-screen terminal with `/remote pair [observe]`: a
  short form (name, access, reach), then a view with a QR code or the exact
  link, which works once until it expires. Closing the view (or another view
  opening over it) hides the code at once and asks the server to invalidate
  it; the view says how the code ended (used, invalidated, expired, or that
  invalidation could not be confirmed, with Retry and Check, and the status
  line keeps saying so until it is settled). The code
  never enters the transcript, history or logs. A permission request pauses
  the view rather than closing it, and a confirmed pairing offers to share
  the session. Incognito refuses pairing, also while a turn runs (ADR-0256).
- The server can now hand out pairing codes owned by the connection that asked
  for them (`pair_open`): the code is withdrawn the moment that connection ends
  or cancels it, it ends in exactly one recorded state (used, cancelled,
  expired, pushed out by newer codes, withdrawn after wrong attempts, or owner
  gone) that its owner is told while connected, and a lost reply can be
  reconciled by the owner's own receipt while the server keeps the result. A phone
  presenting a code closed on the PC is told so. `localpilot devices pair` is
  unchanged (ADR-0255).
- A shared session now shows who is attached: the status line says how many
  devices (or "devices unknown" while that is not known), the terminal notes
  each device that attaches or leaves (and arrivals and departures it could not
  attribute to a device), and a device that is attached but no longer allowed
  is never presented as authorized (one whose access cannot be confirmed says
  so). `/remote` opens a status view at once and fills in remote settings,
  gateway health and paired devices from a background check; closing or
  replacing the view stops the check, and it never holds up the terminal.
  `localpilot remote status` now says when the gateway check timed out or
  failed instead of reporting the gateway as not running or the port as used
  by something else. At most 64 devices (8 connections each) can be attached
  to one shared session (ADR-0251).

- Configure work sizing with `[harness.granularity].mode`. Choose the existing
  `automatic` policy, fixed `wide` or `very_wide` ceilings, or `off`
  (ADR-0254, #263).

- Required verification follows the work when sizing limits are switched off.
  The same check runner preserves mutation and checkpoint evidence, planned
  verifiers and reviewed step exemptions across sizing settings (ADR-0253,
  #262).

- Ordinary and harness agents can initialize an empty project with Git and an
  empty initial commit before their first write, including without `/harness`
  or an active work envelope. Setup follows the existing permission profile;
  headless refusal or Git failure stops with an actionable reason. Existing
  files, indexes and parent repositories are preserved (ADR-0252, #261).

- `/remote share` in the full-screen terminal shares the running session with
  your paired devices, mid-turn and during a permission request included;
  `/remote stop` ends it and `/remote` shows where sharing stands. Sharing needs
  the workspace's background server (`localpilot serve`); it is never started
  for you. A dropped connection is retried after 1, 2, 5 and 10 seconds and then
  every 30 seconds, and a server that is not running ends sharing with a note on
  how to start it. Phone prompts appear in the transcript as the phone's and
  take an ordinary turn; while a turn runs, a phone's follow-up waits for it
  and a "now" prompt is refused (steering the running turn from a phone is not
  available); a phone can also cancel the turn, answer a permission
  request and run `/clear`, `/name`, `/effort` and `/compact`. While a session is
  shared, quitting asks first ("Keep terminal open" is the default), and F6 on a
  permission request opens remote access without answering it. Pairing and
  device management stay on the command line for now (`localpilot devices`)
  (ADR-0251).
- Paired devices now reach only sessions that are shared with them: a
  full-screen session is shared from the process that runs it, the workspace
  server mirrors it for the devices and passes their prompts, permission answers,
  cancels and remote commands back to that session, which decides each one
  itself. Devices no longer open new sessions or attach to other sessions of the
  workspace (ADR-0250).
- A session now runs in at most one LocalPilot process at a time. Resuming a
  session that another LocalPilot process is running fails with "session busy"
  and names that process, instead of running it twice (so does `localpilot session
  name` for a session that is running elsewhere; name it from that session with
  `/name`); the session is free again
  as soon as that process ends, even if it crashed. Updates to the session index
  from several processes no longer overwrite each other, and prune skips
  sessions that are open elsewhere (it leaves a small empty lock file behind for
  each session it removes). Older LocalPilot builds do not take part in this
  (ADR-0249).
- A shell chain joined with `;` or `|` is judged command by command instead of
  asking as one opaque command: a chain of version checks or read-only commands
  runs unasked under `--permission bypass`, a written path or destructive part
  keeps its gate, and data piped into anything but a plain filter (`curl ... | sh`)
  still asks. `<program> --version` is no longer opaque. In a work envelope without
  a repository diff baseline, read-only `run_shell` commands (`echo`, `ls`, `git
  status`) run, and a command that could write is refused with its cause and the
  way out (`git init` and commit) instead of every command being refused
  (ADR-0248, #259, #260).
- `localpilot remote gateway` lets a paired phone reach this workspace's
  `localpilot serve` sessions. It is off unless `[remote] enabled = true` is set
  in your user config, listens on loopback only, and is reached through your own
  HTTPS tunnel or proxy at `[remote] advertised_url` (also the default address
  for `localpilot devices pair` QR codes). Pairing sets an HttpOnly cookie, the
  server accepts every device connection itself, and requests must match the
  advertised origin and host exactly (ADR-0247). One gateway reaches every
  workspace you serve with remote access on: a paired device lists the
  workspaces it may reach and picks one, and pairing links name the workspace
  that issued the code. `localpilot remote status` shows the gateway, served
  workspaces and paired devices, as does `localpilot doctor`. The gateway
  rate-limits pairing, unauthenticated requests and each device, bounds what a
  socket may send, and closes sockets that stop answering its pings; the
  configuration reference describes reaching it through Tailscale, Cloudflare
  Tunnel or your own reverse proxy. A paired device can list a workspace's
  sessions before attaching (`device_sessions`, `GET /api/sessions`).
- A step that leaves a library on a CDN without an exact version (`@latest`, a
  range, a bare major or none, on jsDelivr, unpkg, esm.sh, Skypack or cdnjs) is
  sent back with the way to fix it: look up the version with `npm view`, list the
  files at `unpkg.com/<pkg>@<version>/?meta`, check every import URL, and write the
  full version. The check reads only the web files the step changed, runs in
  `/harness` for every project and costs nothing without such a URL; a step about
  a page also gets a one-line hint. Tune it with `[harness.rules] cdn_version_pinned`
  (ADR-0246, #258).
- Devices can be paired with your `localpilot serve` sessions. `localpilot devices pair
  [--name] [--scope observe|control] [--url https://…] [--this-workspace-only]`
  prints a single-use code (a QR code with `--url`), and one pairing reaches every
  workspace you serve unless limited. `localpilot devices list` and
  `localpilot devices revoke <id>` manage them; a revocation applies everywhere and
  ends the device's open connections. Devices connect only through a registered
  gateway, are checked against their scope before every command, and act under
  their own identity; credentials are stored hashed in an owner-only per-user
  registry, and an audit log records pairings, attaches and revocations without
  secrets (ADR-0245).
- A work step is no longer refused for a probe script it writes to its own scratch
  directory (it is not part of the repository diff), and `replace_in_file` with
  `regex: false` and `all: false` is accepted as the exact edit it is. A regex or
  every-occurrence replacement is still refused, with a message that names the
  accepted form, and the work-unit instruction now says so (ADR-0244, #257).
- A read-only PowerShell check no longer stops on "run code with uninspectable
  file targets" under `--permission bypass`. A `powershell -Command` string that
  is one of `Select-String`, `Get-Content`, `Get-ChildItem`, `Get-Item`,
  `Test-Path` or `Resolve-Path` with literal arguments and paths is inspected as
  a read of those paths; anything else, a pipe, `;`, `$`, a redirect or an
  unknown parameter, is still asked about. The code string of a command that
  stays opaque is no longer read as a path, so a pattern with `=` is not refused
  as "outside the workspace" (ADR-0243, #256).
- A served session can be discovered and driven without a terminal. `commands`
  lists the slash commands a remote client may run (`compact`, `clear`, `name`,
  `effort`, with their arguments and the scope they need), `sessions` lists live
  and recent sessions, `attached`/`hello` advertise the server's capabilities, and
  `run_command {name, args}` runs one of those commands while no turn runs. Unknown
  or local-only commands are refused and never sent to the model (ADR-0242).
- Mutating commands on a served session can be retried safely. A `prompt`,
  `cancel` or `permission_reply` carrying `request: {instance, client, n}` runs at
  most once: a retry gets the original reply, a reused number with another command
  is refused, and a request the server no longer remembers, or one issued to an
  earlier server process, is refused as `outcome_unknown` without running. This
  holds across a session being closed after inactivity and resumed (ADR-0241).
- Served sessions number their events. A client that declares `resume` on
  `attach` can reconnect with `since: {epoch, seq}` and get exactly the records it
  missed, or a `snapshot` of the session (turn state, plan, pending asks, the
  current turn's text and the stored transcript tail) when they are no longer
  held. A client that falls behind gets `resync_required` instead of silently
  losing events, and a closed session sends `session_closed`. The server now
  refuses records with a newer protocol version, as the stdio path does.
  Library users: `RuntimeEvent` gains `TurnStarted` (ADR-0240).
- Several clients attached to one `localpilot serve` session now share its
  permission asks. Every attached client is shown every ask, including one that
  attaches after it was raised; any of them may answer, the first answer wins,
  and an ask no longer dies with the client whose prompt raised it (it still
  expires after 300 seconds unanswered). A `follow_up` prompt sent while a turn
  runs is queued and runs next instead of being refused; `cancel` drops queued
  follow-ups. Clients that declare the new `acks` capability on `attach` get
  `accepted` / `rejected` (with a fixed set of codes) replies and
  `permission_resolved` events; other clients see no new record types.
  Permission answers, steers and cancels are recorded in the session log with
  who made them (ADR-0239).
- A work step can now create one ordinary file and correct it. A file the step
  creates is sized against its own allowance (200 lines under a 32,000-token
  context budget, otherwise 600) instead of the 80 or 200 line edit budget, counts
  as one region however long it is, and edits to it in the same step no longer
  need a second region. The refusal names the figures that were exceeded.
  `/disable-envelope` and `/enable-envelope` switch the work envelope's size limits
  off and on for the session, including `/harness-resume`; not advised without a
  reason, and permission and verification still apply (ADR-0238, #254).
- A step that stops without committing no longer blocks its own next resume. The
  files it left in the working tree are recorded, and the next resume of the same
  step continues from them instead of stopping on `no_stale_uncommitted`; the work
  envelope still counts them as that step's work. A file changed since, or any
  other uncommitted file, still blocks. The resume review names the files
  (ADR-0236).
- The agent's system prompt now says which operating system and shell it runs
  on, and which commands from other platforms do not apply there (on Windows:
  PowerShell, no `open`, `xdg-open` or `&&`, `start <file>` opens a file). A
  model that was not told reached for `open` to view a page on Windows, a
  command that does not exist there (#253). The prompts that write and revise a
  plan say how a step's `verify:` command is run (directly, split on spaces, no
  shell) and name the host, because a plan is written without tools and the
  shell hint a tool carries never reached the planner.
- A plan whose `verify:` command cannot run on this host (a program that is not
  on `PATH`, a pipe or `&&`, a quoted argument, backticks around the command, a
  shell builtin or a PowerShell cmdlet) is sent back to the planner with the
  reason, like a missing scope line, instead of ending its first step as
  unverified. The resume review names the next step's command when it cannot run,
  and the stop names the step's `verify:` line (#252, ADR-0237).

- `/harness-resume` in a folder that is not a git repository no longer ends with
  git's own "not a git repository" after the plan was approved. The review of
  what approval does now says the folder gets a repository, and approving runs
  `git init` with the harness's local files kept out through
  `.git/info/exclude`; nothing else is committed. Without that approval
  (`harness resume`, `rpc`, `eval`) the harness stops before a step starts with
  an error that names `localpilot init --git` (ADR-0235).

## v6.0.0 - 2026-10-26

Coordinated LocalX release.

- The default tool core now includes `git_status`, `git_diff`, `git_log` and
  `search_definitions`. With the broker on, revealing one of them in the middle
  of a session changed the tool list and made hybrid models re-process the
  whole conversation (about 3,700 tokens and 2 s on Bonsai 27B at turn three of
  a scripted session). The cost is about 560 more prompt tokens per request. A
  configured `[tools] core` is unchanged (ADR-0234).

- `eval` now continues uniform Python identifier renames in verified bounded
  units by default (`[harness.granularity] headless_rename_units`, default 8).
  A four-site rename under the conservative work envelope can now finish in a
  single headless prompt. Set the value to 0 in user configuration or the
  environment to turn it off; project files still cannot set it, and the
  general `headless_units` mode stays off by default.

- Opt-in headless units no longer open a unit when the full verification
  passes at a refused edit; the edit stays refused and the model is asked for
  its final answer, as with units off. A failed check opens a unit only after
  the work envelope refused a write in the current unit; otherwise the unit
  keeps its ordinary repair attempts. Checkpoint notes carry bounded, redacted
  context for the unexecuted edit and stay with the task through compaction.

- Mesh endpoint renewal now rechecks lease validity before each atomic file
  replacement attempt. A Windows sharing violation can no longer leave a
  pending renewal that publishes a new generation after the lease expires.

- A shell call authoritatively refused before invocation no longer counts as
  an opaque launch when checking opt-in headless checkpoint eligibility.
  Actual launches, including failed commands, still disqualify the unit.

- Opt-in headless checkpoint feedback now distinguishes earlier applied edits
  from the refused write that ended a unit. That write remains pending and
  requires an ordinary retry; a checkpoint never reports it as complete.

- Opt-in selective Python rename continuation now refuses supported multi-hunk
  rename requests before mutation and suggests one bounded exact edit. Normal
  permission checks, unit budgets, checkpoints and final verification still
  govern the retry. The experiment remains disabled by default.

- Work-envelope refusals, permission denials and typed unavailable backends no
  longer count as failed model execution when deriving work reliability.
  Completed commands reporting failure are neutral too. Errors remain visible;
  malformed calls, actual unusable execution and failed changed-unit checks
  retain their conservative behavior. Editing limits and continuation defaults
  are unchanged.

- Wire explicit `self-review`/`selfimprove` validation and evidence commands, and
  separate content-bound patch promotion confirmations, through the common
  service. Add `/selfimprove preflight`, `evidence` and `validate <reviewer>` with
  a distinct host-access confirmation and cooperative cancellation. Production
  patch callers use the mandatory capability gate. Remove the older branch-name
  approval API and unused descriptive gate helper. Add explicit, review-bound
  recovery inspection and acknowledgement without replaying interrupted effects
  or certifying validation.

- Serialize reset, proposal creation, build, reload and discard with validation
  and promotion. Journal exact application-state checkpoints for interrupted
  promotions; reconcile only proven transitions after explicit inspection.
  Release the reload guard after a successful Windows child launch and before
  waiting; roll back state only when launch has not occurred. Refuse a lost
  authority lock file instead of recreating its inode. Evidence displays compare
  complete receipts before labeling historical data currently verified.

- Add a common promotion service that holds the repository lock through
  source promotion and atomic loop-state persistence. Bind passing receipts to
  locally completed observations, retain per-run evidence and source snapshots,
  and reject edited or relabeled receipts. Resolve static Git from an absolute
  host executable outside the project.

- Keep trusted host launcher names when resolving executable aliases, including
  Homebrew `rustup` links to `rustup-init`, while hashing physical target bytes.
  Refuse project-owned executable search aliases. Exercise actual validation
  crashes, concurrent attempts, output redaction and exhausted budgets; persist
  exact promotion ref goals before effects for later recovery inspection.

- Add a proposal execution coordinator using single-use evaluation
  consent and the existing permission-gated runner. Restrict commands and
  environment to the reviewed plan, retain process ownership through cleanup,
  and persist partial/final observations before completing the authority journal.
  Ordinary quality callers keep their existing behavior.

- Add static `self-review preflight --id` for proposal diff/source identity,
  trusted-base Rust command plans and explicit host-access risks. It runs no
  proposed checks or promotion. Preserve persisted proposals when a review handle
  is dropped, retain their original base/scope, and write provenance atomically.
  Include new scoped files in the produced diff before declaring a proposal empty.

- Harden static proposal Git operations against implicit hooks, signing and
  diff helpers. Refuse unsupported filter attributes before checkout/index
  effects while supporting unused filter configuration. Guard existing
  symlink/junction edit targets and truncate Unicode diffs at valid boundaries.

- Add proposal-validation contracts: separate execution, promotion
  and publication authorities; content-bound evidence; and repository-wide
  locking with durable nonce reservations. Publication uses distinct draft-,
  target- and account-bound consent while retaining the common lock through its
  observed outcome and durable local event. Ambiguous publication blocks another
  attempt until explicit inspection; no automatic replay. Require one active
  authenticated account and one matching created-object URL from the host CLI.
- **Work envelopes measure changes made during the turn.** Ordinary turns now
  snapshot tracked dirty files at turn start, report the files and counts when a
  work envelope refuses completion, and retain the refusal as a system notice
  that tells the model to preserve existing work.

- Update the shared async runtime to Tokio1.51.6 and the TLS security fixes
  while preserving Rust1.82 and existing runtime features. Guard the audit
  exceptions for unbuilt optional QUIC dependencies against activation.

- **Opt-in selective Python rename units.** User-only `headless_rename_units`
  lets `eval` continue a uniform identifier rename through bounded, verified
  units. Syntactic proof never replaces the original full check. Existing
  permissions, edit limits and global-unit behavior remain; default is off.

- **Refresh transport and YAML dependencies.** Update the TLS implementation,
  certificate verifier and bundled roots to security-fixed releases. Agent and
  skill YAML uses the maintained YAML organization parser; remove the unused
  configuration YAML backend. Rust 1.82 and TLS certificate validation remain.

- **Bounded-edit defaults restored.** Withdraw the experimental measured-edit
  accounting, refusal wording and small-session two-region profile after the
  combined evaluation regressed. Existing work caps and conservative attempt
  accounting apply again.
- **Python verification selection works across platforms.** The evidence-based
  pytest/unittest adapter recognizes the stack detector's `python3` command as
  well as `python`, preserving its configuration checks on macOS and Linux.

- **Evaluation tasks reach the model unchanged.** `eval` no longer appends the
  permission-checked test operation and an instruction to run it to the task.
  The permission preflight and the rule that a denied verifier invalidates the
  run are unchanged; the host's verification gate still runs the granted check.
  On the long-task harness the appended instruction cost solved tasks (27/48
  with it, 34/48 without) and roughly doubled tool calls and wall time.
- **Headless unit notes keep the task's scope.** After a unit checkpoint the
  model is told to continue only if the request still needs changes and to
  report, not fix, unrelated existing failures.
- **A failing automatic check no longer sends read-only answers into unrelated
  repairs.** When `eval`'s automatic check fails on repository material the
  turn did not change, the turn ends unverified with the answer kept instead of
  asking the model to fix the failure; changed work keeps the repair loop.
- **Automatic work sizing never runs repository helpers.** The per-turn status
  scan, change inspection and per-path fingerprints run without the filesystem
  monitor, with every filter driver configured in the workspace or a nested
  repository disabled, under a time and output bound; filtered paths compare as
  raw bytes and can only over-count. A changed submodule no longer drops the
  work baseline.
- **`SessionRuntime::preflight_eval_verification` returns `Result<(), String>`.**
  It only establishes permission; callers that need the resolved check use
  `resolve_verify_check`. The first-party corpus test now grades each task as
  its own Cargo workspace, so it passes when the temp directory sits inside
  another workspace.

- **Headless evaluations can finish multi-site edits in bounded units.** Opt in
  with `[harness.granularity] headless_units` (user config or environment, at
  most 8). After an executed syntax check of a Python-only unit, `eval`
  continues the same task in a fresh unit; the task completes only when the full
  verification passes. Off by default, with unchanged behaviour.
- **Fixed** default-feature builds failing clippy on an unused close-out helper.

- **Permission refusals give the model usable alternatives.** Human grant setup
  stays in session warnings/logs and explicit user shell results. Two consecutive
  equivalent refusals nudge a change of approach; the third stops the turn with
  a dedicated permission diagnostic. Cosmetic shell timeout changes count
  together; different targets, commands, structured grant corrections and
  intervening tool attempts reset the count. Every attempt freshly checks policy.
  Eval preflights test access before requesting the model, uses existing user
  command grants for the model and verifier, and emits no scorecard when the
  verifier is permission-denied.


- **Absent knowledge indexes no longer invite query loops.** Knowledge search
  is hidden from provider tools and broker discovery while both indexes are
  absent. Availability is rechecked for each request and stale call; an index
  built during the session restores the tool immediately. Stale calls report
  that no query ran and allow other work; only consecutive stale attempts
  count toward the dedicated loop stop.
  Ordinary empty searches and present-but-corrupt indexes retain their behavior.

- **Harness session learning belongs to the full-screen timeline.** LocalMind
  close-out reports ordered lesson, graph and primer results through notices,
  with skipped stages as warnings and a `Learning from session` status label.
  Learning no longer prints stderr or a separate spinner under the UI; plain
  CLI close-out keeps its existing presentation. Cancellation waits for learning
  writes to finish, and queued prompts stay behind their step's notices.

- **Full-screen chat recovers from stray terminal output.** Harness and
  wait-resume completion repaint the entire screen, including on failure or
  cancellation. Ctrl+L also forces a redraw without changing session state.

- **The composer cursor follows the text on wrapped rows.** Drawing uses the
  editor's grapheme-wrapped rows directly, keeping cursor movement, clicks,
  height and scrolling aligned for long prompts and search input.

- **Mixed patches cannot skip work bounds through outside targets.** Every
  normalized write target spends the same cumulative budget, including scratch
  and external paths. A target normalization failure refuses the request;
  permission checks still decide whether each target is authorized (ADR-0224).

- **Bounded write refusals constrain opaque retries.** After a write exceeds its
  work bounds, shell commands and background starts are refused until a smaller
  bounded write succeeds or a fresh unit begins. Bounded reads, background
  inspection/cleanup and automatic verification remain available. Guidance to
  replace a global substitution with exact edits does not impose this restriction.

- **Exact edits preview unambiguous separate changes.** Bounded work admission
  counts changes separated by uniquely aligned unchanged lines before dispatch.
  Repeated or reordered shared lines retain the existing admission behavior.
  Refused edits do not spend the unit; the final repository diff remains authoritative.

- **Compacted runtime feedback keeps its origin.** Summary bullets no longer
  label synthetic verification or repair feedback as a user request. Diagnostic
  evidence, tool summaries and the retained user instruction remain available.

- **Windows shell guidance describes the existing execution choices.** The tool
  advertises direct `program` + `args` invocation and the PowerShell fallback,
  including Windows PowerShell 5.1's lack of `&&`. Command execution, permission
  checks and timeouts are unchanged.

- **Prompts queued during LocalMind actions start automatically.** Graph reindex
  and review actions drain the same serial queue as prompts and shell commands,
  preserving submission order and keeping output below its matching prompt.

- **Text search advertises its literal default.** The query and tool descriptions
  explain that regular expressions require `is_regex=true`. Matching behavior
  and empty results are unchanged.

- **Verification retries preserve the requested scope.** Failed-check feedback
  asks for relevant repairs and reports unrelated blockers without authorizing
  additional work. Verification requirements and failure stops remain intact.

- **Automatic eval checks distinguish read-only answers from implementation.**
  With a valid bounded-work baseline, pure inspection can finish without running
  unrelated project tests. Explicit `--verify`, command overrides and configured
  checks still run; edits and opaque/partial effects retain verification.
  MCP calls remain opaque even when the local Git diff is empty.

- **Context compaction keeps runtime feedback with the user request.** Synthetic
  verification and repair messages no longer start a new user exchange that can
  cause the actual instruction to be dropped under context pressure. Tool-call
  pairing and the instruction-loss guard remain in force.

- **File-path aliases keep secret protection.** Read/write effects classify both
  the requested path and normalized target. Directory text searches exclude
  protected descendant content; an explicitly named file uses its own read gate.
- **Structured patches reject duplicate destinations and report partial errors.**
  Normalized aliases cannot overwrite an earlier operation in the same batch.
  A late I/O failure reports completed operations and actual touches as failure;
  per-file atomic writes do not imply a multi-file rollback transaction.

- **Documentation clarifies legacy check configuration.** `test_command` is a
  phase check used only when explicit `harness.checks` are absent.

- **Repeated calls to an absent knowledge backend stop early.** When
  `knowledge_search` freshly finds neither knowledge index, changing queries
  does not reset the consecutive-observation guard: the second call explains
  recovery, and the third stops with a backend-unavailable detail. Every retry
  still executes; a newly created index restores ordinary searches immediately.
  Empty results and plain MCP text do not count as backend absence.

- **Implicit file reads return a bounded first page.** After permission, the
  builtin returns complete lines within the existing byte/line caps, reports
  the actual partial range and supplies an exact next-page call. Small files
  still return whole; oversized single lines and explicit over-cap ranges retain
  bounded retry refusals. Missing paths report ordinary I/O errors. Repeating
  the same page can still stop for no progress.

- **Python completion checks use evidence to select a runner.** Explicit pytest
  configuration selects pytest; other Python projects and `tests/test_*.py`
  layouts use available pytest or standard-library unittest discovery. Automatic
  checks refuse zero tests and report missing/imported dependencies rather than
  treating them as a pass. Configured commands, reviewed exemptions and the
  permission gate retain precedence. An unchanged Git diff still does not
  discharge an opaque command's verification obligation.

- **Bounded completion inspection handles binary files and Python artifacts.**
  Untracked `.pyc` and `.pyo` files (including those in `__pycache__/`) are excluded and reported in
  inspection evidence; staged or tracked versions still count. Binary changes
  carry size and SHA-256, consume one file and region, and require the existing
  verification signal. Their aggregate limit is 64 KiB of old plus new bytes,
  so replacing a 40 KiB asset exceeds it; refused work stays on disk for splitting
  or separate explicit review. Text limits and opaque-command verification
  obligations remain in force. Inspection evidence advances the session-log
  format to v9; older logs remain readable, while older binaries explicitly
  refuse v9 logs (use an older log or a fresh session when rolling back).
  Non-compiled, unignored files inside `__pycache__/` still count as deliverables.
  Discard cleanup also preserves excluded artifacts and owned execution evidence.

- **The tool broker is on by default.** Sessions now advertise a lean core tool
  set plus `tool_search`/`tool_load` and reveal other tools when a request names
  them or a call needs them, instead of sending every tool's schema with every
  request. On the tested 16k configurations the first request was about 3,600
  instead of 8,000 prompt tokens. Longer evaluations were mixed — better in four
  of six cohorts, worse in two — and this default is a product decision
  (ADR-0219). To keep the previous behaviour, set `[tools] broker = false`.
  Sub-agents still run without a broker.

- **The tool broker ranks by intent, not by a word that happens to be in a tool
  name.** A tool's name now adds to its score only when a request names it —
  exactly (`git_log`), or with every word of a multi-word name ("release
  codename") — so "which commit last changed this" no longer surfaces
  `git_commit` (it does not reveal `git_log` either), and "where is the class X
  defined? give the file path" now surfaces `search_definitions`. Explicit tool
  names in a request are recognised by the request-driven reveal. The `git_log`,
  `git_commit` and `search_definitions` descriptions say more precisely what
  they do (ADR-0218).

- **The permission dialog grows with what it asks about.** It had a fixed width
  of at most 72 cells and a fixed height, so a long path or command was cut off
  and could push the `Y allow once` / `N deny` line out of the box. It now takes
  70% of the frame width (at least the old 72, at most 100), wraps the target
  over as many rows as it needs and grows to fit, within the frame. When a target
  is too long even then, the middle is replaced by a `… N more rows …` marker so
  the start and the end stay visible, and the answer keys always stay on screen.
  The screen-reader layout wraps the target too and keeps its 72-cell width
  (LocalHub#238).

- **Retrieved memory now sits beside the question in ordinary sessions.** Project
  memory, primers and rule cues used to end up at the end of a long system
  prompt, where the models measured so far passed over them: in tool-using turns
  a convention was used 5 of 30 times there against 23 of 30 beside the question
  (a second model: 0 against 8). They now go in front of the question in the
  turn's user message, as `print --answer-only` already did. The project's
  instruction files, the project-facts block and the work profile stay in the
  system prompt. The text is rebuilt every turn, never stored in history and not
  attached to a repair or steering message. Set `[context]
  retrieved_beside_question = false` to restore the earlier placement (ADR-0217).

- **Git tools no longer hang under `localpilot rpc`.** `git_status`, `git_log`
  and the other git tools started git with the caller's stdin, which under
  `rpc` is the protocol pipe; on Windows the git process then never exited and
  the turn waited until it was cancelled. Git now gets a closed stdin, and a
  git call that runs longer than 120 seconds is stopped together with any
  process it started. A stopped command that changes the repository may have
  partly completed, and the message says to check `git status` first.

- **The tool broker reveals the tools a request names.** With `[tools] broker =
  true`, each user request (and user steer) is ranked against the tool catalog
  before it is sent, and up to three strongly matching hidden tools are revealed,
  so a model that never calls `tool_search` still sees them. On by default with
  the broker (`[tools] prompt_reveal`); revealing grants nothing. In a 16k-window
  pilot with a small local model the broker now solved 28 of 36 tasks against 27
  of 36 with the full tool set (18 of 36 without request reveal), with a median
  first request of about 3,700 instead of 8,000 prompt tokens. It was not faster
  overall in that pilot.
- **A stable tool order with the broker on.** Always-advertised tools come
  first and revealed tools follow in reveal order, so a new reveal no longer
  reshuffles the tools a prompt cache could reuse.
- **A clearer `git_diff` description.** It now says it shows uncommitted
  changes: unstaged by default, staged with `staged`, optionally for given paths.

- **A warning when `max_tokens` leaves no room for input.** With a reply cap
  close to the context window (for example `max_tokens = 16384` on a
  16,384-token window) the input budget fell back to its 4,096-token minimum
  and the context gauge measured against that, so a short exchange could read
  as nearly full. Every session start now warns once with the numbers and a
  suggested `max_tokens`, `localpilot doctor` shows the reply cap, input room
  and input budget per provider, and the footer gauge reads
  `used/budget input (N%)` so it is clear what the percentage is of.

- **A shorter agent system prompt.** The default prompt is about half its
  former size (6,246 to 3,093 bytes in an empty workspace, work-unit limits
  included) with the same rules: it no longer repeats the list of tool names
  the provider already receives, drops hints that only restated a tool's own
  description (`remember`, `skill_drafts`, `active_skills`), states each rule
  once, and names each write tool only when the agent has it. The automatic
  work-unit instruction keeps its limits, verification and stop rule — and
  that the limits hold through shell and MCP commands and across compaction —
  without the profile's internal provenance. `ask_user` now says in its own
  description what to do when no user can answer.

- **Smaller tool schemas in every request.** Built-in tool schemas are sent
  without the annotations the schema generator adds (the `$schema` URL, type
  titles, integer-width formats, `default: null`, and LocalPilot's internal
  repair markers), cutting the advertised tool definitions from 27,550 to
  23,236 bytes of JSON for the built-in set. Nothing that decides which inputs
  a tool accepts changes, MCP tool schemas are sent exactly as their server
  provides them, and a test now fails if the fixed prompt overhead grows past a
  recorded ceiling. The longest tool descriptions (the LocalMind tools, `swarm`,
  `delegate`, `ask_user`, `search_definitions`, `replace_in_file`) were also
  tightened to what each tool does and when to use it, bringing the default
  set's tool definitions to about 21,000 bytes.

- **Repeating a call that just returned stops quickly.** When a tool call has
  the same input and returns the same result as the call right before it, the
  result now says so and asks the model to change the input or approach; a
  third identical repeat stops the turn (`NoProgress`, with the tool and
  fingerprints in the session log) and skips any further copies queued in the
  same response. Every call still runs, so polling that advances or a re-run
  after an edit is never treated as a repeat, and the stop applies with or
  without an operator tool budget (ADR-0215).

- **The context gauge and compaction count the tool schemas.** Every request
  carries the JSON schemas of its advertised tools — about 7,000 estimated
  tokens for the built-in set — but the estimate only counted messages. The
  provider's prompt count includes the schemas, so pairing it with the
  messages-only estimate turned that fixed overhead into a "tokenizer
  correction" of about 6x applied to all later history: on a small window the
  gauge read nearly full after one short exchange and compaction trimmed far
  too early. The estimate now covers messages plus advertised tool specs,
  compaction reserves the specs out of the history budget, and calibration
  compares like with like. When the remaining budget is so small that
  compaction would drop the user's input or a steering message from the
  current turn, the turn now stops before sending and says how much each part
  of the prompt needs, instead of sending a request that silently ignores the
  instruction (ADR-0214).

- **The first `harness resume` is no longer blocked by its own plan.** After
  `intake` and `plan` the only uncommitted files are `brief.md` and
  `PROGRESS.md`, and `no_stale_uncommitted` stopped the run over them. `resume`
  now commits those two as their own commit before the first step. Any other
  uncommitted file still blocks, and then nothing is committed.

- **Planning now says exactly how to declare a step's scope.** A plan with an
  automatic work profile was rejected for "no scope" on every step, because the
  planner template showed three metadata lines and the instruction to add a
  fourth never said where it goes. The instruction now follows the template,
  shows the line and a whole step, and applies to drafting, replanning and
  revising. A missing scope names the line to add; an oversized step names what
  it declared and which limit it broke.

- **`localpilot print` can read a folder you have trusted.** It used to refuse
  every tool, file reads included, unless `--allow-writes` was passed. In a
  folder trusted with `localpilot trust add` it now reads, searches and runs
  read-only commands, and still writes nothing without `--allow-writes`. In an
  untrusted folder nothing changed, but `print` now says up front that no tool
  can run and how to allow it (ADR-0213).
- Record pair-seat evaluation close-out, independent review authority and
  scoring boundaries in ADR-0212. Reconcile the completed matrix and verify an
  opt-in concrete-defect brief with synthetic native controls; larger live
  samples and A3B treatment effects remain explicitly deferred.

- **Answer-only lesson uplift uses project context beside the question.**
  `print --answer-only` offers and executes no tools, preserves the stored
  question and attachments, and keeps retrieved context request-only. Lab
  uplift uses this mode in both arms and refuses baselines from another mode.
  Ordinary coding sessions retain their existing context placement and tools.

- **Native Python owner tests are independent of ambient pytest installations.**
  Their fixture runner executes real unittest cases and rejects empty or failing
  suites. Failed checkpoint assertions retain bounded, redacted verifier details.

- **Mesh tool traces show actual diagnostics.** Wrapped results expose a bounded,
  redacted execution status or refusal reason instead of repeating the tool name.
  Capture defaults and permission decisions are unchanged.

- **Pair-seat review scores distinguish model judgement from integrity refusals.**
  A bounded native post trace records verdict origin even with capture disabled.
  Evaluation rows preserve raw protocol decisions and expose separate model-only
  scoring; automatic refusals and unknown or incomplete evidence earn no quality
  credit. Changed-tree rechecks retain their automatic origin.


- **Slow local models are no longer cut off by default.** `localpilot print` has
  no built-in turn time limit any more (it was 600 s), and an uplift run has no
  per-turn limit (it was 120 s). Set one with `--turn-timeout <seconds>` on
  either command, or with `[harness] turn_timeout_secs` for `print`. An uplift
  run is still stopped by its wall-clock and token ceilings. When a turn or run
  with no limit has been going for a while, a one-time note on stderr says so
  and shows the flag and the config example (ADR-0208).
- **Pair-seat owner deadlines report their actual scope.** The owner loop budget
  and its exit grace are separate from native turn timeouts and final assessment.
  An owner-only `--owner-exit-grace` option keeps the 60-second default and accepts
  zero; rows expose budget reach, loop overrun and phase durations even when the
  engine finishes cleanly during grace. Idle polling respects remaining budget.

- **Pair-seat owner results include the final journal.** Escalations and review
  requests written just before engine exit are retained. Hidden-test rows
  distinguish live-request observation from final-tree fallback, and protocol
  completion comes from session state. The driver skips scripted agreement
  after observing child exit.

- **A rerun request no longer outlives its lesson.** A request about a lesson
  that was rejected, merged, rewritten or split is closed instead of being
  listed as something to start. `localpilot lab rerun` says "run again" only
  when that tier has already produced a result for the lesson, and the tier
  name is written the same way in `lab list` and `learning review show`.
- **Mesh owners can checkpoint source before adding its tests.** Verified,
  changed intermediate units produce durable notes before a fresh bounded
  turn. Bare Python source can receive an isolated syntax check; final review
  still requires the full applicable test check. Restarting preserves progress
  and the checkpoint limit. Failed, oversized or lease-lost units cannot use a
  checkpoint or no-edit retry to submit partial work.

- **The lesson lab is documented where its behaviour is owned.** The security
  doc states what each lab tier may run, who trusts what, and what a result can
  and cannot do. The testing doc lists the offline acceptance corpus, where each
  situation is proven, and its limits. The wiki gains the `lab` command
  reference and a how-to for testing a lesson before accepting it.

- **Mesh owners verify before submitting work.** `mesh run --own` requires a
  completed turn and a passing native verification check before REVIEW_REQUEST,
  including retries that make no new edits. Missing, failed or denied checks
  retain partial files and lead to escalation after one retry. Valid readonly
  verdicts retain their separate contract; no permission grants change.

- **Review now shows why a lesson was proposed and what testing found.**
  `localpilot learning review show` and the terminal review show two cards for
  each lesson: its hindsight (what was intended and observed, the facts, the
  cause, where it applies, and whether a model or the fallback wrote it) and
  each lab result (what was run, the verdict in plain words, its limits, and
  whether it is stale). Below them: what the lab can run for the lesson, its
  uplift runs, and open rerun requests. A result is described, never applied —
  nothing is preselected. Lab runs still start only from the command line
  (ADR-0203).
- **Rewriting or splitting a lesson no longer keeps its old test result.**
  `localpilot learning review edit` now closes the original as history, with
  its lab results, and accepts the rewrite as a new, untested lesson; it also
  takes `--cause`, `--applicability` and `--intervention`. New `learning review
  split draft|show|approve` has the configured model draft narrower lessons for
  a reviewer to approve. `localpilot lab rerun` records a request for a Replay
  or Uplift run without starting one. The lab no longer runs against a lesson
  that was rejected, merged, rewritten or split. A lesson a run found harmful
  is not auto-accepted in any review mode (ADR-0202).
- **Seat-evaluation timeout reporting.** Native mesh logs expose resolved
  per-turn deadlines and their builtin/config source. Driver result rows retain
  observed stops, runtime timeout counts and trace completeness independently
  of verdicts and driver kills, including failed rows without response capture.
  Existing timeout selection, defaults and review retry policy are unchanged.

- **`localpilot lab uplift` measures whether a lesson helps.** For a lesson with
  approved test questions, it runs them with and without the lesson through
  LocalBench and records `Supported`, `Contradicted` or `Inconclusive` on the
  lesson in review. It drives real model sessions, so it is off unless the
  project's committed `.localpilot.toml` sets `[lab] uplift = true`, and every
  run first shows what it will do and what bounds it: 3 trials, 120 s per turn,
  30 minutes and 400 000 tokens by default, each adjustable with a flag. A run
  that passes a ceiling, is cancelled, or stops halfway is recorded as invalid,
  never as a result. `localpilot lab status` shows each run; a stopped run's
  finished baseline can be reused with `--resume`. Set `[lab] localbench` in
  your user config if the program is not on your PATH (ADR-0201).

- **Readonly review completion.** Denied writes still spend attempted-operation
  budgets, but unchanged readonly reviews no longer require owner verification
  solely because of those attempts. Authorized writes, partial failures and
  harness checkpoints retain required verification, including after a permission
  downgrade. Reviewer test commands remain permission-gated.

- **Review search-stall investigation.** Offline runtime-to-verdict replays
  cover variant-query exhaustion, productive discovery and exact-repeat
  recovery. Documented the progress heuristic's evidence limits and retained
  existing permissions, thresholds and safe escalation.

- **Opt-in review attempt diagnostics.** `mesh run --review-diagnostics <new-file>`
  captures redacted, bounded initial/repair response samples and outcomes for
  missing-verdict investigations. The seat-eval driver can preserve the capture
  with its versioned run evidence. Capture stays outside the mailbox and does
  not change permissions, retries or escalation.

- **Versioned pair-seat review controls.** The evaluation driver can select
  `roman-v2`, whose clean tests cover the explicit bool requirement. Review
  rows retain case and fixture hashes; legacy fixtures and run names remain
  available. Documented severity criteria distinguish raw score mismatches
  from supported coverage findings.

- **Short-file reads respect separate line and byte limits.** Automatic work
  sizing no longer compares file bytes with the line cap. Ordinary short text
  files can be read whole after authorization; too many lines or bytes still
  require explicit pages. Denied reads never inspect contents, and explicit
  page output retains its existing bounds.

- **Pair-seat evaluation evidence.** A current-build LocalBox A3B review
  baseline caught 3/3 planted boolean defects and accepted 2/3 clean controls.
  The remaining false revision contradicted its own blocking finding; the
  evaluation report records settings, timings and the limits of these samples.
  A Flash Next batch caught 3/3 planted defects and accepted 1/3 clean controls;
  two clean reviews escalated without a verdict. Read-guard and search-loop
  follow-ups are recorded separately from model judgement.

- **Lessons can get approved test questions for an uplift comparison.**
  `localpilot lab tasks draft <lesson> --model <m>` has your configured model
  draft questions a model should get wrong without the lesson and right with it.
  `lab tasks show` prints them, and `lab tasks approve <lesson> --reviewer
  <name>` makes them final — a draft runs nothing. The pieces that run the
  lesson-off/on comparison through LocalBench, stage each arm's memory in a
  throwaway workspace, and accept only a result that provably belongs to the
  run are in place; the command that starts a run comes next, with its limits
  (ADR-0200).
- **Automatic bounded work.** Agent sessions and harness planning/execution use
  separate context-pressure and observed-reliability inputs. Unknown models start
  conservatively; file edits and reads are checked before dispatch, retained
  output is paged, and repository diffs are checked before completion/commit.
  New plans declare scope, oversized units return for revision, and constrained
  harness runs stop after a durable checkpoint. `[harness.granularity]` can only
  tighten bounds. Legacy documents remain readable; completed evidence is retained.

- **Guided harness lifecycle.** Bare `/harness` now routes intake, existing brief
  review, planning/replanning, completion and recovery through shared operations.
  `/harness-status`, `/harness-feature <description>` and `/harness-stop` complete
  the direct command family. Resume reviews execution settings and requires
  confirmation again if documents or settings change. Harness input stays in its
  captured conversation; stop cannot cancel unrelated work. Execution is refused
  in incognito. The runner's existing automatic-commit limitation remains disclosed.

- **Cross-platform tool dependency and Windows short paths.** The tools crate's
  store dependency remains available on all platforms. Scratch command targets
  accept literal embedded tildes in Windows short paths; leading shell home
  expansion remains gated.

- **Private session scratch and consistent path permissions.** Sessions own a
  unique temporary directory, report it to the model and shell children, and
  remove it on teardown. User-only `permissions.scratch_root` selects OS temp,
  a custom parent, or off. File and inspectable shell targets share path gates;
  secrets, readonly/lease/incognito restrictions and symlink escapes retain
  their protection. **Bypass compatibility change:** opaque scripts and dynamic
  targets now require interactive approval, an exact user structured-command
  grant, or explicit unrestricted authority. This is permission inspection,
  with the limits described in ADR-0196, rather than OS filesystem containment.

- **Reliable Windows tool command cleanup.** Cancellation, timeout and
  completion close a kernel-owned Job Object, terminating descendants even
  after their parent exits. Commands are contained before they begin running;
  a setup failure returns an error instead of running without containment.
  Background starts own the same job during grace and transfer it to the
  registry; stop, session close and registry drop retire their descendants.

- **Served context windows on every session path.** Interactive, headless,
  harness and server sessions share cached, bounded metadata discovery. Configured
  windows cap the served per-slot window; unavailable metadata preserves the
  configured/default budget. Doctor/models and mesh startup show the source.
  Set `discovery.context_probe = false` to disable context discovery.

- **Complete Linux workspace test coverage.** Every workspace package now has
  a named gating test step; an offline metadata guard catches future omissions.

- **Windows release compiler compatibility.** Windows archives use Rust 1.95.0
  so captured child processes work under the Codex restricted-token sandbox.
  A separate Windows CI job checks that compiler; the existing Rust 1.82 MSRV
  checks and non-Windows release compiler remain unchanged.

- **Mailbox protocol 1.2 artifacts and continuity.** Posts accept verified
  immutable artifact references. `mesh usage` records idempotent incremental
  reports, and the engine records its token usage; status and the cockpit show
  partial totals with unknown cost and quota disclosed. Explicit healthy-holder
  pre-authorization permits quota takeover while preserving independent review
  and the holder's pause. Recovery never returns authority automatically.
  `mesh memory` captures opted-in, source-linked, redacted advisory context into
  LocalMind using local deterministic extraction; candidates are never promoted
  automatically. See the command examples and boundaries in configuration docs.

- **`localpilot mesh evidence`: read-only evidence for a pair session.** A
  participant can find text in the shared tree (`locate`), pin lines of a
  file to a hash (`anchor`), check later whether those lines are still there,
  moved, ambiguous or gone (`verify`), and run a fixed set of Git reads
  (`diagnostics`). Each answer is a JSON packet naming the session, unit and
  tree state. It never writes, never follows a link, skips secret-looking
  names and the mailbox, and runs no build or test command. It is also the
  MCP tool `evidence`. A review finding may cite lines by an anchor, and the
  verdict shows how the anchor checked when it was posted (`anchor=ok`,
  `moved`, `ambiguous`, `stale` or `unknown`); `mesh run` lists anchors for
  the changed lines in its review brief. A finding without one is posted as
  a plain `file:line`, never marked checked.
- **A post that landed is never reported as failed.** Once `localpilot mesh`
  has appended a message, it waits up to 65 seconds for the session's state
  lock instead of 10. If anything after the append still fails, it exits `6`
  with `POSTED_INCOMPLETE msg_id=<id> cause=<cause>` on stderr: the message is
  posted and must not be posted again. It never reports such a post as
  "mailbox lock busy", which invited a duplicate. `mesh run` treats it as
  posted and carries on.
- **`localpilot mesh mcp --role <r>`: the pair mailbox as MCP tools.** A
  stdio MCP server for Claude Code or Codex with seven tools: `status`,
  `peek`, `ack`, `post`, `handoff`, `verdict` and `evidence`. The role is fixed when the server
  starts, so a client can only act as that participant. `verdict` writes the
  header from the findings and is refused unless it answers the owner's
  current review request with a manifest that still holds. No tool waits for
  mail.
- **`localpilot mesh wait`: a waiter that wakes on a post.** A host runs it in
  place of `pair.py watch`. It registers the role's delivery endpoint, prints
  exactly what `watch` prints when mail arrives, and retires the endpoint on
  the way out; if it cannot hold the endpoint it falls back to polling.
  `--nudge-only [--after sender:N]` reports new mail without reading it, for a
  notifier. `--exit-with-parent` stops it cleanly when its parent exits.
- **`localpilot mesh run --listen`: LocalPilot wakes when a peer posts.** The
  engine registers its own delivery endpoint (an owner-only named pipe on
  Windows, a socket in a private directory on Unix), keeps the token in
  memory only, checks every wake, records a receipt and acts at once. The
  60-second lease is renewed on its own schedule, is never taken back from
  another process, and is retired on a clean exit; the mailbox is still read
  every `--poll` seconds (30 by default when listening).
- **Windows named pipes admit only their own user.** The server's named pipe
  (and every later pipe endpoint) is created with a protected DACL whose only
  entry is the current user. Tokio's default also granted read access to
  Everyone and the anonymous account (LocalHub #192). The Win32 calls live in a
  new crate, `localpilot-winsec`, the one place unsafe code is allowed
  (ADR-0189).
- **`localpilot mesh` wakes listening recipients when it posts.** After any
  operation that appends a message, each addressed recipient with a live
  delivery endpoint (a named pipe or Unix socket) gets one wake-up, and the
  outcome goes to the sender's push log. The wake-ups of one post share a
  2-second limit and never change the operation's result; `mesh run` keeps at
  most one in flight per recipient and cancels any still pending at the
  limit. A malformed endpoint address is never dialled. `PAIR_NO_PUSH=1`
  turns it off.
- **`localpilot mesh run --own`: LocalPilot can own a unit of pair work.**
  When a unit is handed to it, it accepts, has the model implement the task
  under the session's write lease, builds and fingerprints the review
  request itself from everything that changed in the unit, answers `REVISE`
  findings in further rounds, and closes the unit only on every required
  reviewer's agreement. A reviewer now also checks changes committed during
  the unit, not only the uncommitted tree. Model turns print one trace line
  per tool call.
- **Agents can inspect local images during a vision task.** The new
  `read_image` tool opens PNG, JPEG, WebP and GIF files through the usual
  file-read permission gate and sends pixels to the active vision model.
  Re-reading a changed screenshot sees its current contents. Text-only models
  and unsupported or oversized files receive clear errors (LocalHub#199).
- **`doctor` says whether LocalPilot can pair here.** A new `mesh` section
  shows the mesh writer, the anchor tree, the active pair session, and
  whether `localpilot mesh run` can join it as `localpilot`, with the reason
  when it cannot. It only reads the mailbox.
- **Installed skills can be updated, and say when they are behind.**
  `localpilot skills update [NAME | --all] [-g]` (and `/skills update`)
  refreshes each owning source and replaces every changed package of a
  source together, or none of them. A crash midway is finished or undone by
  the next skills command that changes something. `skills list`, `skills
  show` and `doctor` now mark:
  - a managed install that is behind its refreshed source;
  - a managed install whose directory is gone;
  - a definition shadowed by another of the same name, for example a
    `~/.localpilot` copy hiding a newer `~/.agents` one.
  A source refresh keeps the old cache until the new commit is recorded
  (LocalHub#189).
- **`localpilot mesh run`: LocalPilot pairs on its own.** The participant
  engine joins a pair session, handles each delivered message in code, and
  asks a model only for a verdict or a reply. It checks a review request's
  fingerprint manifest before any model is involved. It validates the
  model's JSON answer and writes the verdict header itself. It escalates
  rather than post an invalid answer, and acknowledges a message only after
  answering it. The model runs `readonly` under the session's write lease,
  so it can never change the tree it reviews. The reviewing model is shown
  the session's task and judges the change against it, not only against
  the change's own tests.
- **A `readonly` permission profile and exact command grants.** `--permission
  readonly` (or `[permissions] profile = "readonly"`) reads as `default` and
  denies every write and every command above read-only, with no prompt that
  could approve one. `[[permissions.allow_commands]]` entries, each a
  `program` plus an `args_prefix`, admit a structured `run_shell` call whose
  program matches exactly and whose arguments start with the prefix, in
  `default`, `relaxed` and `readonly`, headless included. The untrusted-
  workspace and incognito floors still apply. Entries are read from the user
  config and the environment only; a project `.localpilot.toml` that sets
  them is refused. `localpilot doctor` lists the profile and the entries.
  Every `--permission` flag now rejects an unknown profile name (exit 2)
  instead of treating it as `default` (LocalHub#190).
- **`localpilot lab replay` checks a lesson against the project's own tests.**
  When a lesson came from a step whose ratified check failed and then passed,
  Replay runs that check on the step's parent and on its commit, each in a
  temporary worktree, and records whether the check really tells the two apart.
  It is off unless the project's committed `.localpilot.toml` sets
  `[lab] replay = true`. Every run shows exactly what will run and waits for a
  confirmation. Worktrees are removed afterwards, including after a cancel.
  `localpilot lab list` shows each lesson's lab results. Quality-gate checks that
  time out are now stopped together with everything they started (ADR-0187).
- **A lesson built from a run's own fail → change → pass is now checked at
  once.** When a finished run's lesson rests on an attempt that failed, a
  change, and the same attempt passing, the completion step replays that
  trajectory against virtual tools — no shell, no project commands, no model —
  and puts the result on the lesson in review. `Valid` means the test built for
  the lesson holds together: without the change the attempt still fails, with
  it the attempt passes, and the recorded outcome it relies on is unchanged.
  `Invalid` names what is wrong with it. It does not say the lesson helps
  (ADR-0186).
- **Each lesson from a finished run now says whether and how it can be tested.**
  After a lesson reaches review, it is classified: a preference, someone's
  intent, an unsafe action, or style no ratified check can verify is marked not
  testable, with the reason shown in review. Otherwise a test is built only from
  what the run itself recorded or the project's own ratified checks — never from
  the lesson's wording — and kept frozen under `.localpilot/lab/assignments/`.
  Ratified quality-gate runs are now recorded in the step's event log, so a
  check that failed and then passed is part of the run's record. Nothing is
  executed yet (ADR-0185).
- **A finished harness run now earns its lessons instead of listing them.** The
  completion retrospective used to turn every lesson the model suggested into a
  `LESSONS.md` entry and a review item. Lessons now come from a hindsight
  analysis over the facts of the run: the same model drafts what happened and
  why, citing the recorded facts, and a lesson reaches review only if it holds up
  — a failure that happened once and went away on its own, a proposal to "try
  again", or one to "check the environment first" is not a lesson. The
  retrospective still reports unmet acceptance criteria. When the analysis cannot
  run, a review-only record keeps the facts for a person to look at; to see
  abstentions in review too, set `[review] record_abstentions = true` in
  `.localmind.toml` (ADR-0184).

- **LocalPilot can pair with Claude Code and Codex.** `localpilot mesh` takes
  part in a session of the c0degeek `pair-programming` skill: it joins, reads
  and acknowledges mail, posts (including directed replies, forwards and
  escalations in three-way sessions), reports health, hands work over, closes a
  unit on its reviewers' agreement, and registers a delivery endpoint. It works
  on the skill's own file mailbox under the same locks, so there is one mailbox
  whichever tool writes. That includes sessions without version control,
  owned through a content digest of the tree (`.pairignore` respected, links
  recorded and never followed, an unreadable file an error rather than a
  guess), and sessions with companion repositories, whose write scopes
  `guard-write --path` enforces and whose state a handoff pins. It passes every
  mandatory fixture of the protocol's conformance suite for the participant
  profile, and its tree scan matches the reference's on shared boundary cases.
  A test runs the suite on every build, along with a soak in which LocalPilot
  and the skill's own `pair.py` write one live mailbox at the same time. If
  LocalPilot's writer ever misbehaves, `[mesh] writer = "delegate"` hands
  every operation to `pair.py` instead (`delegate_command`, a list of
  arguments), with no fallback to the native writer.

- **Editing a file no longer destroys a neighbour named like its temp.** The
  edit tools and the store staged every write in a fixed `<file>.tmp` beside
  the target, so editing `foo` overwrote and then deleted a real `foo.tmp` in
  the workspace. Writes now go through one shared primitive: an exclusively
  created, uniquely named temporary file that is flushed to disk before the
  rename, with the rename retried on a Windows sharing violation. Two writers
  of one path no longer share a temporary file. Session logs are appended
  without a flush per record, as before; only the pair-programming mailbox
  journal, which other processes read, forces each record to disk.

- **A finished harness run's lessons now show what happened during it.** A
  completion-retrospective lesson used to reach review with nothing behind it
  but the words "harness completion retrospective". It now carries the facts of
  the run — the task, each step and its commit, every tool call and whether it
  failed, verifier verdicts, and corrections such as an abandoned attempt or a
  driver steering the session — each pointing back to where it was recorded,
  with secrets redacted. What the run could not record is listed separately and
  never presented as something that happened. To make that possible, a completed
  step in `PROGRESS.md` now lists the sessions that worked it on a `sessions:`
  line. Nothing reaches accepted memory without review (ADR-0183).

- **`localx status` says what each binary was installed from.** Three of the
  five tools stamp their crate version and nothing else, so a development build
  and the published release of the same version printed the same four
  characters. Each install now records its origin and the row reads
  `5.0.0 (development build from D:\src\LocalX)`. Advisory — a tool with no
  record prints exactly as before.

- **The stack now installs into one directory, whatever channel you use.**
  Released binaries went to the managed directory, source builds went to cargo's
  bin directory, and on a developer machine cargo's is first on `PATH` — so
  `localx update` could install five verified binaries, report success for each,
  and leave the shell running the old ones. Only the tool doing the updating had
  its stale copy refreshed. Every channel now stages its build and publishes it
  into the managed directory, so a stack binary anywhere else is a leftover
  (ADR-0180).

- **`localx dev use <workspace>` builds the stack from your own checkouts.**
  Pin a directory holding the LocalX repositories side by side and `localx
  update` rebuilds every tool from those working trees — uncommitted work
  included — instead of downloading a release. `localx dev off` leaves the mode,
  `localx dev status` says what is pinned, and `localx update --release` is a
  one-off escape hatch. Builds reuse each repository's own `target/` directory,
  so a rebuild is incremental. `--prerelease` still means each repository's
  latest pushed `main`; `localpilot update --all` follows the same pin.

- **`localx doctor` finds what is wrong with an install, and `--fix` removes
  it.** Stack binaries outside the managed directory (naming the one `PATH`
  actually resolves), install residue (`.displaced`, `.incoming`, `.old`, dated
  pre-install backups), and — in development mode — cached release builds
  nothing can select any more. `--fix` deletes them and asks cargo to forget the
  ones it installed; it never deletes the executable running the command.
  `localx status` gains a channel line and one pointer here when the install is
  not clean.

- **The PATH advice printed after an install no longer tells you to corrupt your
  PATH.** `localx install` and the installer both printed `setx PATH
  "$env:PATH;<bin>"`. `$env:PATH` is the machine and user values already merged,
  so that command copies every machine entry into the user variable, and `setx`
  silently truncates what it writes at 1024 characters. They now print an append
  to the user variable alone, plus the assignment that updates the terminal you
  are already in, which a persisted change never reaches.


- **The Windows one-line installer works again.** Piping `install/install.ps1`
  into `iex` failed right after the checksum step with *Cannot convert value
  "System.IO.FileInfo" to type "System.Management.Automation.SwitchParameter"*,
  leaving nothing installed. PowerShell variable names are case-insensitive, so
  the local `$binary` holding the unpacked executable was the `[switch]$Binary`
  parameter, and assigning a file to it threw. The same collision silently
  discarded an explicit `-Target` in binary mode. Both locals are renamed, and a
  new CI job (`install/lint-install-script.ps1`) parses the installer and rejects
  any assignment to a switch parameter, which nothing previously checked.

- **A source excerpt is no longer a review candidate you can only reject**
  (ADR-0181, amending ADR-0153). `e` on the LocalMind tab's Review section
  writes the standalone lesson that a `/research` excerpt needs before it can be
  accepted or promoted, through the same permission seam as the other verdicts;
  the editor opens over the row and stays available inside the evidence reader,
  refuses a blank lesson before it becomes a write, and leaves the approval
  prompt free of the lesson text. Refusals now name the rule that actually
  fired — accepting an excerpt said "only a pending candidate can be accepted;
  this one is Pending", a reason the row satisfied — and say what a standalone
  lesson is and which key writes one. The pane states what it withholds without
  a keypress: the Review section shows the selected candidate's id and why its
  verbs are held back, and the `edit required` marker now leads the row instead
  of being truncated away behind a several-hundred-character excerpt. "Still an
  excerpt" means the flag **and** no replacement, exactly as the store decides
  it, so the pane no longer refuses a candidate LocalMind would have written
  (LocalHub#154).

- **The LocalMind tab's Review section shows the evidence it carries, and shows
  it once.** The stored candidate text arrives with the `Evidence:` header and
  fence the Markdown report renders, and the pane prefixed a second label onto
  it in a one-row strip — so the only visible payload was the word twice. The
  envelope is stripped, the preview shows the first line of actual source with
  a count of what is left, and the label now names the field it came from
  (`Evidence:` / `Replacement:` / `Note:`) instead of presenting a reviewer's
  own note as source. A candidate carrying nothing says so. **`v` opens the
  full source over the row list**, scrolls with the arrows and Page Up/Page
  Down, reports its position, copies with Ctrl+C, and closes with `v` or Esc —
  which now peels the reader before leaving the tab. The reader is read-only:
  `a`/`r`/`p` inside it are refused with a reason rather than deciding on a row
  the operator cannot see. ADR-0090's `[stale: …]` and
  `[full source unavailable: …]` markers reach the screen (LocalHub#153).

- **A plan can now be read before it becomes the project's, and it says what
  it is for.** `/harness-plan` turns the approved brief into a draft you can
  discuss, revise and reject, and approving is what writes `PROGRESS.md` —
  atomically, bound to the brief it was reviewed against rather than to whatever
  the brief says by then. A current saved plan opens for review; stale or unbound
  plans require explicit replanning. Approval refuses source changes during review
  and completion evidence invented by the draft.

  Steps now say what they are for. A step may carry `covers` (which acceptance
  criteria it satisfies), `verify` (the smallest check that shows it works, or a
  stated reason none applies) and `depends` (what must come first). A plan
  written before this format states none of them, is still executed and still
  preserves its recorded fields; the three are required for future steps being
  approved now. Historical verification stays unknown when it was not recorded.
  The review shows every acceptance criterion beside the step that
  owns it, or `no step` where nothing does, and approval is refused — with every
  problem named at once — when a criterion has no owner, a step claims one the
  brief does not have, or a dependency points forward.

  Before any of that, the review says what resuming will actually do: the next
  step, the live permission profile, whether each step is committed
  automatically, the attempts per step, and the quality-gate checks loaded by the
  runner — and that approving the plan changes none of it. The review also says
  when `auto_commit = false` is configured but the runner still commits successful
  steps; changing that existing behavior is separate from plan approval.

  **`/harness-replan` replaces a plan without rewriting what already happened.**
  It says why the plan is being replaced and how much finished work carries
  across before it runs, and gives the model the current brief and the finished
  steps verbatim — never the unfinished ones, which were written for a brief that
  has since moved. A completed step keeps its number, its wording, its commit,
  its attempt count, its ordered session IDs and the check that verified it; new work is numbered after
  it, and a gap left by dropped work stays a gap. A draft may narrow what
  finished work covers but never widen it: crediting a commit with a criterion it
  was never checked against is refused, and so is anything else reconciliation
  cannot settle — the conflict is named, the draft is held for you to revise, and
  nothing is written. The same protection applies to an ordinary revision of a
  saved plan, not just to a replan.

- **A brief can now be read before it becomes the project's.** `/harness-intake`
  turns an idea into a draft you can discuss, revise and reject, and
  `/harness-brief approve` is what writes `brief.md` — atomically, exactly as
  reviewed. Previously the only intake path generated a brief and wrote it in the
  same step, so the first sight of it was already the source of truth. The
  guidance gate, its questions, the delegation contract and the
  `.localpilot/intake.jsonl` record are the shipped ones, reused rather than
  reimplemented.

  The session shows work as running for as long as a draft or revision is being
  generated, and goes idle when it is on screen — the same whether the message
  was typed at the prompt or passed to `/harness-intake` directly.

  A provider error, an unusable reply, or Ctrl+C keeps the conversation alive
  with your idea, answers and draft intact, and the next message retries the
  attempt — empty to repeat it, anything else to change its input. Only a
  decision ends a conversation: approving, rejecting, `no-change`, cancelling,
  `/agent`, a session change, or starting another one. Unapproved drafts are
  never persisted, so a restart resumes from `brief.md` or from nothing.

  Approving is classified as writing the project, so an incognito session
  refuses it rather than quietly saving two files. However a conversation ends —
  approved, saved but unrecorded, or left unchanged — it reports where the
  project now stands using the same lifecycle gate `harness status` uses, so a
  plan that just went stale, or one that is finished, says so instead of nothing.

- **Every submitted prompt now records who it belongs to when it is queued.**
  A prompt captured while a brief conversation is live belongs to that exact
  conversation and can never drain into an ordinary model turn — including after
  the conversation has ended, where it is closed with the real reason instead.
  A prompt typed before a conversation started is never claimed by it.

- **A harness plan now records the brief revision it was built from, and will not
  run against a brief that has moved.** `PROGRESS.md` gains a `Brief:` header
  holding `sha256-v1:<64 hex>`, a digest of the parsed `brief.md` under a frozen,
  versioned canonicalisation; `harness plan` writes it, and
  `harness feature` moves it when it changes both documents together. Editing the
  brief makes the plan *stale* and blocks `harness resume` and `harness
  wait-resume` until it is replanned — completed steps, their commits, and their
  attempt counts are never touched. The digest is over the parsed document, so
  converting a file between LF and CRLF, or padding whitespace around a field or
  a list item, is not a requirements change. Re-wrapping a multi-line summary
  *is*: the parser preserves those line breaks, so they reach the digest. A binding written
  by a different LocalPilot version is reported as unsupported rather than stale,
  so a future canonicalisation cannot make today's plans look superseded.

  A plan written before this existed has no binding and is *unbound*: whether it
  still matches its brief is unknown, so it does not run until the new
  `localpilot harness adopt` records that it does. `harness feature` refuses an
  unadopted plan for the same reason and names the command to run.

- **`harness status` says which lifecycle state a project is in.** A missing
  `brief.md`, an unreadable one, a malformed one, a missing plan, a malformed
  plan, an unbound plan, a stale plan, a current plan, and a completed plan are
  now eleven distinct answers, including a binding this build cannot interpret.
  Previously a missing *or* invalid `PROGRESS.md` both
  rendered as `0/0 steps`, so a corrupted plan was indistinguishable from a
  project that had none. A running harness operation or a recorded quota-paused
  run is reported alongside.

- **`harness feature` acts on one inspected snapshot and states what a failed
  write leaves behind.** It updates both documents and moves the binding to the
  brief it just wrote. The two writes are not atomic: the plan is written first,
  so an interrupted run leaves a plan bound to a revision no brief matches —
  read as *stale* and refused — rather than a plan that claims to be current.

- **A step that corrupts `PROGRESS.md` now stops the run instead of being
  reported as success.** The resume loop read the plan through a silent
  fallible-to-`None` path, so an unparseable plan produced `all steps complete`.

## v5.0.0 - 2026-08-30

- Began a new public Git history under PolyForm Noncommercial 1.0.0. Versions
  through v4.0.0 remain available to existing recipients under their original
  MIT grants; commercial use of v5+ requires a separate written license.

## v4.0.0 - 2026-08-29

Coordinated LocalX release.

- **LocalPilot and LocalMind now share one exact embedding-server lease
  contract** (ADR-0176). Ownership is bound to the normalized configured
  endpoint and LocalBox's live server PID under a machine-global lock; legacy
  markers migrate only after that runtime state matches. The process-lifetime
  RAII guard covers errors and cancellation, user-started listeners remain
  untouched, stale client leases are pruned, and a detached LocalPilot-owned
  reaper waits when a standalone LocalMind client outlives the session so the
  final lease still stops only LocalPilot's server.

- **Skill catalogs now have visible entry boundaries without sacrificing the
  descriptions used to choose an install.** `skills available` and the relevant
  matches in `skills research` put identity and full description on separate
  lines and leave a blank line between entries. Terminal output reinforces names
  and install state with the configured semantic palette; pipes, `/skills`
  transcripts, and `NO_COLOR` remain escape-free and fully legible (LocalHub#150).

- **Retired recovery diagnostic kinds remain readable without obsolete loop
  detectors.** Historic `tool_call_loop` and `repeated_transient_error` records
  load through an `unknown` kind fallback while preserving attempts, health,
  and actions. The active repeated-error, no-progress, and stream guards are
  unchanged (LocalHub#137).

- **Swarm member failures use the existing `departed` lifecycle status.** The
  unused `mark_failed` API and `Failed` status have been removed. Historic
  snapshots with `state: "failed"` still load as departed members, including
  backup recovery; new snapshots write `departed` (LocalHub#136).

- **The inert `learning` Cargo feature has been removed.** LocalMind-backed
  learning remains part of the default binary; source installs, CI, nightly,
  and release builds no longer pass a no-op feature. Source-build commands that
  still name `--features tui,learning` must use `--features tui` instead
  (LocalHub#134).

- **Normal sessions now persist the provider metadata promised by the store and
  incognito contract.** Session open and provider switching cache a versioned,
  redacted snapshot of the provider's typed declaration under
  `.localpilot/providers/`, reusing an unchanged snapshot on the next run.
  Incognito sessions use the same path in memory and leave no provider file on
  disk (ADR-0160; LocalHub#115).

- **Folder-ingest previews and model-call budgets are now truthful.** A preview
  estimates the configured primary chunk embedding calls instead of serializing
  a permanent zero. `[ingest] max_model_calls = 0` now explicitly means
  unlimited; a nonzero value stops before call `limit + 1`, reports the used
  budget, and leaves the incomplete path retryable. Capped runs keep Markdown
  available in the LocalMind Docs index without letting that secondary embedding
  pass escape the cap (LocalHub#114).

- **A full context window is no longer misreported as an output cap.** Provider
  prompt usage now calibrates the bytes/4 estimate used by automatic compaction,
  adds a 5% content-mix cushion, and corrects the host's context gauge to the
  reported count. A length stop whose prompt plus output fills the declared
  window while output is far below its cap reports the actual numbers, compacts,
  and retries once without appending the chunked-write steer. If history is
  already minimal it stops honestly and suggests a new session or split task;
  genuine output-cap stops keep their existing smaller-write guidance
  (ADR-0161; LocalHub#83).

- **The LocalMind Graph panel now has a real, cancellable reindex action.** Its
  empty state no longer points at the nonexistent `localpilot learning graph
  reindex` command. Press `r` on Graph to run a permission-gated manual index in
  bounded background batches; progress and cancellation report exact remaining
  work, and the open panel refreshes in place. Missing-store, learning-disabled,
  and incognito sessions remain non-writing (ADR-0174).

- **Memory retrieval no longer loses the answer to the question's own phrasing.**
  Measured against a frozen human-labelled judgment set: **lexical recall 0.00 →
  0.75**, cross-cutting 0.13 → 0.30, paraphrase 0.74 → 0.80, with no class
  regressing.

  Two defects were masking each other, and neither alone was sufficient. The two
  memory stores were merged **by store** rather than by relevance — every global
  hit appended after every project hit — so with the caller capping at five, a
  global memory was unreachable whenever five project memories matched at all.
  And the term-coverage gate counted query terms equally, so a question's
  scaffolding (*know*, *about*) outvoted its subject (`process_dir`).

  Stores now merge by relevance, normalised per store because bm25 is not
  comparable across two indexes, with project precedence kept where it means
  something — a project memory still wins a duplicate. The gate now admits a body
  containing the query's **rarest** term regardless of count: that term carries
  the question's specificity, and rank still decides afterwards. Coverage also
  counts tokens rather than substrings, so `changed` is no longer credited for
  appearing inside *unchanged*.

  A stopword list was rejected: `use`, `type`, `match` and `test` are ordinary
  English and load-bearing in a technical corpus.

- **Memory injection is measured, and it works — bounded by retrieval quality**
  (ADR-0167). On 18 knowledge-dependent, exactly-gradeable tasks against a local
  model, injecting retrieved memory raised task success from **0.056 to 0.556**.

  The attribution is the finding rather than the headline. Where retrieval
  delivered a memory containing the answer, injection lifted success from **0.083
  to 0.833**; where it did not, injection changed **nothing at all**. The overall
  gain is carried entirely by the tasks retrieval got right, so **retrieval
  quality is the binding constraint on memory's whole value** — which makes the
  measured lexical recall of 0.00 expensive rather than academic.

  Narrow by construction: one store, one machine, one model, single-turn factual
  recall. A prior A/B on multi-step tool discipline saw injected context *lengthen*
  trajectories, a cost this task shape cannot observe.

- **Memory retrieval is measured against a frozen, human-labelled judgment set.**
  The scoring surface is judged-set aware: an id the retriever returns that nobody
  judged is `UNJUDGED` rather than wrong, precision is reported as bounds with
  judgment coverage beside it, and a judgment set is addressed by the SHA-256 of
  its qrels file so a set that changed under a measurement is detectable rather
  than assumed.

  `context_hits` is now exported — it was the only unexported half of a pair whose
  result type (`SearchHit`) was already public, and it is the function a
  measurement has to target because it is what decides what the model receives.

- **`localpilot learning keep <ID>...` — the reviewer's "no, this one is fine".**
  `freshness --apply` flags memory for review; until now nothing shipped could
  lift a flag. That was not merely a missing convenience: a flagged memory is
  **excluded from the queryless context primer**, so a false positive silently
  stopped being offered as background context, permanently, with keyword search
  unaffected the whole time.

  Ids that were not flagged are **reported, not counted as success** — an id that
  does not exist or was never flagged looks exactly like a win if it is only
  tallied.

  Found while judging a real freshness run: of 76 flags, a reviewer agreed with 7.
  Sixty-nine memories had dropped out of the primer, including much of a curated
  knowledge seed, and there was no supported way to put them back.

- **Lexical and dense span retrieval are compared with numbers, offline.** The
  dense arm reads precomputed vectors from a committed fixture, so the comparison
  needs no model server and cannot drift between runs — a comparison that depends
  on a live endpoint is one that silently stops happening. It is **evaluation
  scaffolding, not a shipped retriever**.

  On the frozen query set, the two are complementary rather than competing.
  Lexical answers exact identifiers at rank one and correctly returns nothing for
  queries with no answer. Dense answers paraphrase queries that lexical scores
  **zero** on, and lifts cross-session recall from 0.67 to 1.00 — but returns a
  full result set for every query, including the ones whose right answer is
  nothing.

  That last point is measured rather than assumed to be fatal: the worst
  similarity among answerable queries (0.59) sits clear of the best among
  unanswerable ones (0.48), so a similarity floor is viable on this corpus. What
  the floor should be is not answered here — calibrating a threshold on eight
  queries would be overfitting, and saying so is the finding.

- **Session-span search no longer matches on stopwords, and there is now a
  retrieval-quality measurement that says whether it returns the right spans.**

  Everything measured before this was coverage — span counts, index size, build
  time. None of it said whether a query returns what it should. The measurement
  reports recall, precision and MRR per query class, and it found a defect in the
  shipped path immediately: query terms were not filtered, so `"the"` alone
  matched most of a corpus and a paraphrase query scored **perfect recall while
  matching only on `one`, `the` and `of`**. The metric was reporting success for
  retrieval that was doing nothing.

  With common terms filtered, redaction-affected precision goes from 0.20 to
  1.00, lexical results are unchanged, and paraphrase recall reads its true value
  of **0.00** — which is what a keyword index does with words the span does not
  contain. That number is now pinned as the baseline any future dense retriever
  has to beat.

  Reports carry metrics and locators, never span text: evaluation artefacts are
  corpus-derived, and a report that quotes what it found is a transcript excerpt
  wearing the name of a test result.

- **The session span index has a published lifecycle contract.** Every
  transition — a session arriving, growing, forking, being deleted, a transcript
  rewritten or re-redacted, a chunking-contract change, an interrupted build,
  concurrent indexers — has a defined behaviour, an idempotent recovery, and
  telemetry that makes it visible. See `docs/localmind-integration.md`.

  Three properties are load-bearing. The index **never retains what its
  transcript no longer contains**, so re-redacting or rewriting a transcript
  removes the superseded spans rather than orphaning them. Indexing is
  **single-writer**, enforced rather than assumed, so two indexers converge
  instead of double-inserting. And the index is **rebuildable to identical
  locators**, not merely to an equal count — chunking is deterministic, so
  throwing the index away and rebuilding it does not rot locators anyone stored.

  **Nothing ages out:** there is no time-based expiry for sessions or spans.

- **Session transcript spans participate in `knowledge_search`, and resolve
  through `knowledge_fetch`.** A search now reaches every past session rather
  than the newest session's summary, and each span carries a locator that
  `knowledge_fetch` resolves back to its text.

  Spans are labelled **`session transcript`**, never presented as project facts —
  they are what was said and done, unreviewed. They carry **no budget reserve**:
  a guaranteed share is a claim that a source earns its space, and nothing has
  measured whether these do, so they compete in the shared pool where any
  stronger candidate outranks them.

  A locator carries its chunking-contract version and is checked against the
  content hash recorded at indexing. A locator from an older contract, into a
  deleted session, or into a transcript edited since indexing is reported as
  unresolvable **with the reason** rather than answered with different text — a
  wrong answer wearing a correct-looking id is worse than no answer.

- **Session transcripts are indexed for search across every session.** A
  contentless FTS5 index at `.localmind/sessions/spans.sqlite` holds locators for
  transcript spans — never their text — so a query reaches the whole session
  history rather than the newest session's summary. On a real 294 MiB store it
  builds in ~7 s, occupies 0.17x the source bytes, answers in single-digit
  milliseconds, and re-indexing an unchanged corpus is a no-op. Deleting a
  session removes its spans: the index never outlives its source.

  A locator carries the chunking-contract version, so one issued under an older
  contract resolves to nothing rather than to whatever now occupies that ordinal.
  The index refuses to open a store written by a newer build, and refuses to be
  created outside the project it derives from.

  **Library-only for now, deliberately** — the search and fetch tools that expose
  it are the next change.

- **Session transcripts can be read into retrievable spans.** A transcript
  reader (`localpilot-localmind::read_transcript`) understands the three record
  schemas that occur in a real session store — Claude Code JSONL, Codex JSONL,
  and LocalPilot's line-oriented rendering — and splits records into bounded,
  non-overlapping, kind-labelled spans under a versioned contract
  (`SPAN_CHUNKING_VERSION`). What it cannot use is reported by *reason*:
  corruption, an unknown record type, and a deliberate exclusion are counted
  separately, because one combined "skipped" number is how a reader that ignores
  a quarter of a corpus still looks healthy.

  **Library-only for now, deliberately.** Nothing calls it outside its tests yet;
  the index that consumes it is the next change. Disclosed here rather than left
  for a reader to infer a caller that does not exist.

- **LocalMind's `local_only` now constrains inference egress, not only storage
  scope** (ADR-0164). A configuration reading `local_only = true` previously
  accepted an inference or embedding endpoint on any reachable host and sent
  prompt, document and memory text there. Endpoints are now restricted to
  literal loopback destinations, checked **at the request** rather than only at
  configuration load. **Breaking, deliberately:** inference pointed at another
  machine is refused, with an error naming the host; such a configuration was
  already outside what `local_only` claimed, and it was silent about it. No name
  resolution is performed, so a hostname that would resolve to loopback is
  refused too.

- **Memory relevance now scans memory vectors, not everything.** The injection
  relevance gate took a nearest-neighbour window across the whole `vector_index`
  and filtered for memories afterwards, but the index also holds ingested
  documentation chunks and a real store is lopsided toward them. The window was
  spent before the filter ran. Measured live against realistic prompts on a store
  with 8,079 doc and 200 memory vectors, a 64-wide shared window kept a median of
  1.5 memory candidates and none at all for a quarter of prompts; kind-scoped, the
  same prompts get the full window. Keyword search remains the candidate floor and
  a project without an embedding endpoint is byte-identical (ADR-0163).
- **The embedding server now runs only while LocalPilot does.** A session-bearing
  command starts it when the project configured an embedding endpoint, and
  session end stops it. Nothing starts at boot and no OS service is installed —
  a 640 MB model server appearing at login is not something a local-first tool
  should put on a machine, and it should not keep using one when nothing needs
  it. LocalPilot stops only a server **it** started: one you brought up with
  `localbox embed-serve` survives a run ending. Concurrent runs hold leases so
  the last one out stops it, and a crashed run's lease is pruned rather than
  pinning the server up.
- **Pinned end to end: a dead embedding endpoint degrades retrieval, never fails
  it.** The diagnosed scan, the cosine gate and the fused ordering each tolerate
  the failure individually; nothing asserted the whole chain did. A regression in
  any one of them now surfaces as a test failure rather than as a quiet
  degradation, which is the shape the original outage took.
- **An ingest chunk embedded under a different model is now re-embedded.** The
  skip compared only the content fingerprint, so a model change left chunks
  carrying vectors from a model the search side no longer uses — the text was
  unchanged, so the skip fired. Re-running ingest is the repair path for the
  chunk store, and it now actually repairs this case.
- **The memory relevance path no longer swallows why it found nothing.** It used
  to collapse an unconfigured endpoint, a dead endpoint, an unembedded index and
  an index embedded under a different model into a single silent `None`.
  Retrieval still degrades to keyword in every one of those cases — that contract
  is unchanged — but the state is now nameable, and `localmind status` reports it.
- **`[retrieval] rerank_window` governs again.** It was read and discarded, so the
  whole candidate list was reordered. It now bounds movement as documented: fusion
  scores every candidate, only the leading `rerank_window` hits may be permuted,
  and the tail keeps its keyword order (ADR-0163).

- **An older copy earlier on `PATH` is now reported instead of silently winning.**
  Anyone who installed from source before the one-command installer existed has a
  `cargo install` binary in `~/.cargo/bin`, which is usually ahead of the managed
  directory on `PATH`. The installer wrote a correct binary, reported success, and
  the old one kept running — nothing looked wrong except the version. The install
  report now names every train tool that resolves from an earlier entry, the exact
  path that wins, and the two ways out (reorder `PATH`, or remove the old copies;
  `cargo uninstall` is named only when the path really is cargo's). Being on
  `PATH` was never the same as winning it, and the old notice only checked the
  former. Release channel only — a `--prerelease` install builds with
  `cargo install`, so a copy in cargo's bin directory is the install itself.

- **Optional PowerShell `llm*` shortcuts now ship with `localx`.** Install them
  alongside the stack with `localx install --powershell-shortcuts`, or later
  with `localx install powershell-shortcuts`. The installer follows Chris Titus
  Tech's separate `profile.ps1` customization convention, creates an all-hosts
  user profile only when none exists, and leaves every other custom profile
  untouched while printing the exact load line to add. The compatibility set
  includes the restored `llm-add` model-registration shortcut.

## v3.3.2 - 2026-08-20

Coordinated LocalX release.

- **Fixed self-updates from the prerelease channel.** A tagless `localx`
  source build now keeps recognizing itself even when its version stamp is not
  SemVer, so it takes the safe staging-and-replace path instead of trying to
  overwrite the running executable. The installers use the same staged
  replacement with rollback, and tagless builds now carry a parseable
  `<crate-version>-g<sha>` stamp as defense in depth (ADR-0162, LocalHub#79).

## v3.3.1 - 2026-08-20

Coordinated LocalX release.

- **Automatic compaction now sends the model its real digest and budgets for the
  reply.** When context is trimmed mid-run, the conversation receives the
  finalized semantic digest (goal, decisions, per-file operations, command
  outcomes), shrunk to fit and ordered by recency — not the four-bullet
  placeholder it used to get, which left the rich digest in the event log only.
  The session budget now reserves the provider's real output cap (its
  `max_tokens`, or the adapter default) instead of a flat 4,096, so a history the
  local estimate believed fit is no longer rejected by the provider and pushed
  into the destructive overflow path; a pasted image is charged its real token
  cost rather than zero; and an automatic or overflow compaction posts a
  host-visible notice, so a dropping context gauge is explained rather than
  mysterious (ADR-0161, LocalHub#78).

## v3.3.0 - 2026-08-19

Coordinated LocalX release.

## v3.2.0 - 2026-08-18

Coordinated LocalX release.

- **Incognito sessions (`localpilot chat --incognito`, `/incognito`).** An
  incognito session persists nothing of its own — its store is in-memory, prompt
  history is off, and it runs no closeout, knowledge index, or code-graph
  reindex — and every file it creates is gated behind an explicit approval
  (headless denies), a floor that survives a `/bypass`. Persistent slash
  commands (research, ingest, context build, LocalBox adopt/serve, the
  self-improvement loop, skill installs, and LocalMind review decisions) are
  refused, naming what they would have written. A persistent footer indicator
  and empty-composer hint show the live state, and each file-creation approval
  repeats the durability boundary. When the session ends —
  `/incognito off` or exit — it reports every file it created: workspace files
  (a full snapshot diff with no ignore filtering, so `target/` counts; `.git/`
  collapsed to a count), files a tool wrote outside the workspace, and the
  shell/background command attempts presented to the permission gate verbatim,
  with the stated limit that files those created outside the workspace are not
  tracked (ADR-0160).

- **`localx` can update itself.** On Windows, `localx install --prerelease` /
  `localx update --prerelease` ended with `Access is denied (os error 5)` on the
  last step — cargo's final move onto the running `localx.exe` — and the advice
  to re-run or elevate could never work. The running tool is now built into a
  staging directory and swapped in with the same rename-then-copy the release
  channel uses; a refused swap keeps the build and says to copy it over after
  exit. On the release channel a source-bootstrapped `localx` earlier on `PATH`
  is refreshed too, so the command the shell resolves is the version just
  installed, and `localx status` reports the running version and flags a
  shadowing copy. `localpilot update --source` takes the same self route
  (ADR-0159).

- **A tool call cut off by the provider's output cap is reported as what it is
  and retried in pieces.** On the Anthropic wire protocol (including local
  servers that speak it) a `write_file` payload truncated at `max_tokens`
  surfaced as `stream decode error: tool input: EOF while parsing a string at
  line 1 column 41806`, and the chunked-write recovery built for oversized
  writes could never fire on that adapter. The decoder now waits for the stop
  reason before judging an unparseable tool block: a `max_tokens` truncation is
  discarded (never half-applied) and named on the output-limit warning with its
  byte count; a complete-but-invalid payload surfaces as the typed
  malformed-arguments error that steers the model to write in smaller pieces.
  Both decoders report every truncated call, and when one is a file write the
  turn retries once with the chunked-write instruction instead of stopping —
  without moving the recovery ladder. The stop message now says the output cap
  is shared by prose and tool arguments (ADR-0158).

- **A long multi-line paste on Windows stays one prompt.** The legacy
  key-record paste fallback judged the first Enter of a run by how fast the
  terminal loop had *processed* the preceding characters, so any first line
  longer than a few dozen characters was submitted on its own and each later
  paragraph became a separate steer. Classification now uses only the input
  queue and the continuation window, and flushing staged text no longer ends
  the burst, so chunked pastes are classified once (ADR-0157). A bunched typed
  line still submits on its Enter.

- **Intermediate progress no longer competes with the final answer.** Assistant
  prose keeps the filled `●` answer cue unless a later tool start proves that
  exact stable segment was intermediate; then it switches in place to a quieter
  hollow `○` progress cue. The final post-tool answer remains filled. Screen
  readers announce `Progress update:`, while no-color, search, copy, export,
  wrapping, and viewport anchors retain their existing source text and geometry.

- **Successful tool runs can collapse without changing the transcript.** The
  opt-in `[terminal] group_successful_tools = true` preference summarizes three
  or more consecutive successful tools behind one expandable row with count,
  known aggregate duration, retained-detail, and terminal-truncation disclosure.
  F7/F8, Enter, Escape, prefix clicks, search, anchors, no-color, and
  screen-reader modes use the same interaction model as individual tools.
  Copying across a collapsed group inserts a counted omission marker, while
  persistence and exit/export output keep every original tool. The default is
  off.

- **Failed tools surface the useful diagnostic tail without flooding chat.** A
  collapsed failure keeps two leading command/context rows plus the six newest
  retained wrapped rows. An ellipsis gutter, screen-reader sentence, and
  width-specific disclosure count identify the skipped middle; a selection
  crossing that jump copies an explicit omission marker rather than silently
  joining noncontiguous output. Expansion restores the complete retained item.
  Running, successful, and cancelled previews keep their four-row ceiling.

- **Tool rows now have one keyboard-and-pointer focus model.** F7/F8 move a
  stable focus through tool activity, Enter expands or collapses the focused
  row, Escape returns to the composer, and clicking the disclosure prefix uses
  the same geometry and viewport-anchor path. Expansion keeps the headline on
  its screen row except for one deterministic bottom clamp. The new
  `[terminal] density` preference defaults to `compact`, preserving the current
  layout; `comfortable` adds breathing room only between adjacent tool rows,
  while the separator before assistant or reasoning text remains in both.

- **Tool results disclose what is hidden.** Expandable full-screen tool rows now
  show a chevron and the number of collapsed visual rows, distinguish that
  temporary omission from a permanently bounded terminal view, and align
  completion metadata when a wide terminal can do so without wrapping. Narrow,
  no-color, colorblind, screen-reader, search, selection, and copy behavior keep
  the same retained timeline authority.

## v3.1.0 - 2026-08-11

Coordinated LocalX release.

- **`localx`, one command for the whole stack.** A new umbrella binary installs
  and updates the entire stack in one step: `localx update` refreshes every
  release-train tool (localpilot, localmind, localbox, localbench) *and* the
  llama.cpp engine; `localx install [all|<tool>|engine]` provisions them;
  `localx status` reports what is installed; and `localx <tool> …` runs any stack
  tool. `localx update --prerelease` (or `localx install --prerelease`) builds
  each app from its repository's latest `main` instead of the newest release —
  the developer channel for testing pushed-but-uncut work (needs a Rust
  toolchain; app tools only). `localx` self-updates as part of the stack. The
  one-command installer now bootstraps `localx` and lets it install the rest;
  `localpilot update --all` still works and shares the same install core.

Coordinated LocalX release.

- **Tool activity is compact without being opaque.** Full-screen chat now shows
  a descriptive, target-aware action while a tool runs, then keeps up to three
  indented result rows under the outcome, line count, and elapsed time. The
  complete bounded result remains searchable and expands in place from the
  status glyph; ordinary output is subdued, while trustworthy unified-diff
  additions and deletions retain semantic emphasis. Screen-reader labels,
  no-color status cues, stable selection, and bounded exit transcript output
  remain intact.

- **The legacy inline chat host is retired.** `localpilot chat` now resolves only
  to the full-screen terminal application; the `LOCALPILOT_CHAT_UI` selector, the
  inline driver, and the `localpilot-tui` crate are removed (ADR-0154). The
  slash catalog's phantom inline host is gone too. Full-screen and pair behaviour
  is unchanged, and non-interactive/plain output is unaffected.

- **LocalMind is now inspectable and reviewable inside full-screen chat.** The
  top bar now exposes real Session and LocalMind product tabs; `/localmind` and
  selecting the LocalMind tab both open its Docs, Graph, Memory, Review, Skills,
  and Audit sections with `Tab`/`Shift+Tab` navigation and bounded viewport
  rendering. Switching tabs preserves LocalMind section, selection, and reviewer
  state, while transient overlays return to the tab beneath them. Opening it
  without a project store is read-only and creates no project state;
  Skills reports LocalPilot proposals without changing them. Review requires an
  explicit session-local reviewer identity, limits actions to valid candidate
  states, and sends Accept, Reject, and Promote through the active permission
  profile and approval dialog before LocalMind writes anything.

- **The full self-improvement loop is available inside chat.** Full-screen chat
  exposes `/selfimprove`, `status`, `start [finding-rank]`,
  `next`, `approve <reviewer>`, and `reset` through the existing persisted
  orchestrator. Multiple findings are shown as a bounded numbered report and
  require an explicit selection; proposals and build output are bounded in the
  UI. `next` stops at Proposed, while approval displays the exact persisted diff
  and requires a reviewer-bound confirmation before the sole `ApprovalToken`
  path can promote. Build remains responsive and reaches a durable boundary;
  confirmed reload exits and restores the terminal before invoking the existing
  self-dev process swap.

- **Injected credential stores no longer touch the host OS keychain.** Stores
  constructed with an explicit fallback path are now fail-closed and file-only,
  so all-feature tests and dependency-injected callers cannot read, overwrite,
  or delete the process user's ambient provider and MCP credentials. The
  production user store remains the sole keychain opt-in.

- **LocalBox models and direct serving are first-class chat commands.**
  `/localbox models` reads LocalBox's versioned catalog contract and lists the
  exact launch name first, accepted aliases, model/quant identity, required
  engine, tuned/default profile state, and the active model when detectable.
  `/localbox serve <model>` now means exactly start that model, wait for
  readiness, adopt its provider config, and switch the current session; the old
  `/localbox adopt --serve <model>` spelling remains a compatibility alias.
  LocalPilot preflights LocalBox's own run-profile result before launching. If
  tuned settings are unavailable it shows the actionable warning and starts
  nothing until the user explicitly retries with `--allow-untuned`; only that
  approved retry passes LocalBox's one-shot fallback flag. Older LocalBox builds
  degrade with update guidance rather than parsing prose or launching blindly.

- **Interactive research now becomes part of the conversation.** A completed or
  cleanly interrupted `/research` run adds one assistant-style, redacted result
  to the active session, so the next turn and a resumed session can refer to its
  numbered findings, sources, and open questions. The injected index is capped
  at 4 KiB, labels evidence as untrusted, preserves source/fetch provenance and
  a pointer to the complete report on disk, and is recorded exactly once; failed
  runs add no synthetic result.
- **Long `ask_user` answers remain reviewable before confirmation.** The
  full-screen Other editor wraps and grows with the answer, then keeps the
  caret visible in a bounded vertical viewport with a proportional scrollbar.
  Home/End exposes either end after overflow or resize, Unicode editing stays
  grapheme-safe, and confirmation still returns the complete stored answer.
- **Full-screen input stays responsive while LocalBox is busy, and long work is
  visibly alive.** Active operations now wake from one dedicated terminal-event
  reader independently of a 20 Hz render cadence, and ordinary-key paste
  detection never waits on every keystroke. Once a modern terminal emits a real
  bracketed paste, the legacy key-burst heuristic retires for that session; its
  fallback also requires a dense prefix before treating Enter as paste content.
  A bunched typed follow-up therefore submits on its first Enter even when
  inference and the TUI share a machine. Working chrome animates and shows
  monotonic elapsed time; manual compaction is labelled `Compacting` without
  inventing internal phases or percentages.
- **Live slash controls remain available during full-screen turns.** The shared
  command policy keeps permission profiles, `/bg`, `/effort`, and `/think`
  live while work runs. Profiles
  apply from the next tool call and effort from the next provider request, even
  within the same turn. Ctrl+Q slash submissions use the same dispatcher as
  Enter, unsupported active-turn commands name the live choices, and operations
  without live handles refuse explicitly instead of dropping input.
- **Ctrl+C protects a typed full-screen draft before cancelling work.** With no
  selection, the first press atomically stashes and clears a nonempty composer;
  the next empty-composer press cancels active work and a following consecutive
  press exits. Idle drafts use the same clear-first rung, Ctrl+S restores the
  stash, other input resets exit arming, and footer/help copy tracks the current
  behavior. Selection-copy precedence is unchanged.
- **Assistant and reasoning rows no longer open with a blank glyph-only line.**
  Leading CR/LF provider framing is removed only when a new streamed segment is
  created, whitespace-only openers are dropped, and later deltas retain their
  exact whitespace. Raw stream-byte accounting is unchanged.

## v2.8.1 - 2026-08-07

Coordinated LocalX release.

- **Self-update now survives a transient release-asset connection failure and
  its source fallback selects the right workspace package.** Manifest and
  archive downloads retry bounded transport/body failures while still failing
  immediately on definitive HTTP errors. If binary installation remains
  unavailable, `cargo install --git` explicitly selects `localpilot`, avoiding
  Cargo's ambiguous-workspace error from the `localpilot-fuzz` and `xtask`
  binaries.

## v2.8.0 - 2026-08-07

Coordinated LocalX release.

- **The no-progress guard no longer kills a turn that recovers, and its stop
  names the signal that fired.** A turn that trips the degenerate-loop detector
  now gets its one strategy-change hint plus exactly one grace call, whose
  observation recomputes progress — the turn continues only when that
  recomputation makes the signal inactive, and otherwise stops. Repeat detection
  counts only within a sliding window of recent successful calls (so calls far
  apart no longer add up to a false loop); a user
  steering message resets the progress breakers (not the cost/tool-call budget or
  deadline), while system/background notices do not; and every `NoProgress` stop
  now records which signal fired (stuck repeat / novelty decay / consecutive
  failures) alongside the unchanged coarse reason. Compaction no longer mistakes
  the guard's own stop notice for the session goal — it keeps the latest real
  request as the goal. (Explicit operator budgets are unchanged.)

- **`localpilot doctor` and `/settings` now surface skill-discovery state.**
  Doctor reports a `skills:` block — whether `[skills] autonomous_discovery` is
  on or off, how many discoverable packages are readable and how many user-only
  packages are hidden. When the project overlay is not included it distinguishes a
  confidently untrusted workspace (`workspace untrusted`) from one whose trust
  could not be evaluated (`workspace trust could not be evaluated`) — matching the
  report's own trust line — and in both cases counts only the user-global baseline
  without reading any project manifest. A catalog that cannot be scanned is
  reported as `unreadable` (distinct from a real empty `0`), and malformed entries
  are surfaced as a count (`package entries skipped as unreadable: N`) so an empty
  `0` is never mistaken for a clean catalog. The full-screen `/settings` view adds
  a static `Installed package discovery: on/off` row that, when off, points at
  `/skills list` and the config switch — with no catalog scan on render.

- **Accepting the workspace-trust dialog now trusts the live session
  immediately.** Live session trust is derived from the trusted-folders store
  (not the permission profile) and updated in place when you accept — so the
  session's tools see the trusted project overlay (e.g. project skills) at once,
  and a resume reads the same value as a live turn, with no relaunch. Trusting
  "for this session only" stays in-memory (nothing persisted); "trust and
  remember" still writes the store. If installed skill packages become readable
  by the grant while discovery is off, the "disabled, not empty" cue is added
  once. In a paired session the grant applies to both peers or fails cleanly,
  never leaving one peer trusted and the other not.

- **Skill tools now clearly separate the two "skills" lanes, and say when
  discovery is merely off.** The installed-package tools
  (`skill_list`/`skill_search`/`skill_load`) and LocalMind's
  `active_skills`/`skill_drafts` now describe themselves as distinct lanes and
  cross-reference each other, so an empty result from one no longer implies the
  other is empty. When skill packages are available in the session's readable
  catalog but model discovery is off (`[skills] autonomous_discovery = false`),
  the agent is told that discovery is *disabled, not that no skills exist*, and
  pointed at `/skills list` in chat (or `localpilot skills list` outside chat) and
  the config switch — without ever injecting package names, descriptions, or
  counts. Interactive sessions compute that state once at launch, trust-safely.

- **New `skill_list` tool: page the whole installed skill catalog.** When
  `[skills] autonomous_discovery = true`, the model can list every discoverable
  skill package (name, one-line summary, and origin scope) in name order,
  paginated (default 50, max 100 per page, with a `next offset` when more remain)
  — so it can pick from the full catalog instead of guessing search terms. It is
  package-only and read-only: user-only skills contribute only an omitted count
  (never a name or body), an untrusted workspace shows only the user-global
  baseline, and `skill_search`'s "no strong match" and overflow results now point
  at `skill_list`. For LocalMind-derived skills the model still uses
  `active_skills`/`skill_drafts`.

- **`skill_search` matching is more forgiving and honest.** It now matches a
  skill's name, description, and command triggers with one shared,
  punctuation-insensitive signal, so a query like `threejs` finds a `Three.js`
  skill and a run-together name like `reactthreefiber` finds `react-three-fiber`.
  The inclusion gate and the ranking use that one signal (every returned skill
  scores at least 1). When nothing matches strongly, the result reports how many
  discoverable skills exist instead of implying there are none, and a search with
  more matches than the page cap says so rather than silently dropping the rest.
  Unrelated queries still honestly return no match — search never invents one.
  User-only skills remain excluded from search and from that count.

- **`/compact` and the long-running ingest runs now work in full-screen chat.**
  `/compact` (and `/compact force`) summarize the conversation on the same live
  pump a turn uses — a single Ctrl+C cancels the compaction and returns to the
  chat, leaving the conversation unchanged, without leaving full-screen. `/ingest
  run`, `/ingest refresh`, and `/ingest resume` run the workspace walk in
  full-screen with live progress; a single Ctrl+C pauses a run (resume it with
  `/ingest resume`).

- **`/research` now works in full-screen chat.** `/research <topic>` runs a
  one-shot research pass on the same live pump, and bare `/research` enters a
  persistent research mode where each plain prompt becomes a topic (the footer,
  settings, and composer show the mode; `/agent` exits). The egress disclosure is
  shown and drawn **before** any web or model request, a single Ctrl+C ends a run
  with a partial report rather than losing it, and results open as a scrollable,
  copyable report. Research is text-only: a prompt submitted with image
  attachments while in research mode is declined with a notice and your draft and
  attachments are preserved untouched. `[research].enabled = false` disables it;
  `[research.web].enabled = false` still runs local-only research with a truthful
  "web disabled" disclosure.
- **`/harness-resume` and `/wait-resume` now work in full-screen chat.** Both run on
  the same live pump against an inner runtime, entering Harness mode (the footer shows
  it; `/agent` exits). They use the live model, provider, permission profile, and
  workspace-trust grant as of when you invoke them — a `/model` or profile switch is
  honored, and `/wait-resume` blocks if the provider changed during the wait. Tool
  approvals surface in the normal dialog; a single Ctrl+C ends a run gracefully; and the
  result opens as a bounded, scrollable report instead of flooding the transcript.

- **The full-screen slash surface is complete.** `/agent` and `/harness` now appear in
  the full-screen picker as mode switches — `/harness` enters harness mode (a plain
  prompt runs an ordinary turn, exactly as inline; the footer and settings show the mode
  and `/agent` switches back). Every full-screen command now reaches a real route, so the
  "not available in full-screen chat yet" message is gone. `/compact force` stays the way
  to force a compaction (there is no separate `compact_force` picker entry).

- **Synchronous commands work in full-screen chat with bounded output.** `/tree`,
  `/knowledge`, `/context`, `/agents`, `/skills`, and `/bg` now run in the
  full-screen session. Short output is shown inline; long output opens a
  scrollable report you can copy with `Ctrl+C` and close with `Esc`, instead of
  flooding the conversation with dozens of lines. The fast `/ingest` subcommands
  (status, preview, pause, and the rest) run the same way; the long-running ingest
  runs are covered in the entry above.

- **`/think` hides or shows reasoning in full-screen chat.** Toggling reasoning
  off removes reasoning items from the timeline — render, scrolling, search, and
  copy all skip them — while the underlying reasoning is retained (streaming
  continues in the background and reappears when you show it again). It works
  while a turn is running. The `/exit print` transcript already omits reasoning
  and is unaffected.

- **Permission profiles and reasoning effort are switchable in full-screen chat.**
  `/default`, `/relaxed`, `/bypass`, and `/unrestricted` now change the permission
  profile from inside the full-screen session — the enforcement engine and the
  footer/settings update together, so the displayed profile always matches the one
  in force. `/effort <level>` sets the reasoning effort for subsequent turns and is
  shown in settings ("provider default" until set). Modes (`/agent`/`/harness`)
  remain launch-time — the full-screen host has no distinct mode loop yet, so they
  are not wired rather than shown falsely.

- **Full-screen and pair chat now handle the takeover commands with arguments.**
  `/help`, `/theme`, `/settings`, `/diff`, and `/search` are parsed as real
  commands in the full-screen and pair hosts instead of being intercepted as bare
  tokens: `/help me` reports "this command does not take arguments" rather than
  "unknown"; `/theme <name>` applies a theme directly (an unknown name warns and
  leaves the picker closed); `/settings <query>` pre-fills the settings filter;
  `/diff <path>` filters the diff to matching paths; `/search <query>` seeds the
  search. `/help`, `/theme`, and `/search` still work while a turn is running.
  The inline composer is unchanged. Submitting `/search` with an attached image
  now shows the same "remove image attachments" notice as any other slash command
  (previously it opened search silently), keeping every attachment path
  non-silent.

- **Opt-in two-agent collaboration: `localpilot pair <task>`.** Two ordinary,
  independent Agent-mode sessions can now work one task in a shared workspace
  through a typed, bounded propose/revise/agree protocol. The driver runs only
  one model turn at a time and exits successfully only after both peers agree on
  the current revision and digest; round and slot bounds, `/abort`, and Ctrl+C
  stop non-converging work. The full-screen host shows labelled peer panes at
  wide widths and an active-only, F6-switchable pane below 61 columns while
  preserving per-peer scroll, search, selection, and attributed approvals and
  questions. Both peers use the selected permission profile through independent
  engines, and the command never applies or commits automatically. Startup now
  discloses that two resident histories can consume more tokens/provider quota
  without claiming a fixed multiplier. The swarm API's public `MemberRole` enum
  is deliberately `#[non_exhaustive]` as it gains the exact-two `Peer` role. See
  [docs/configuration.md](docs/configuration.md#pair-collaboration).

- **Context hygiene: `localpilot doctor --hygiene`.** `doctor` gains an opt-in
  `--hygiene` flag that inspects the authored context a session assembles from
  the current directory — the `CLAUDE.md`/`AGENTS.md` instruction files and the
  skills visible to the project — and reports each layer's token weight plus
  advisory findings: a directive stated in more than one layer (redundancy),
  directives that disagree (conflict), and layers large enough to be worth
  right-sizing. It reads and reports only — never edits — and every quoted
  snippet passes the same redactor as the rest of `doctor`, so a secret in an
  instruction file is not echoed. Without the flag, `doctor` output is unchanged.
  Rides the existing `--format human|json`. See
  [docs/install.md](docs/install.md) and ADR-0140.

- **Self-improvement loop: `localpilot selfimprove status` / `next`.** The four
  existing self-improvement stages — read-only review, human-gated patch
  proposal, and the self-dev build/reload — are now wired into one loop by a thin
  orchestrator. `status` shows the current stage; `next` advances exactly one
  step: review → propose → **[human approval]** → build → reload. Past the human
  gate, `next` refuses to promote without an explicit `--approve --reviewer`, and
  it builds the approved, merged tree — never the proposal worktree. This does
  **not** enable any autonomous loop: every step is explicit and the unattended
  self-editing loop stays deferred. See
  [docs/02-architecture.md](docs/02-architecture.md) and ADR-0138.

- **Run a task plan as a swarm, each agent on a chosen model.** The new
  `localpilot swarm run <plan>` reads a JSON plan (objective, mode, and nodes —
  each with an optional per-node `model`) and runs it to completion: a worker per
  ready task, refilling as workers finish, each built on the model its node asked
  for (or the run default). A multi-provider config lets different nodes target
  models served by different providers. A node whose model no configured provider
  advertises is **refused before the worker is built** — the run fails that node
  loudly rather than silently falling back to the default, and a worker that
  would have been built on the wrong model is refused too. The fan-out is bounded
  (`--concurrency`, `--max-agents`) so N agents on N models cannot exhaust the
  machine. This turns the swarm substrate into a runnable capability. See
  [docs/configuration.md](docs/configuration.md) §Swarm model selection and
  [docs/02-architecture.md](docs/02-architecture.md).
- **LocalBox integration: detect a local model server and adopt it.** When no
  usable model is configured, startup, the `/model` command, and
  `localpilot models` now point at a detected LocalBox server (or an
  installed-but-stopped LocalBox) instead of only erroring; when no LocalBox is
  present the messages are unchanged. The new `localpilot localbox adopt` and
  in-session `/localbox adopt` write a `[providers.local]` block for a running
  LocalBox — a permission-gated config write that upserts only the local
  provider, preserving your other providers, MCP tables, and comments.
  `localbox adopt --serve <model>` also starts a server first (gated) if none is
  running. In a chat, `/localbox adopt --serve <model>` performs that launch and
  adoption from the terminal UI, rebuilds the provider registry, and switches
  the current idle conversation to the local model without losing its
  transcript. Cancelling the wait does not stop the LocalBox-owned server, whose
  startup may continue in the background. See [docs/providers.md](docs/providers.md).

## v2.7.0 - 2026-08-02

Coordinated LocalX release.

- **The full-screen terminal-chat shell and timeline are now the interactive default.**
  Bare `localpilot chat` selects the alternate-buffer host backed by the
  backend-neutral `localpilot-terminal-ui` crate. `LOCALPILOT_CHAT_UI=inline`
  remains only as a temporary legacy rollback while the deferred physical and
  cross-terminal acceptance matrix remains open. The foundation
  carries stable content IDs, virtualized content-anchored history, framed
  prompts, compact activity, semantic themes, responsive status/composer/footer
  regions, a screenshot-measured true-color palette with a dark application
  canvas and joined prompt/composer surfaces, restrained frame chrome,
  grapheme/display-width editor geometry, a provider-neutral runtime-
  event adapter, transactional terminal restore, and contextual Ctrl+C handling:
  copy selected text, cancel active work when no text is selected, and exit only
  on a consecutive second press. The full-screen host now draws before workspace
  projections, restores the workspace-trust gate and durable prompt history,
  submits through the existing `SessionRuntime`, streams stable timeline items,
  shows a live response-byte counter, denies tool approvals safely, and keeps an
  ordered visible pending-operation queue. During an active model turn, Escape
  promotes the leading plain-text prompts into urgent, ordered steering: the
  incomplete provider response remains visible but does not enter model history,
  and the same turn restarts with the new direction. A queued shell or image is
  an ordering barrier, so Escape hard-cancels the current turn and preserves the
  original follow-up order instead of skipping ahead; Ctrl+C remains the direct
  hard-cancel path. Collapsed tool rows now include a
  truthful output-line count before their expandable detail, and the theme
  picker uses a readable refactor sample for its semantic color preview. The
  full-screen host also supports
  application-owned drag selection/copy, wheel and page navigation, draggable
  scrollbar navigation, precise composer clicks, contextual right-click copy in
  the timeline and atomic text paste in the composer, boundary-aware history,
  reverse and timeline search, fuzzy slash/file completion, atomic compact
  multiline paste, and clipboard-image placeholders whose bytes stay out of
  prompt history. The shared `ask_user` tool now pauses a model turn for up to
  four ordered questions; the full-screen host presents numbered single- or
  multi-select choices with descriptions and an automatic free-text Other row,
  resolves each timeline row with the answer, and dismisses explicitly without
  guessing when the user presses Escape or the host closes. Workspace trust now
  uses the same full-width, numbered, keyboard/mouse-focusable timeline treatment, with
  distinct session-only, remember, and deny choices plus explicit screen-reader
  selection text; session-only trust does not write the trusted-folder list.
  Ctrl+G temporarily restores
  the ordinary terminal, opens the
  draft in a foreground external editor, then rebuilds the full-screen frame
  without losing its timeline or opaque attachment identity. Detailed
  conversation surfaces, accessibility hardening and the remaining terminal
  matrix remain follow-up work; the temporary selector is removed only after
  feature parity is accepted.
- **Added: `localpilot selfdev` — build, vet, publish, and reload LocalPilot from
  its own source.** `selfdev build` fingerprints the working tree and builds it;
  `selfdev publish` runs the build through the publish gauntlet and, only if it
  passes, installs the binary immutably and points a channel at it, then reclaims
  old versions beyond the most recent few (a version a channel points at is never
  reclaimed); `selfdev gc` runs that reclaim on demand; `selfdev status` shows
  what is installed, what each channel points at, and the auto-reload breaker's
  state; and `selfdev reload -- <args>` builds, vets, promotes, and then swaps this
  process onto the new binary running `<args>`. Everything here is the manual
  capability — a developer or a CI job drives it explicitly (`reload` swaps the
  process only because you asked it to, and carries no session continuation). The
  autonomous in-session loop, where the model builds and reloads itself
  mid-session, is a separate opt-in this build does not ship (ADR-0128).

- **Added: reload is safe to fail — a rollback token, a no-phantom version
  comparison, and a circuit breaker.** Before a channel is pointed at a new build,
  what it pointed at before is recorded; if the new build does not come up, the
  channel is rolled back to the previous version. An auto-reload triggers only when
  the candidate is *provably* newer — both timestamps readable and the candidate
  strictly newer — so an unreadable timestamp is treated as "no update", never as
  "newer forever". And a durable counter bounds how many times auto-reload may be
  attempted, incremented before each relaunch so a relaunch that never returns
  still counts and a looping process cannot reset it by restarting. There is
  deliberately no crash-detect-and-revert loop (see ADR-0128).

- **Added: the in-place reload primitives — swap onto a freshly built binary and
  continue the session on the other side.** Before the swap, everything durable is
  written first — the new binary is installed immutably, the channel is pointed at
  it, and a continuation intent naming the session and its in-flight task is
  recorded — because a process replacement runs no destructors. The swap itself is
  one small step that differs by platform (replace the process in place on Unix,
  spawn the successor and exit on Windows) behind a single seam, launching the
  concrete immutable binary so a later build can never overwrite what is running.
  On the far side, the resumed session reads the intent and continues on its own
  with a hidden "reload succeeded; carry on" prompt. The intent is durable, read
  without being consumed, and marked delivered only once the continuation
  completes, so a restart that dies mid-continuation retries and one that succeeds
  is never replayed. These are the building blocks; the command that drives them
  is an opt-in developer surface, off by default.

- **Added: graceful shutdown for a running turn.** A host can now ask a turn to
  *wind down* instead of cancelling it. Where cancelling discards — aborting the
  in-flight tool and throwing the turn away — a graceful shutdown finishes safely:
  it stops at the next boundary, answers every pending tool call so the transcript
  stays valid and resumable, and flushes the session first. A tool whose whole job
  is to wait is answered with a non-error result that carries its exact original
  input, so the model can re-issue the identical call after the process returns;
  any tool that changes something is answered as interrupted, because repeating it
  would repeat the effect. This is the safe-stop primitive an in-place update or
  reload needs, since a process replacement runs no destructors.

- **Added: a publish gauntlet that refuses to promote a stale or broken build,
  and `localpilot version --json`.** The new flag prints this binary's own build
  identity — version, commit hash, and source fingerprint — as one JSON line. The
  gauntlet reads it and holds a candidate to three checks before any channel may
  point at it: its embedded hash *and* fingerprint must match the source it was
  built from (so a rebuild of different bytes at the same commit is caught, not
  just a different commit); the source tree must not have changed while the build
  ran; and the candidate must complete a real RPC handshake within a deadline —
  proof it can boot its config, provider, tools, and session and answer on the
  wire, not merely print a version. A candidate that hangs is killed at the
  deadline rather than waited on.

- **Added: an immutable store for self-built versions, and marker-file channel
  pointers.** Each self-dev build lands in its own directory named by its source
  label and is never written to again; a rebuild of the same source is a no-op,
  and a rebuild of different source is a different directory. Which build runs is
  decided by a *channel pointer* — a small marker file naming a label — swapped
  atomically by rename. So switching versions never overwrites a file a running
  process was launched from, and the previous build stays intact and usable
  behind it. The pointer is a plain file on every platform rather than a symlink,
  so Windows behaves exactly like Linux and macOS and needs no elevated
  privilege. Builds are copied into the store rather than hard-linked, on purpose:
  the source is a live build-output path a later build rewrites, and a shared
  inode would let that later build reach into a version already in use.

- **Added: a source fingerprint, and a build that knows what it built.** A commit
  hash answers "which commit", not "which bytes" — an uncommitted edit, a staged
  hunk, and a stray new file all produce a different binary from the same `HEAD`.
  LocalPilot can now reduce a working tree to one stable label: the short commit
  hash when the tree is clean, and the hash plus a fingerprint over the status,
  the diff, and the *contents* of untracked files when it is not. Returning a
  tree to its earlier bytes returns its earlier label. A binary built from that
  tree carries the identity with it, so a later step can refuse to ship a binary
  that no longer matches the source it claims. The build that produces it keeps
  to its own target directory and its own profile, and leaves a core free,
  because the session that asked for the build is still running. The build script
  now watches the repository only when it actually read something from it — a
  caller that supplies the identity no longer pays for a full rebuild on every
  commit.

- **Added: `run_plan` — the swarm plan driver, and the prompts that go with it.**
  A coordinator can now hand a whole task graph to the driver: it dispatches what
  is ready, spawns a worker per task, and refills on each completion rather than
  waiting for a whole wave. Each task carries an assignment contract in front of
  its input, because a worker inherits none of the coordinator's prompt — so
  "do this task and nothing else", "report what you established rather than what
  you did", and, in depth mode, "say what you did not check" have to travel with
  the work. A session that joins a swarm gets orchestration guidance appended to
  its own prompt at that moment and not before. A worker that returns nothing or
  times out is treated as gone and its task salvaged, rather than marked done on
  the strength of silence. The run report says how much of the concurrency the
  plan actually used, and explains it when the answer is "hardly any" — a chain
  runs one worker at a time however large the budget, which is not a fault but is
  worth saying out loud.

- **Added: the swarm failure lifecycle.** A worker that dies holding an
  assignment no longer strands the plan. Members heartbeat, and staleness is
  measured from the last beat rather than from admission — a member that has
  never beaten has not had the chance, and reaping it would reap every worker at
  birth. A departed member's unfinished tasks return to the plan, bounded by a
  per-task reclaim counter; past the budget the task is failed loudly, because a
  task that keeps outliving its workers is failing rather than unlucky. Its
  children are reparented onto the nearest surviving ancestor, and a departed
  coordinator is replaced by the lowest surviving member id — deterministic, so
  every observer elects the same successor without coordinating. A salvage report
  naming each task and its fate reaches whoever now owns the work. A reaper
  releases the hosting of finished members while keeping what they reported.
  Durable per-swarm snapshots hold the plan and membership in their own stream,
  so recovering a plan never requires replaying a transcript; writes are atomic,
  keep a backup, and refuse to go backwards.

- **Added: advisory file-conflict alerts.** When several agents share one
  working tree, an agent that changes a file another agent is working in now
  hears about it mid-turn. Every file-mutating builtin, and `read_file`, report
  what they touched as typed data — path, operation, and the line range, computed
  from the content that actually changed rather than from what the tool intended,
  so `multi_edit` and `apply_patch` are covered as exactly as `write_file`. The
  server keeps a short-lived index of who touched what and tells the peers a
  change affects, over the same soft-interrupt path the rest of the swarm uses.
  Two agents editing different parts of one file are left alone; two editing the
  same lines are both told, and a prior *reader* is told its knowledge went
  stale — in different words, because a reader has not lost work. The guarantee
  is advisory and stated plainly: nothing is locked, nothing is blocked, and
  nothing is rolled back. Both edits land, and git remains the merge substrate.

- **Added: `swarm` — agent-to-agent messaging.** Sessions collaborating on one
  repository can now message each other: `send` to one peer by name or id,
  `broadcast` to the agents you spawned (the whole swarm only if you are the
  coordinator), and `roster` to see who is here. Scope is the spawn tree, so one
  worker cannot cost every other worker a turn. Delivery rides the same
  soft-interrupt substrate as the user's own steering, in three modes —
  `notify`, `interrupt`, and `wake` (which starts a turn on an idle recipient,
  since there is nothing to interrupt). A long message requires a one-line
  summary, because the recipient is mid-task and has to decide whether to break
  off before reading the rest. Action verbs and field names are normalised, so a
  model writing `dm`/`tell`/`msg` with the body under `text` or `content` is
  understood rather than made to retry. The tool declares no effects and is
  gated by a host capability instead: a session that is not in a swarm — nearly
  every session — is told so and carries on.

- **Added: swarm state and parallel headless workers for the opt-in server.** A
  server can now host several sessions in one repository working on one plan.
  Swarms are scoped by *repository* rather than by path — every git worktree of
  one repo resolves to one swarm, read from git's own on-disk layout with no
  `git` subprocess — so a worker spawned into a worktree joins the coordinator
  instead of founding an invisible second swarm. Membership stores exactly one
  structural edge (who a member reports back to) and derives children, ancestry,
  and subtrees from it. Fan-out is bounded by two caps enforced as a
  *reservation* taken before the expensive part: a lifetime member cap and a
  concurrency budget, with idempotency keys so a retried spawn is answered rather
  than starting a second worker. A worker is an ordinary hosted session, so
  cancel, steer, event fanout, and reaping all work on it unchanged; when its
  turn ends its answer is bounded, recorded, and injected into its spawner as a
  labelled background message. A spawn that names a model is refused if the built
  session is on a different one. Still strictly opt-in: nothing on the
  single-agent path changed.

- **Added: `localpilot-taskgraph`, a pure task-graph engine.** A new leaf crate
  holding the plan several workers can share and the rules that keep it coherent
  while they mutate it: validated `seed` / `expand` / `complete` /
  `inject-from-gate` mutations, ownership and acyclicity checks, typed handoff
  artifacts with a lenient confidence parser, derived (never stored) readiness,
  and a deterministic simulator that runs a whole plan to completion with no live
  agents. The crate has no LocalPilot dependencies and does no I/O, so it is
  useful on its own — a single agent can decompose work into a graph, hydrate
  each step with what earlier steps established, and have gates refuse a
  completion that does not say what it left unchecked. Nothing is wired into the
  session runtime yet.

- **Added: multi-session resource pooling + session reaping for the opt-in
  server.** A `serve` process now shares one provider stack and one MCP
  connection pool across every hosted session — the MCP server subprocesses are
  spawned once at start-up, and each session projects a fresh tool registry that
  only *references* that one pool rather than re-spawning it, so N concurrent
  sessions speak to one set of MCP servers, not N. Only the mutable per-session
  state (the `SessionRuntime`, its transcript/compaction/config, a fresh
  approver) is built per session, and it stays isolated between sessions. A new
  periodic **reaper** keeps the resident set bounded: it removes a session once
  its last client has been detached beyond a grace period, or it has gone idle
  past a timeout, persisting the session's event log first
  (`SessionRuntime::close`) and **never** touching a session with an in-flight
  turn (it only closes what it can `try_lock`). Clean shutdown now stops the
  reaper and persists every remaining session before releasing the endpoint.
  Measured per-session resident-memory cost stays on the order of tens of KiB
  (an `#[ignore]`d RAM soak records the numbers). Still strictly opt-in (D003):
  the default in-process path is unchanged.

- **Added: `localpilot serve` + `localpilot connect` — the opt-in local-IPC
  server.** A new `serve` command hosts this workspace's sessions in one
  long-lived process over the local transport (a Unix domain socket or a Windows
  named pipe — never a network server), and `connect` is a thin plain-text
  client that attaches over stdin/stdout (stdin lines become prompts, session
  events stream to stdout; a permission ask is answered with `/allow`/`/deny`,
  `Ctrl-C` cancels a turn). Several `connect` clients can attach to the **same**
  session at once (`connect --resume <id|name>`): every client sees the same
  event stream and any of them can drive, steer, cancel, or read `status`, with
  fanout handled by the per-session host's broadcast. `serve` acquires a
  single-owner lock first (a second `serve` for the same workspace reports the
  running one and exits 0); `connect --server` starts a server first if none is
  running. The wire is the existing `attach` handshake and the RPC event
  vocabulary. **Strictly opt-in (D003):** none of this runs unless you invoke
  `serve`/`connect`, and the default in-process `chat`/`ask`/`print`/`harness`
  path is byte-for-byte unchanged. Internally, the stdio `rpc` command and the
  server factory now build sessions through **one** shared recipe
  (`SessionSetup::build`), so their runtime construction can never drift; the
  `RuntimeEvent`→`ServerEvent` projection (`localpilot-rpc::map_event`) is now
  public and shared by both. See
  [docs/embedding.md](docs/embedding.md#running-the-opt-in-server-serve--connect)
  and [docs/install.md](docs/install.md#running-the-optional-server).

- **Internal/Added: connection-scoped session attach handshake + additive
  protocol evolution.** The shared RPC envelope (`localpilot-rpc`) gains, purely
  additively, a `ClientCommand::Attach { target }` command — where `target` is
  `open_new` / `resume_id { session_id }` / `resume_name { name }` — and a
  `ServerEvent::Attached { session_id, server_version }` confirmation, plus a
  `SERVER_VERSION` constant. The server is one connection = one session: a
  connection names its session once and is bound to it, rather than multiplexing
  many sessions per connection. `localpilot-server` gains an `attach` dispatch
  (`attach(target, &registry, &factory, &store)`) that routes each target to the
  registry and returns the bound `SessionId`; an unknown id or name is a typed
  `AttachError`, never a panic (resume-by-id is guarded so a never-seen id cannot
  mint an empty ghost session). New fields follow an additive-evolution
  discipline — `#[serde(default)]` and skipped-when-empty — so a payload from a
  peer predating a field still deserializes without a second version handshake;
  the existing `RPC_PROTOCOL_VERSION` negotiation is unchanged and coexists with
  it. The existing single-session stdio RPC/ACP/MCP path is byte-for-byte
  unchanged: a client that never sends `attach` behaves exactly as before. No
  user-facing change — there is still no `serve`/`connect` command; this is the
  protocol groundwork. See [docs/embedding.md](docs/embedding.md).

- **Internal/Added: per-session multi-client fanout and lock-free out-of-band
  control.** The `localpilot-server` crate gains a `host` module (`SessionHost`)
  layered over a registry session handle. Several client connections can attach
  to one session and all receive its `RuntimeEvent` stream through a
  session-lifetime `broadcast` channel (a client attaching mid-turn still sees
  subsequent events; a dropped client prunes itself without erroring the driver).
  Cancel and steer reach an in-flight turn *without* taking the session's async
  mutex that the running turn holds: `drive` publishes the turn's
  `CancellationToken` into a short slot before awaiting it, so `cancel()`,
  `steer()`, and `is_busy()`/`status()` operate on that slot and the steer queue
  alone. A small `control(Control::{Cancel, Steer, Status})` dispatch maps a
  decoded control request onto these methods. Built from safe `std` + `tokio`
  only. No user-facing change: there is still no `serve`/`connect` command and no
  wire protocol over the transport — this is the host-side substrate. See
  [docs/embedding.md](docs/embedding.md).

- **Added: the agent can ask you a question (ADR-0121).** A new `ask_user` tool
  puts one to four multiple-choice questions to you inline in the TUI, driven
  with the arrow keys like the slash and file pickers — Space toggles on a
  multi-select question, Enter confirms, Esc skips, and a final row always
  accepts free text. The system prompt carries the threshold with it (ask when
  different readings would lead to materially different work, or before
  something hard to undo; otherwise pick the obvious option and state the
  assumption), so it does not turn into a permission prompt for everything.
  Where no human is reachable — a piped run, a CI run, a subagent — the tool
  says so and the model proceeds on its own judgment instead of stalling, and a
  dismissed question hands the decision back rather than failing. The intake
  guidance gate now asks through the same widget on a terminal, with the stdin
  prompt unchanged everywhere else.

- **Improved: configured documentation tools actually get used (ADR-0120).**
  The agent prompt now carries a version-sensitive documentation policy — when a
  task depends on current behaviour of an external library, framework, SDK, API,
  CLI, or cloud service (upgrade errors, migrations, deprecated APIs, changed
  config shapes), consult a documentation tool rather than prior knowledge —
  in two forms: direct use when the tool set is fully advertised, and
  `tool_search` → `tool_load` → call when the broker is on. It appears only when
  a documentation tool is actually reachable, stays bounded (stable local
  questions trigger no lookup), and names no vendor. Broker resolution also
  gained a fallback for tools its own description never matched: the MCP server
  name and schema property names/descriptions are indexed, and a generic
  capability vocabulary bridges `upgrade`/`migration`/`version` to
  `docs`/`documentation`/`reference` and `dependency` to `package`/`library`, so
  a need like "`<library>` version upgrade problem" can reach a generically
  named documentation tool. Tools that already matched rank exactly as before,
  and each search hit now says why it matched.

- **Added: path-scoped instruction files (ADR-0119).**
  `.github/instructions/*.instructions.md` files are now discovered, and their
  `applyTo` frontmatter glob (one glob, a comma-separated list, or a YAML list)
  narrows a rule to the files it is about. A scoped file is injected only on
  turns where a matching file is in play — the workspace files the session has
  touched, plus any workspace file the prompt names outright — so a monorepo can
  keep its Rust and web instructions apart instead of injecting both everywhere.
  A scoped file without `applyTo` applies project-wide, and unscoped instruction
  files (`Navigator.md`, `CLAUDE.md`, `AGENTS.md`,
  `.github/copilot-instructions.md`) are never filtered.

- **Fixed: a failing command no longer accuses `run_shell` of being stuck.** A
  tool result now carries a three-state outcome (ADR-0116): a completed command
  that exits non-zero, a non-2xx `fetch`, a background process dying in its
  grace period, a refused delegation, or an MCP response with `isError: true`
  is the *work* reporting failure, while only a tool that could not run at all
  (spawn error, timeout, denial) counts as a malfunction. The ordinary
  edit/test debugging loop no longer emits false `ToolStuck` warnings, the
  repeated-failure nudge now says to change what produced the failing output
  instead of suggesting the tool is broken, memory no longer learns "run_shell
  failed N times" from red test runs, and the stuck-threshold message no longer
  claims calls are being stopped when they are not. Old transcripts and event
  logs keep parsing: the wire format is a strict superset.
- **Fixed: `delegate` no longer reports success for a delegation that never
  ran, and a remote MCP failure no longer arrives as `status: success`.** Both
  now carry the reported-failure outcome with their text intact.
- **Fixed: a tool error now takes the same redaction and output bounding as a
  success (ADR-0117).** Error text — including synthesized denials and gate
  blocks — is redacted and bounded at the dispatch chokepoint, so no result the
  model sees bypasses the safety invariants.
- **Improved: `print` mode now reports failures and survives event-stream lag
  (ADR-0118).** The `handoff:` line gains `tool_failures`,
  `reported_failures`, and `stuck_tools`; failing tool calls, warnings, and
  stuck signals appear as bounded one-line stderr diagnostics while stdout
  stays the answer alone; a printer that falls behind the event stream skips
  the dropped events and keeps printing instead of silently truncating the
  answer; and stderr writes are checked (a closed stderr silences diagnostics
  without cancelling the turn).

- **Internal/Added: opt-in local-IPC server transport groundwork.** A new
  `localpilot-server` crate provides a cross-platform framed local transport
  (Unix domain socket / Windows named pipe, reusing the existing LF-delimited
  JSON framing) and daemon lifecycle (detached spawn, a retry-connect ready
  handshake, and single-owner exclusivity with stale-endpoint reaping). Built
  from safe `std` + `tokio` only — no `unsafe`, no `libc`/`nix`. No user-facing
  change: there is no `serve`/`connect` command yet and no session hosting over
  it; this is transport/lifecycle groundwork alongside the unchanged stdio
  drive. (`localpilot-rpc` widened `JsonRecordReader` to `pub` so the new crate
  reuses its framing instead of duplicating it.)

- **Internal: the provider layer is split into isolated crates.**
  `localpilot-llm` is now a thin umbrella over `localpilot-llm-core` (the shared
  provider trait, stream events, errors, auth, headers, request shapes) and one
  crate per adapter (`localpilot-llm-openai`, `localpilot-llm-anthropic`). Editing
  an adapter re-checks only its ~1.5k-line crate instead of the whole provider
  layer. No user-facing change — the public API, CLI, config, and provider
  behaviour are byte-for-byte identical.

- **Improved: `harness wait-resume` now actually waits and escalates.** On a
  provider quota/rate limit the paused-run marker now records the real provider
  id and a pause-attempt count that grows the backoff window across repeated
  pauses (instead of a fixed window). `wait-resume` now waits out the pause
  window — re-checking the safety gates and cancellation on a bounded poll,
  honouring `quota.max_wait_minutes` — and then resumes, instead of printing an
  ETA and exiting. Cancellation (Ctrl-C) ends the wait; an explicit `--provider`
  that differs from the paused run is treated as a provider change.

- **Added: `localpilot import claude-code`.** Import a Claude Code session
  (`~/.claude/projects/.../<id>.jsonl`) as a resumable LocalPilot session. The
  history is text-flattened — tool calls and results become plain-text markers
  and provider-specific reasoning is dropped — so it resumes safely under any
  provider; it is redacted on write like any session. Resume it by name with
  `localpilot --resume imported_cc_<id>`; it shows a `[cc-import]` badge in
  `session list`. A re-import never overwrites an existing session or steals its
  name (use `--force` to import again under a new name).

- **Added: already-seen read elision (opt-in).** With `[tools] elide_seen_reads`
  on, a `read_file` that returns a file+range already read this session and
  unchanged since (same mtime and length) is replaced with a compact stub
  pointing at the earlier read, instead of re-spending the context on an
  identical body — a real saving on read-heavy loops. Conservative and off by
  default: a changed file (or any doubt) always returns full content, never a
  stale stub, and the elided read still records as a successful `read_file`, so
  require-prior-read and the scorecards are unaffected.

- **Improved: mid-turn steering is now a typed soft-interrupt substrate.** User
  input steered into a running turn (already admitted at a safe boundary) is now
  one case of a typed soft interrupt that also carries a source (user / system /
  background task) and an urgency flag. A non-user message is labelled so it does
  not read as user-typed input; every injection is recorded as a durable
  `SoftInterruptInjected` event for replay. A steer that arrives as a turn would
  otherwise finish now keeps the turn going so the model sees it (Point B), and an
  urgent interrupt is admitted between tool calls, skipping the rest of the batch
  while keeping the tool_use/tool_result contract valid (Point C). The
  system/background-task producer path is available as a library surface for
  later work; only user steering produces interrupts today.

- **Improved: memory retrieval now fuses keyword and semantic rankings.** When
  the stored-vector rerank is enabled (`[retrieval] rerank` + an embedding
  endpoint), memory injection now blends the keyword (bm25) ranking with the
  dense (cosine) ranking via Reciprocal Rank Fusion, so a memory both retrievers
  agree on rises instead of letting a single noisy cosine dominate. Keyword search
  stays the candidate floor and the default (rerank off / no embeddings) path is
  byte-identical. New `[memory] injection_dedup_ttl_turns` (default `0`, off)
  suppresses re-injecting a memory already shown within the last N turns so a
  persistently-relevant lesson doesn't crowd out the rest. The audit still equals
  the injection.

- **Added: Anthropic prompt caching (opt-in per provider).** Set
  `prompt_caching = true` on an `anthropic` provider to place an ephemeral
  `cache_control` breakpoint on the stable prefix (tools + the stable system
  prompt), so it is cached across turns and re-served at ~0.1× cost instead of
  re-sent in full — a large cost/latency cut on a multi-turn session. The
  per-turn volatile context (memory, project instructions) stays after the
  breakpoint. Off by default. Cache tokens are now accounted (`cache_creation` /
  `cache_read`) and served-from-cache tokens show as `cached:N` in the footer;
  OpenAI's automatic `cached_tokens` are accounted the same way.

- **Cleanup: removed dead surfaces and corrected drifted docs.** Deleted unused
  internal code (an unwired provider retry policy, an unpopulated `cost_usd`
  footer estimate with no pricing source, and the unwired `write_loop_lesson`
  writeback) and the dead `--mode` CLI-override plumbing. Corrected the docs that
  advertised unbuilt surfaces: `--mode` and `--replan` are not flags (mode is
  selected by subcommand; re-running `harness plan` regenerates the plan), and
  the loop-outcome writeback + `[memory] outcome_downweight` are documented as
  reserved/not-yet-wired. Reserved config keys (`[harness] mode`,
  `[memory] outcome_downweight`) and the `ManualPin` pack source are unchanged
  (kept for SemVer-stable config + future use). The skills research report now
  says a skill is *eligible* for `skill_load` rather than claiming it was loaded.

- **Security: writes to a secret-like path now prompt even in a trusted
  workspace.** A trusted in-workspace write was auto-allowed with no regard for
  the target, so overwriting `.env`, an SSH key, or another credential file was a
  silent Allow. Secret-like writes now prompt (and deny non-interactively) under
  `default` and `relaxed`, matching how secret-like *reads* are already gated —
  the allowlist can no longer relax them either. Ordinary in-workspace writes are
  unchanged.

- **Fixed: large tool output is no longer lost past 64 KiB.** A tool result
  larger than the old per-tool 64 KiB cap was truncated *before* it reached the
  retention store, so `read_tool_output` could only page back the first 64 KiB.
  Tools now hand their full output to the single dispatch-seam bound, which keeps
  a head/tail view in context and retains the complete output — so an oversized
  `search_text` or `run_shell` result is recoverable in full.

- **Fixed: phase-cadence quality-gate checks now run.** A ratified check with
  `cadence = "phase"` (a whole-suite test, dependency check, or `audit`) is
  evaluated at the plan boundary — when a completed step leaves no incomplete
  step — instead of never running. A blocking phase finding (e.g. a failing
  audit) stops `harness resume` with its reason rather than reporting a clean
  completion. Step-cadence checks are unchanged.

## v2.6.0 - 2026-07-27

Coordinated LocalX release.

- **Security: updated `tar` to 0.4.45** (RUSTSEC-2026-0067, RUSTSEC-2026-0068).
  This is the crate that unpacks downloaded release archives, so both advisories
  sit directly on the update path: one lets `unpack_in` chmod arbitrary
  directories by following symlinks, the other mis-handles PAX size headers.

- **One-line install, no toolchain.** `install/install.sh` and
  `install/install.ps1` now install prebuilt binaries when run standalone:

  ```sh
  curl -fsSL https://raw.githubusercontent.com/C0deGeek-dev/LocalPilot/main/install/install.sh | sh
  ```

  The script downloads the archive for your platform, checks it against the
  published `SHA256SUMS` **before unpacking**, and then hands off to the binary to
  install the rest of the stack — `localmind`, `localbox`, and `localbench` — at
  the same version. The tools are cut as a set and only tested together, so they
  are installed as a set; `localpilot update --all` re-runs it.

  Run inside a checkout the scripts still build that working tree, because a
  developer running the installer in their own clone means their code. `--binary`
  and `--from-source` force either mode.

- **Installed versions are now reachable from your shell.** Every train tool's
  executable is published into one directory (`~/.local/share/localx/bin`, or
  `%LOCALAPPDATA%\localx\bin`), which is the single entry to add to `PATH`.
  `update`, `version pin`, and `version rollback` refresh it, so switching
  versions takes effect where you type rather than only in `version list`.

- **`localpilot update` no longer needs a Rust toolchain.** It downloads the
  archive published for your platform, verifies it against the checksum in the
  release manifest, and only then unpacks it. Building from source stays
  available with `--from-source`, and is the automatic fallback on a platform
  with no published build.

  Each version installs into its own directory, so the running binary is never
  overwritten and an interrupted update leaves the previous version working. New
  `localpilot version list|pin|rollback` inspect and choose between installed
  versions — rollback is a rename, not a download.

  Releases now also carry **build provenance**, signed keylessly through Sigstore,
  so you can verify an archive came from this repository's build:
  `gh attestation verify <archive> --repo C0deGeek-dev/LocalPilot`. There is no
  signing key to trust. This is not OS-level code signing — macOS and Windows may
  still warn about an unidentified developer.

## v2.5.0 - 2026-07-27

Coordinated LocalX release.

- **Releases now ship a wider set of prebuilt binaries, verified.** Alongside the
  existing Linux x86-64, macOS Apple Silicon, and Windows x86-64 archives, a
  release now carries a **static musl** build that runs on any Linux regardless
  of glibc version, and a **Linux arm64** build. Each archive ships a SHA-256
  beside it and the release carries a `manifest.json` indexing what exists.

  Publishing happens once, only when every platform built, and refuses to run if
  one is missing — previously each platform attached its own archive, so a broken
  build produced a release that looked complete and was quietly missing a
  platform. The checksums prove an archive was not corrupted in transit; they do
  not prove who produced it, which needs signing.

- **Subagents: delegate a bounded task to an agent you declare in a file.** A
  `*.agent.yaml` under `.localpilot/agents/` (project) or `~/.localpilot/agents/`
  (everywhere) declares a name, a model, the tools the agent may use, which parts
  of the system prompt it wants, and its instructions. The model reaches them
  through a new `delegate` tool; `localpilot agents list|show` inspects them.

  An agent's tools are always a **subset of the calling session's** — the child's
  registry is filtered from the caller's own and its permission engine carries the
  caller's profile, so delegation changes who asks, never what is allowed. Agents
  nest one level deep, a child returns a bounded summary rather than its
  transcript, and every refusal is readable output that says what to do instead.
  A permission ask raised inside an agent is forwarded to you with the agent
  named, so you are never asked to approve a command you cannot place.

- **New `search_definitions` tool: find declarations, not lines.** Asking "where
  is this defined" through `search_text` returned every call site as a separate
  line and usually needed a follow-up read to find the one declaration among
  them. `search_definitions` resolves each match to its enclosing function, type,
  module, or test and returns that declaration's symbol path, signature, and
  location, with optional `language` and `kind` filters. Repeated matches inside
  one declaration collapse to a single hit with a count. Measured across this
  workspace a broad query returns 3–6× less output; a query that is already
  narrow does not improve, and the tool says so — `search_text` remains the right
  tool for prose, configuration, and "show me every matching line".

  It keeps no index or cache, so there is nothing to ingest and nothing to go
  stale, and it honours the same ignore files, workspace scoping, and permission
  decisions as the existing search tools.

- **An MCP server can be given its own environment, including credentials.** A
  server entry accepted only `command` and `args`, so a server needing a setting
  or an API key could only be configured by exporting the variable before
  LocalPilot started — outside the config file, outside the credential store, and
  invisible to `doctor`. `[mcp.servers.<name>.env]` now takes three deliberately
  distinguishable forms: a plain string for ordinary values,
  `{ credential = "alias" }` naming an entry in the credential store (the
  recommended path — the config holds only the alias), and `{ value = "..." }`
  for a credential written literally into a project-local, git-ignored file.
  Configure nothing and inheritance behaves exactly as before.

  New `localpilot credential set|list|delete` stores those named values beside
  provider keys but in a separate namespace, so `credential set openai` cannot
  overwrite what `localpilot login openai` stored — the separation is structural
  rather than a naming convention. Values are read from stdin, never taken as
  command-line arguments, never printed in full, and there is no command to
  reveal, export, or copy one afterwards. `login` / `logout` are unchanged, and
  credential files written by earlier versions still resolve.

  A referenced credential that is not stored now prevents that server from
  starting at all, so the failure stays a configuration error naming the variable
  and the alias rather than an obscure fault from a server that came up without
  the value it needed. `localpilot doctor` distinguishes command-unavailable,
  credential-missing, startup-failure, and connected, and reports the configured
  variable *names* — never values, in either its human or JSON output.

  Session tool discovery, designated research search, and the `doctor` probe now
  share one resolver and one spawn instead of each launching servers themselves.

  Finally, anything an MCP server sends back is stripped of the credentials that
  server was given. A server can read its own environment, so a credential could
  previously be returned through the handshake, the tool descriptions it
  advertises, a tool result, or a protocol error — and only tool output was
  covered, by pattern-based redaction that cannot match a value issued from the
  credential store. Filtering now happens at the transport, covering all four,
  before anything reaches the model, a transcript, stored output, or a log.
  Values shorter than 8 characters are left to pattern redaction, since matching
  a short string verbatim would corrupt ordinary text. This is defence in depth,
  not a containment boundary: a server that returns a credential encoded or split
  across fields defeats byte-for-byte matching, and the permission engine remains
  the actual boundary. Adding an environment grants no new tool permission.
  (ADR-0101, LocalHub#43.)

## v2.4.0 - 2026-07-26

Coordinated LocalX release.

- **A timed-out or stopped command no longer leaves its work running.** On Linux
  the process-tree reap was a silent no-op: `kill` was invoked as
  `kill -KILL -<group>`, which procps parses as two option words — it exits
  reporting success and signals nothing. So every `run_shell` that hit its
  timeout left the whole tree alive, still holding its ports, pipes, and memory
  for the rest of the session. The call now uses the explicit
  `kill -s KILL -- -<group>` form that actually reaches the process group.
  Separately, `run_background`'s `stop`, `/bg stop`, and session close only
  signalled the child they spawned, which for a shell-wrapped command is the
  wrapper: stopping a dev server killed the shell and orphaned the server. They
  now reap the whole group, *before* killing the child — descendants are found by
  walking links from the parent, so killing the parent first orphans them and the
  walk finds nothing. A regression test drives a real grandchild that outlives its
  parent and fails if the workload survives being stopped.
- **Research resolves search-provider redirect wrappers instead of discarding
  them** (ADR-0100, LocalHub#42). A 3xx no longer ends a candidate URL. The HTTP
  client's automatic redirect following stays off — no hop may bypass the
  allowlist or the audit log — and LocalPilot resolves each hop itself: a
  `Location` is required and resolved against the URL that produced it (so a
  relative target works), only `http`/`https` destinations are accepted, and each
  destination is re-gated by the same decision the first hop passed, through the
  same check the browser renderer uses. A destination needing confirmation stays
  blocked, and a cross-host hop to loopback, link-local, a private range, or an
  unspecified address is refused ahead of the allowlist so an open-web reach
  cannot become an SSRF channel (a host redirecting within itself inherits the
  permission it already had). Chains stop at five hops and cycles are detected;
  cooldown, pacing, timeouts, body bounds, redaction, and admission apply per
  hop. This is what makes an MCP search tool that returns attribution or grounding
  wrapper URLs useful — previously it could find the right source and still
  contribute no evidence. Evidence now records the **final** URL as its locator,
  keeping the proposed URL as provenance, and the retrieval account separates
  redirects *followed* from candidates that ended at one, with a distinct audit
  decision per outcome (`redirect-followed`, `redirect-blocked`,
  `redirect-malformed`, `redirect-cycle`, `redirect-depth-exceeded`) in place of
  the old single `redirect-not-followed`. No vendor host is special-cased.
- **Review-only skill discovery** (ADR-0099, LocalHub#41). `skills research [-g]
  <query>` (and `/skills research …`) discovers relevant skills — installed,
  available in a registered source, or in a newly found public GitHub repository —
  ranks them, and saves a review proposal to `.localpilot/skill-proposals.toml`
  without registering a source or installing a skill. `/research <topic>` runs the
  same lane automatically and adds a separate `Relevant skills` report section. Web
  discovery reuses the `[research.web]` egress (allowlist/disallowlist/audit/
  `--no-web`) with the official public GitHub repository-search API as the
  fresh-install fallback; a rate limit yields a partial result. Skill
  recommendations are never research findings or memory candidates; LocalMind's
  Skills tab reviews the proposals and delegates any mutation back to `skills …`.
- **Skill source repositories and managed installs** (ADR-0098, LocalHub#40).
  A curated way to pull advisory skills from public **HTTPS** Git repositories:
  `skills repo add|refresh|list|delete`, `skills available [query]`,
  `skills install [--repo <id>] <name>` / `--all`, and `skills delete <name>`,
  each available as both `localpilot skills …` and `/skills …` with identical
  behaviour. Sources are explicit cached commit snapshots (adding installs
  nothing; refresh is the only network update and is atomic); a source exposes one
  catalog root (`.localpilot/skills` › `.agents/skills` › `.claude/skills` ›
  `skills` › a root `SKILL.md`) and is rejected as a whole on an invalid or
  duplicate-named manifest. Managed installs copy the full package into
  `.localpilot/skills` (effective through the normal resolver), record provenance,
  never overwrite a same-scope skill, run nothing, and grant nothing; `--all` is
  all-or-nothing. `skills delete` removes only LocalPilot-installed skills and
  refuses hand-authored content. Management is user-only (never a model tool):
  project mutations need a trusted workspace, global mutations add a global-impact
  disclosure, and every network/write/delete discloses its impact and needs an
  interactive confirmation or `--yes`. `-g` selects the user-global scope.
- **A reusable skill can live once in your home directory** (ADR-0097,
  LocalHub#39). Skill discovery now reads a per-user global baseline
  (`~/.localpilot/skills`, `~/.agents/skills`) overlaid by the active project
  (`<project>/.localpilot/skills`, `<project>/.agents/skills`), resolved by the
  manifest `name` into one effective skill per name — project `.localpilot` ›
  project `.agents` › global `.localpilot` › global `.agents`. A winning
  definition replaces the shadowed one whole (never a field-level merge), so
  removing a project override reveals the unchanged global skill again with no
  reinstall. Resolution is enumeration-independent (precedence comes from the
  scope, not `read_dir` order). Workspace trust gates the *project* overlay only:
  global skills are user-controlled content and load regardless, while an
  untrusted project cannot shadow one with checked-in instructions. `skills
  list`/`show` report each effective skill's origin scope, and
  `skill_search`/`skill_load` load the same effective definition; loading stays
  read-only and grants nothing.
- **A UTF-8 BOM in a `SKILL.md` no longer hides every project skill**
  (ADR-0096, LocalHub#38). The manifest parser now strips one optional leading
  byte-order mark before checking for the `---` frontmatter delimiter (all other
  validation stays strict), so a file saved as "UTF-8 with BOM" loads normally.
  Discovery is also resilient: a malformed skill is skipped and reported (by
  path) as a warning rather than aborting the whole set, so one bad file never
  hides the valid ones. `localpilot skills list`/`show` surface the skipped
  entries. The repository's own `.agents/skills` files are normalised to UTF-8
  without a BOM.
- **Research can render JavaScript-only documentation in a headless system
  browser, inside the egress boundary** (LocalHub#37). Built under the optional
  `render-browser` feature, the renderer drives a discovered system
  Chromium/Chrome/Edge over the Chrome DevTools Protocol (no browser is bundled
  or downloaded) to recover a page's post-JavaScript content when a render
  signal fires. It stays strictly within the research boundary: every browser
  request — navigation, redirect, subresource, frame — is gated through the same
  `[research.web]` allowlist before it leaves the machine, http/https only,
  with an unconditional SSRF block on `localhost`/loopback/link-local/private
  addresses; the browser context is ephemeral and cookie-less; the render is
  time-bounded; and every request/block is audited content-free. Without the
  feature or a browser, research records an explicit "renderer unavailable"
  outcome and falls back to iframe recovery.
- **Research detects pages that need browser rendering and stops silently
  returning shell-only evidence** (LocalHub#37, first slice). A fetched page
  whose real content is missing from its initial HTML — an empty single-page-app
  mount, hydration-only markup, an iframe-only body, or a `Loading…` placeholder
  — is now recognised. Research recovers an allowlisted iframe's document through
  the ordinary gated fetch path (with the frame URL as its provenance), and when
  nothing can be recovered it records an explicit "needed rendering" outcome in
  the retrieval accounting and egress audit instead of counting the shell as
  complete. A new `[research.render].mode` (`auto` default, `off` kill switch,
  `always`) governs the behaviour; server-rendered pages are unaffected and
  never trigger detection. The JavaScript-executing browser renderer itself
  lands in the following slices.
- **Research keeps the topic as a contract through decomposition, search, and
  admission, and separates evidence relevance from candidate trust** (ADR-0094,
  LocalHub#36). The original topic is now passed to the relevance classifier
  alongside the sub-question, so a page that answers a generic sub-question but
  is about a different framework/engine is rejected unless the topic asks for a
  comparison. Decomposition is instructed to keep the topic's load-bearing
  constraints in every sub-question; a sub-question that drops them is re-scoped
  with the topic before its redacted query leaves the machine (and before the
  deterministic term-overlap fallback scores it), so a generic sub-question
  cannot silently become a generic web search. Review candidates now name both
  numbers — "evidence relevance 0.85, candidate trust 0.30" — so admitted
  evidence scoring 0.75–0.95 stays distinguishable instead of all collapsing to
  the low unreviewed-trust ceiling; the classifier's short reason is preserved
  in the retrieval accounting.
- Prism-served responses are no longer misreported as truncated streams: the
  Anthropic-dialect stream normalizer synthesizes a missing
  `content_block_start` and flushes held-back visible text before
  `content_block_stop`, while genuine EOFs still surface as truncations.
- **Research evidence passes an admission gate, and promotion can no longer
  write source dumps into memory** (ADR-0087, LocalHub#30/#24). Fetched web
  content is classified for relevance by an already-configured model
  (LocalMind `[inference]` chat first, the default provider second — no new
  model setting) right after reduction; a rejected page is recorded in the
  egress audit and never becomes a finding. Without a usable model, the
  coverage floor now also gates findings and candidates (withheld counts are
  disclosed as a retrieval note), and local knowledge hits are normalized
  relative to their query's best hit. Research candidates carry their
  concise statement and their full bounded source as separate fields: review
  still shows the complete evidence, but promotion writes only a
  reviewer-approved standalone lesson — an unedited excerpt (or a
  navigation-chrome statement) is refused with an actionable error until
  distilled. Legacy fused-body candidates promote unchanged.
- **`knowledge_search` results are structured locators the follow-up tools
  accept** (LocalHub#23). Every result now carries its id, source kind, path
  (with line range for file chunks), normalized relevance, snippet,
  approximate token cost, and an explicit fetchability marker — closing the
  layered-retrieval gap where `knowledge_expand`/`knowledge_fetch` demanded
  ids the search never emitted. Only ingest chunk ids are fetchable;
  accepted-memory, recent-session, and code-graph results say `not
  fetchable`, and passing one to the follow-up tools returns the reason
  instead of a silent miss.
- **The context pack ranks on one normalized relevance scale** (ADR-0086,
  LocalHub#22/#25/#26). Cross-source ranking no longer sums raw scores from
  incompatible scales: every candidate carries a bounded unit relevance
  (lexical sources normalized relative to their query's best hit, session
  facts scored by task overlap, fixed moderate values for graph rows), so
  source-quality/file-match/recency/confidence bonuses have measurable,
  bounded effects for every source. Reserves now require relevance — a
  below-floor candidate cannot claim its source's guaranteed budget (it
  still competes in the shared pool), and an unrelated recent session
  contributes zero entries instead of consuming 15% of the budget. The
  `knowledge_search` window is relevance-ordered over the selected pack and
  withholds below-floor entries rather than padding to `max_hits` (manual
  pins always render; zero results is an honest answer). Raw scores stay in
  the per-entry signal breakdown as diagnostics.
- **`doctor` and `memory status` explain the research-docs pipeline**
  (LocalHub#28). `localpilot doctor` gains a `research docs` line (and a
  `research_docs` JSON object) reporting how many research reports sit on
  disk, whether `[research] ingest_report` is enabled, and the LocalMind doc
  index's chunk/vector counts — so "report exists but ingestion is disabled",
  "ingestion enabled but nothing indexed", and "indexed without embeddings"
  are distinguishable states instead of one silent empty search.
  `localpilot memory status` reports the same doc chunk/vector counts beside
  the memory entry count.
- **Colliding MCP tool names remain usable without invalid provider requests.**
  Builtins and earlier registrations keep their names; a colliding MCP tool is
  advertised as `<server>_<tool>` while calls to its server retain the original
  remote name. If that prefixed name is also occupied, the later tool is skipped
  with a warning so duplicate function declarations never reach a provider.
- **Folder ingest now feeds the LocalMind UI Docs tab** (ADR-0082, LocalHub#18).
  `localpilot ingest run`/`refresh` (and the session-open background build)
  bridge the workspace's Markdown files into LocalMind's documentation index
  (`doc_chunk`), redacted like every persisted chunk, so `localmind ui` can
  browse and semantically search project docs without a separate
  `localmind ingest docs` invocation. Unchanged files are a no-op via a hash
  ledger, vanished files leave the index, and a doc-index failure never fails
  the run. Opt out with `[ingest] docs_index = false`.
- **Harness intake can gate on a guidance score** (ADR-0081, opt-in).
  With `[harness.guidance] enabled = true` (or `--guidance` per run),
  `localpilot harness intake` first has the model enumerate the idea's
  decision axes — resolved (quoting the idea) or not specified — and computes
  a deterministic score (resolved ÷ total). Below the configurable threshold
  intake pauses instead of writing a brief that encodes guesses: on a
  terminal it asks the open questions on stdin (empty answer delegates that
  axis; answers fold into the idea as explicit user decisions), on a
  non-terminal it emits a structured `needs_guidance` JSON report and writes
  no brief; `--assume-judgment` proceeds with the delegation recorded. Axes,
  score, questions, answers, and delegation land in
  `.localpilot/intake.jsonl`. The score is an inspectable signal — an axis
  the model never lists cannot count against it — never proof the idea is
  fully specified.
- **Provider request timeouts now bound silence, not total duration**
  (ADR-0080). `request_timeout_secs` is a stall window — the longest
  tolerated quiet spell while a response is open (to the first byte, then
  between stream chunks) — so a slow-but-streaming local server is never cut
  off mid-response at a hard deadline that then read as a server crash. A
  genuinely silent server now stops the turn immediately with guidance
  (check GPU offload, or raise `request_timeout_secs`) instead of burning
  retries that restarted prompt processing from zero. Bound total turn time
  with `[harness] turn_timeout_secs`.
- **Chat `/research` copy reports the real egress state**. Entering research
  mode no longer claims "web off": the notice reflects the configured
  `[research.web]` state (ADR-0076 disclosure), and the TUI mode/picker
  descriptions match.
- **Research depth is configurable and progress is visible**. New `[research]`
  keys — `max_rounds` (default 3), `per_source_evidence` (5),
  `max_total_evidence` (120), `time_budget_secs` (unset) — feed the retrieval
  loop's bounds, with per-run flag overrides on the subcommand: `--rounds`,
  `--max-questions`, `--time-budget`, and `--quick` (single-pass). Round
  summaries now stream live as each round completes instead of printing at
  the end, the report gains a per-question **Coverage** table (verdict,
  evidence, corroborations, origins), and interactive `/research` Ctrl+C now
  asks the loop to stop at the next boundary and posts the partial report —
  coverage-so-far instead of nothing.
- **Research evidence is deduplicated, diversity-capped, and honestly
  scored** (ADR-0079). Near-duplicate snippets fold into one (the
  duplicate's provenance is kept on the survivor and still counts as an
  independent origin), no single origin can saturate a question once others
  are answering (soft cap, 3 per question per origin), and web evidence is
  scored by content-term overlap with the sub-question instead of a flat
  constant — an off-topic page can no longer read as relevant. Every fold,
  drop, cap, or early stop is reported in a new "Retrieval notes" section
  instead of happening silently. Web fetching is also polite now: repeat
  visits to a host are paced by its own response time, and a 429/5xx cools
  that host down for the rest of the run (audited as `host-cooldown`).
- **Research is now multi-round and coverage-driven** (ADR-0078). Instead of
  one gather per sub-question, the loop scores per-question coverage
  deterministically (relevance floor + distinct-origin independence) and
  re-queries uncovered questions across rounds — retrying the original
  question, adding a drift-guarded pseudo-relevance reformulation, and
  widening retrieval depth — until everything is covered, a round finds
  nothing new, or the round/evidence/time budget is hit. Reports and both
  research surfaces now show per-round progress lines and a coverage summary
  (covered/weak/open), and "open questions" are only the questions that
  stayed empty after follow-up retrieval actually tried.
- **Research can use real web search via designated MCP tools** (ADR-0077).
  Name `(server, tool)` pairs under `[research.mcp] tools` (e.g.
  `tools = [{ server = "search", tool = "search" }]` referencing
  `[mcp.servers.search]`) and web research calls them per sub-question as
  candidate-URL proposers — replacing model-guessed URLs with search results.
  Proposals are leads only: extracted URLs pass the same
  allowlist/disallowlist gate, bounded no-redirect fetch, and audit as
  before, each search call is itself audited with the redacted query, and a
  tool that errors, times out, or rate-limits is skipped without failing the
  run. Nothing is consulted unless explicitly designated. Search works with
  or without a chat model configured.
- **Web research is now on by default** (ADR-0076). Research cannot rely on a
  small local model's parametric memory, so `[research.web].enabled` defaults
  to `true` with open-web reach (an unset allowlist now means `["*"]`), and
  the interactive `/research` surface runs the same web-enabled path as the
  subcommand. Every web-active run still prints the egress disclosure first,
  audits every request, sends only the redacted sub-question off-machine,
  and never follows redirects; `disallowlist` still beats the allowlist.
  New `--no-web` flag skips web for one run; `[research.web].enabled = false`
  remains the absolute kill switch no flag can override; `--web` is now a
  compatibility no-op. **Migration**: an explicitly written `allowlist = []`
  keeps its old meaning (nothing is fetched); users who relied on the old
  default-off posture should set `enabled = false` or pass `--no-web`.
- Web research findings read as prose, not raw HTML. A fetched page used to
  become evidence as its raw markup: a naive tag strip left inline
  `<script>`/`<style>` bodies behind as "junk", and the length budget was
  spent on chrome, so both the finding and its evidence block showed truncated
  page source instead of content. Fetched HTML is now reduced to readable text
  at gather time — whole non-content elements (`script`, `style`, `head`,
  `nav`, `footer`, …) are dropped body-and-all, block tags become line breaks,
  remaining tags are stripped, and common entities are decoded. Gated on the
  response `Content-Type` (with a marker sniff when the server sends none), so
  plain-text, Markdown, and JSON bodies are still kept verbatim. The same
  reducer now backs the excerpt/`Sources:` sanitize pass, so a code/HTML blob
  from any source distils cleanly. Extends ADR-0067.
- `localpilot research` ranks and scores results honestly. A near-empty
  project could surface an unrelated file (e.g. `.idea/modules.xml`) as a
  "finding" purely because one incidental word prefix-matched in a big OR
  query, labelled with a confidence that was actually a hardcoded flat prior
  rather than a measure of match quality. Fixed: `.idea`, `.vscode`, `.vs`,
  `.settings`, and `.fleet` are now excluded from ingestion by default
  (existing indexes need `localpilot ingest rebuild` to drop stale chunks);
  a term-coverage floor in LocalMind's shared search path now requires a
  multi-term query to actually match several of its terms, not just one;
  and research finding/candidate confidence is now derived from each
  evidence's own relevance instead of a flat constant. `--web` also now
  prints an explicit note when it silently contributed no evidence, instead
  of leaving a spurious local match as the only visible result.
- `localpilot research` can index its report into LocalMind. A new opt-in
  `[research] ingest_report` (default off) also ingests the written report into
  LocalMind's documentation index (`doc_chunk`), so research output is
  semantically searchable and shows up in the LocalMind UI — reusing the
  `localmind ingest docs` chunker in-process. Best-effort and idempotent; the
  manual `localmind ingest docs .localpilot/research` remains available.
- `/research` findings reach the review queue again. A recent change made
  research candidates that were reduced to a source excerpt "report-only", but
  because research synthesis is heuristic (every finding is a gathered excerpt)
  that silently enqueued zero candidates for the common case, so nothing showed
  up in LocalMind's review UI. A backed research finding is now enqueued as a
  review-gated candidate carrying its distilled one-line statement (the raw
  source blob still stays in the written report only). See ADR-0072.
- **Out-of-workspace reads are grantable instead of a dead end** (ADR-0070).
  The `bypass` profile now asks for an out-of-workspace path interactively
  instead of hard-denying (it was weaker than `default`); a new
  `[permissions] extra_read_roots` gives standing read-only grants honored in
  every profile and non-interactively (writes keep the hard workspace
  boundary, secret-like reads keep their gate, bad entries are reported and
  skipped); and a new `unrestricted` profile (`--permission unrestricted`,
  `/unrestricted`, or config) approves everything with no prompts — never the
  default, surfaced in the footer in the strongest warning style, redaction
  and logging stay on. An out-of-workspace denial now names the target and
  all three remedies in the model-visible error.
- Permission profile slash commands (`/default`, `/relaxed`, `/bypass`,
  `/unrestricted`) now apply mid-turn (ADR-0071). The permission engine sits
  behind a shared, swappable handle snapshotted per tool call, so a switch
  takes effect from the running turn's next tool call instead of waiting for
  the turn to finish; the idle path writes through the same handle so the two
  paths cannot diverge.
- Quitting no longer looks like a hang: each slow close-out learning stage
  (model-backed lesson extraction, then the bounded code-graph reindex) runs
  under a progress line on stderr — spinner-animated on a TTY and cleared so
  the stage summary prints on a clean row, printed once on a non-TTY so
  captured logs stay clean — instead of silence until it finishes.
- Permission prompts describe the actual risk. An in-workspace read or write
  that asks only because the session is untrusted (the default-profile floor)
  now reads "read a file" / "write a file" instead of falsely claiming
  "read outside the workspace"; out-of-workspace writes now say so. One
  shared label serves the TUI and every wire adapter.
- A driven session learns from its driver: corrections made over
  `localpilot mcp serve` — steers, cancellations, permission denials — are
  recorded as `driver_intervention` events in the session event log (named
  after the client from the MCP handshake) and offered on disconnect as
  review-gated lesson candidates labelled `driver-intervention`, so a
  frontier coach's redirects can become promoted memory after human review.
  Approvals stay event-log-only; candidates are capped per session. See
  [docs/localmind-integration.md](docs/localmind-integration.md#driver-interventions-ride-the-same-bridge).
- Harness scorecards carry the shared contract's new `interventions` field:
  the process block counts the `driver_intervention` events an `mcp serve`
  coach recorded on the session log, so a coached run's scorecard reports how
  much external steering it took (an undriven run reports zero).
- New `localpilot mcp serve`: serve the session runtime as an MCP server
  (protocol 2025-06-18) on stdio, so an MCP client — an agent host like
  Claude Code or Codex — can drive and steer a session through tools:
  `prompt` (with mid-turn `steer`/`follow_up` dispositions), `cancel`,
  `status`, `transcript`, a cursor-paged `events` feed with a bounded wait,
  and `reply_permission`. Permission decisions stay in the engine; an
  unanswered ask is denied, and `--no-approvals` withholds the reply tool for
  watch-and-steer coaching. Supports `--continue`/`--resume` like `rpc`. See
  [docs/embedding.md](docs/embedding.md#mcp-over-stdio).
- RPC: `localpilot rpc` accepts `--continue` (most recent session in the
  workspace) and `--resume <id-or-name>`, matching `chat`, so a headless
  driver can pick an earlier session back up across process restarts. The
  `hello` reply reports the resumed session's id; the current permission
  profile and trust state apply, never the resumed log's. See
  [docs/embedding.md](docs/embedding.md#rpc-over-stdio).
- Install: `install.ps1`/`install.sh` keep LocalMind pinned to its tested
  release commit for a release build of LocalPilot, but a dev build (working
  tree not exactly on a clean version tag) now fetches and checks out
  LocalMind's latest `main` instead, so iterating on both repos together
  doesn't get stuck on a stale pinned snapshot. See
  [docs/localmind-integration.md](docs/localmind-integration.md#pin-policy-pinned-for-releases-floating-for-dev-builds).
- Chat: Ctrl+C is now staged like a shell. With a prompt typed (or a slash /
  `@`-mention autocomplete open), the first Ctrl+C clears the composer and
  dismisses the overlay; a second Ctrl+C on an empty composer quits. On an empty
  composer it quits right away. (Esc still quits immediately.)
- Sessions can be named and resumed by name. In `chat`, `/name <text>` (alias
  `/rename <text>`) names the current conversation; the name shows in the header,
  the status line, and beside the id in `/sessions` and `session list`. Resume by
  that name anywhere an id is accepted — `chat --resume <name>` (with a new
  `--continue` for the most recent session), `print --resume <name>`, and
  `session resume <name>` — no flag needed to tell a name from an id, since an id
  is a UUID. `session name <id|name> <new-name>` names or renames from the shell.
  Names are unique per workspace and stored in the session index, not the
  transcript.
- Chat: pasting an image works more reliably. An explicit paste re-resolves the
  provider's vision capability (config > probe) before refusing — catching a
  vision server that came up after startup — and a clipboard read that fails for
  any reason other than "no image present" now always shows a notice instead of
  doing nothing silently. When the model still isn't known to accept images, the
  notice names both ways to enable it (`supports_vision` or `[discovery]
  vision_probe`).
- The agent now avoids dumping a whole project into one giant file: the always-on
  prompt steers it to split a large implementation into smaller modular files,
  and `write_file` refuses a single payload over a soft 64 KiB limit — steering
  to split or to use `append_file` — so an oversized call that would be truncated
  in transit is prevented, not just recovered from (complements ADR-0038).
- Research findings are now concise claims, not pasted source chunks. A finding
  whose text is a code/HTML blob (or is over-long) is reduced to a short,
  single-line excerpt and its raw text is carried separately as evidence,
  rendered in a fenced block that can't break the report layout. This also stops
  raw blobs from leaking into enqueued memory candidates.
- Research web egress: `[research.web].allowlist` now accepts `*` (all hosts)
  and `*.example.com` (domain + subdomains), and a new `disallowlist` blocks
  specific domains even when the allowlist would permit them (disallow is
  checked first and wins). Lets you allow broad access while carving out
  specific domains. Fail-closed defaults are unchanged.
- `learning review list` is now readable: each row leads with a bracketed id
  and category and the body is shown as a single-line snippet (long bodies are
  truncated); `review show <id>` still prints the full entry.
- Chat: `/research` now appears in the slash-command autocomplete list.
- Chat: Ctrl+C exits the app even while a slash command is being typed; the
  autocomplete overlay no longer captures the global quit key (the `@`-mention
  picker is fixed the same way).
- The embedded LocalMind engine advanced to current main, bringing the
  documentation index and semantic doc search, the cross-device sync
  foundation (`sync_meta`), the store-level embed flag the folder-ingest
  bridge relies on, and the UI/store walk-up resolution into the bundled
  copy.
- Fixed a `--features tui` build break (a borrow conflict in the research
  prompt output capture) that plain `cargo check` missed.

## v2.3.0 - 2026-07-07

Coordinated LocalX release.

- The harness spec's discard/reset recovery rung is implemented (ADR-0066):
  a rule set to the new `discard` severity (`[harness.rules]`, e.g.
  `quality_gate = "discard"`) abandons a failed attempt and restores the
  working tree to committed state before the fresh attempt, instead of
  iterating in place. Off by default; the Retry-only ladder is unchanged
  without the config.
- `verify_before_done` (and `verify_command`) are honored in interactive chat
  and the rpc wire client, not only `session`/`eval` — a parity test now pins
  the harness config keys across all three entry points.
- `login` no longer stores a key the provider actively rejected; the error
  names the `--no-verify` override for gateways and offline setups (a
  network/validation failure still stores with a warning, unchanged).
- A quota pause-marker write failure is logged instead of silently swallowed
  (a later `resume` cannot see a pause window that was never persisted).
- Docs: SECURITY.md and the historical release plan no longer name moving
  version literals; the architecture doc gains the missing
  `localpilot-selfreview` and `localpilot-verify` crate sections; the README
  session verb list matches the CLI (`prune`, not `fork`).
- Memory-injection retrieval honors LocalMind's `[retrieval] rerank` /
  `rerank_window` keys: with rerank opted in and an embedding endpoint
  configured, the top keyword candidates are reordered by the same
  stored-vector cosines the relevance gate already computes (ADR-0065,
  engine contract D-LM-0026). Default off; the injected order is
  byte-identical when off.
- The embedded LocalMind engine was advanced, bringing its SQLite
  concurrency pragmas (WAL + busy timeout at every open — the session and
  the standalone CLI share one database file) and `status`/`eval` CLI
  fixes into the bundled copy.

## v2.2.0 - 2026-07-06

Coordinated LocalX release.

- Interactive-session hardening: child processes and the terminal are now
  isolated from each other so a session can no longer freeze, lose Ctrl+C, or
  have its display corrupted.
  - **Child processes never take the interactive stdin or console.** Every child
    spawned while the TUI may own the terminal — `run_shell` and its subtree,
    background processes, MCP servers, and the stream-editor — gets a null stdin
    (a child that reads stdin was consuming the TUI's keystrokes, including the
    Ctrl+C key event raw mode depends on) and is detached from the console: on
    Windows its own invisible console via `CREATE_NO_WINDOW` (a shared console
    let any child or grandchild read `CONIN$` or re-cook the console mode), on
    Unix a non-foreground process group so a direct `/dev/tty` read gets
    SIGTTIN. Pinned by `spawn_invariants` source tests.
  - **All UI text is scrubbed of terminal-control bytes before it can render.**
    A degenerating local model's deltas, colored tool output, an ANSI-laden
    notice, or a hostile update tag could previously reach the terminal raw and
    flip its charset/wrap/keyboard-protocol modes out from under the TUI. Every
    `UiEvent` text payload is now stripped of C0/C1 controls and whole ANSI
    CSI/OSC sequences; the streaming path carries an incomplete trailing escape
    across deltas (bounded) so a sequence split over two deltas is still
    swallowed whole. Pastes route through the same scrub.
  - The `chat` TUI no longer installs the default terminal log subscriber while
    it owns the terminal, so a mid-session tracing event can't print raw lines
    into the inline viewport (file logging via `LOCALPILOT_LOG` is unaffected).
  - A panic under the event loop now restores the terminal (raw mode, keyboard
    enhancement flags, bracketed paste) before the panic message prints, and a
    launch-banner failure falls through to terminal teardown instead of leaving
    the shell raw.
  - Resuming a session replays the tail of its conversation into the transcript
    instead of showing a blank screen; `/compact` and `/research` (and
    research-mode prompts) run through the event pump so the UI stays live and
    Ctrl+C cancels them; session close-out now learns from the session the user
    actually ended in after `/new`, `/continue`, or `/fork`.
  - Bumped `localx-eval-core` to the revision that isolates gated-check children
    from the host terminal (the same stdin-inheritance class of bug in the eval
    `CheckRunner`).

- Removed three harness rules that were declared and unit-tested but never
  evaluated on any live path: `workspace_boundary`, `secret_file_guard`, and
  `test_first_when_configured`. Workspace containment and secret-file protection
  are enforced solely by the permission engine at the tool-dispatch choke-point
  (`dispatch_gated → PermissionEngine::decide`) on every profile including
  `bypass` — the rules mirrored that boundary without ever firing, so two of them
  carried a misleading `critical` flag. Their now-orphaned `RuleContext` fields
  and the unused `pre_edit` trigger were removed with them. No enforcement
  changes: the permission engine is unchanged. The harness spec's Runtime-status
  note now states plainly that these properties are the permission engine's, not
  the rule engine's.

## v2.1.5 - 2026-07-04

Coordinated LocalX release.

## v2.1.4 - 2026-07-04

Coordinated LocalX release.

## v2.1.3 - 2026-07-03

Coordinated LocalX release.

- The harness step-completion gate no longer dead-locks its own commit. The
  `progress_updated` rule was made runtime-active but kept its `block` default,
  so once the gate re-read `PROGRESS.md` it refused to commit any step the model
  had not already ticked — even though the harness ticks `PROGRESS.md` itself as
  it commits. The rule is now advisory (`warn`) by default (still configurable to
  `block`), restoring the commit-and-tick flow.

## v2.1.2 - 2026-07-03

Coordinated LocalX release.

- The interactive TUI build compiles again. `localpilot-cli`'s `tui`-gated
  modules call `tracing`, but only `tracing-subscriber` was declared, so the
  release build (`--features tui,learning`) had failed since 2.1.0 — the v2.1.0
  and v2.1.1 LocalPilot release artifacts never built. Declaring the `tracing`
  dependency restores it (the trust-gate fix below now reaches a published
  release).

## v2.1.1 - 2026-07-03

Coordinated LocalX release.

- The first-run "Trust this folder?" prompt is no longer clipped: the inline
  live region now grows to fit a modal gate (the trust prompt or a tool
  approval) so its `[y]/[n]` choice line is always visible, instead of falling
  below a fixed-height band. Streaming keeps the fixed band, so a per-token
  redraw never resizes the viewport.

## v2.1.0 - 2026-07-03

Coordinated LocalX release.

- Research web egress no longer follows HTTP redirects: a 3xx is treated as a
  miss and audited, so an allowlisted host cannot bounce a fetch to an
  off-allowlist destination.
- The headless completion gate now evaluates the progress rule against the real
  `PROGRESS.md` — it flags a step claimed done but not ticked, instead of always
  passing.
- Silent failures on the live session path now warn: a failed workspace-trust
  persist (which would otherwise re-prompt every session) and a failed
  background project-knowledge index build (which would otherwise make
  `knowledge_search` return nothing/stale results with no cause).
- Docs: the harness spec now states which baseline rules are runtime-active vs
  declared-only (workspace containment and secret-file reads are enforced by the
  permission engine); alpha-era wording removed from the user docs.
- Internal: removed dead public API with no callers.

## v2.0.2 - 2026-07-02

Coordinated LocalX release.

- **Exiting the REPL no longer waits for background work.** The
  first-session knowledge ingest runs detached; the runtime previously
  waited for it on shutdown, so quitting hung after the closeout line
  until the walk finished. Interrupted ingests resume on the next
  session open.
- **CI integration suites exec the prebuilt test binary** instead of
  `cargo run` per invocation (a nested-cargo build-lock hang killed the
  Linux test job on every run since June 27; Windows intermittently
  failed replacing the running executable).
- **Supply-chain gate healed**: the first-party `localx-llama` git tier
  is allow-listed with its lockstep-pin justification, `anyhow` is
  pinned to the patched 1.0.103 (RUSTSEC-2026-0190), and `quinn-proto`
  to 0.11.15 (RUSTSEC-2026-0185).

## v2.0.1 - 2026-07-02

Coordinated LocalX release.

## v2.0.0 - 2026-07-02

Coordinated LocalX release.

- **The eval primitives moved to the shared `localx-eval-core` crate.** The
  capability-scorecard wire contract, discipline metrics, blinded judge core,
  ablation, gate-mediated check runner, and verify-command detection now live
  in the public `localx-llama` repository (consumed as a rev-pinned git
  dependency) so LocalBench can grade against the same contract. LocalPilot's
  public API is unchanged — host-bound adapters re-export the shared names.
  Recorded as ADR-0062; ADR-0063 and ADR-0064 record the ecosystem's
  in-process no-think filter and native TUI doctrine.

## v1.2.1 - 2026-07-01

Coordinated LocalX release.

- **The default REPL honours the configured `[permissions] profile`.** `localpilot`
  with no subcommand (the interactive REPL) previously always ran with the
  `Default` profile, ignoring `[permissions] profile = "bypass"` in config. It now
  resolves the profile from config, so a project (or LocalBox's bypass opt-in) that
  asked for bypass actually runs bypassed instead of prompting per action.

## v1.2.0 - 2026-06-30

Coordinated LocalX release.

- **Vision (image input) is a resolved per-provider capability (ADR-0061).**
  LocalPilot no longer assumes every local OpenAI-compatible server is text-only.
  A model's vision support resolves in precedence **config > probe > false**: a new
  per-provider `supports_vision` flag (user-set, or auto-written by LocalBox when it
  loads a multimodal projector) wins; otherwise a best-effort, **read-only** probe
  of a local llama.cpp server's documented `GET /props` `modalities.vision` (no
  model inference; toggleable via `[discovery] vision_probe`, default on; an
  unreachable/signal-less server is treated as unknown, never a false claim);
  otherwise text-only. The OpenAI adapter's image-input gate becomes "official API
  **or** vision resolved true", so an undeclared provider is byte-identical to
  before. `doctor` reports the declared capability and `localpilot models` the full
  resolved capability and its source; the interactive image-attach preflight now
  refuses with actionable guidance (how to declare `supports_vision`) instead of
  sending an image blind. No `GET /v1/models` augmentation and no active trial-image
  probe. See `docs/04-provider-contract.md` §Vision and `docs/configuration.md`.

- **New `/research` mode and `localpilot research` subcommand (ADR-0060).** A
  bounded research loop decomposes a topic into sub-questions, gathers evidence
  across local sources (ingested knowledge + accepted memory), cross-checks each
  finding against its evidence, and produces both a redacted Markdown report and
  **review-gated** memory candidates (never written to accepted memory). It is
  reachable interactively (`/research <topic>` one-shot; bare `/research` enters a
  persistent research mode) and headlessly (`localpilot research <topic>`, with
  `--no-report`/`--no-memory`). When a provider and model are configured the model
  decomposes the topic; synthesis stays grounded in gathered evidence so a finding
  is always backed. The loop lives in a new host-neutral `localpilot-research`
  crate. **Web research is off by default** and reachable only via the headless
  `localpilot research --web` opt-in, which prints an egress disclosure, fetches
  only allowlisted domains (others are skipped and logged), sends only the redacted
  sub-question, and audits every request; `[research.web] enabled = false` is the
  kill switch. Configure under `[research]`; see `docs/configuration.md` and
  `docs/07-security-and-privacy.md`.

- **Outcome-aware down-weight wired to the uplift eval (ADR-0046/ADR-0059).** The
  engine's reasoned route-to-review flag was built but never wired to an outcome
  signal. It is now wired to the uplift A/B eval (not a live turn — one turn is too
  weak a signal): when an arm that injected a set of lessons under-performs its
  control, those lessons are routed to review (never deleted) for a human to
  re-judge, joined by the per-turn `memories_used` audit. Off by default
  (`[memory] outcome_downweight`); only `memory`-layer ids are eligible; reversible.

- **Semantic relevance gate at memory injection (ADR-0059).** Accepted-memory
  injection was gated only by keyword bm25 score (unnormalized, not portably
  tightenable), so a same-language but off-topic lesson could inject into an
  unrelated task and mislead the model (the negative transfer seen in the v1.1.0
  sweep). The injection layer now embeds the prompt once per turn and scores each
  keyword candidate by normalized cosine over the stored vectors, gating any hit
  below `[memory] injection_min_cosine` (default `0.6`; `0.0` disables). Because
  cosine is normalized it ships **default-on**, but it is **best-effort**: with no
  embedding endpoint (or an unembedded lesson) the hit carries no cosine and is
  injected exactly as on the keyword path — a no-embed run is byte-identical. The
  keyword search stays the candidate floor; cosine only re-filters. Reuses the
  engine's `embed_query` + global-aware `vector_search`. See
  `docs/configuration.md`.

## v1.1.0 - 2026-06-29

Coordinated LocalX release.

- **`localpilot eval` verifies the build before finishing, by default.** The
  verify-before-done gate is now **on by default for `eval`** (opt out with
  `eval --no-verify`, which reproduces the prior behaviour byte-for-byte), so a
  benchmark measures compiled+tested solves instead of code the model never
  built. Interactive and `print` turns are unchanged (the `[harness]
  verify_before_done` config default stays `false`). Stack detection gains a
  C++ branch: a workspace with C++ sources at the root (a CMake project or a
  bare exercism layout) is compile-checked with an artifact-free
  `g++ -std=c++17 -I. -fsyntax-only <sources>` — catching "it never compiled"
  without writing build artifacts into the captured diff. When the gate is on
  but no target is detected, a warning makes the un-verified finalize visible.
  The gate runs in the workspace's de-verbatim cwd (see above), so its build
  command no longer ran in a fallback directory on Windows. The legacy
  `--verify` flag is accepted but redundant.
- **Edit tools tolerate indentation drift and guide a failed edit.** `edit_file`,
  `multi_edit`, and `apply_patch` now share one anchored matcher: an exact unique
  match first, then a single leading-indentation-tolerant rung that applies only
  on a *unique* block whose indentation differs by one consistent whitespace
  prefix (re-indenting the replacement to the file), then a guiding error — the
  match count for an ambiguous edit, or the nearest existing line plus a re-read
  hint for a not-found one — instead of a bare "old_text was not found". An empty
  or identical-to-`new_text` `old_text` is rejected. Matching stays anchored,
  never fuzzy (no best-guess location); CRLF handling and `multi_edit`/
  `apply_patch` atomicity are unchanged. This cuts the "model gives up and
  rewrites the whole file" failure when its `old_text` indentation is slightly off.
- **The Windows shell prefers PowerShell 7 (`pwsh`), so `&&` chains work.** A
  `run_shell` `command` string runs through `pwsh` when it is on PATH, falling
  back to `powershell.exe` (Windows PowerShell 5.1) otherwise. `pwsh` supports
  the `&&`/`||` chain operators that 5.1 lacks, so a chained command
  (`cargo build && cargo test`) runs as written instead of erroring — which is
  what taught the learning corpus junk "PowerShell doesn't support `&&`" lessons.
  Detection is cached; it is *prefer*, not *require* (a host without `pwsh` still
  works with `;`). A timed-out command's whole process tree is killed
  (`taskkill /T /F`; a process-group `kill` on Unix), confirmed by test, so a
  hung build's grandchildren (`make`→`cc1`, `gradle`→daemon) never orphan.
- **Child processes run in the workspace on Windows, not a fallback directory.**
  The sandbox canonicalizes the workspace root to a verbatim extended-length path
  (`\\?\…`); handed to a child process as its working directory, a launched shell
  could not use it (cmd fell back to `C:\Windows`, PowerShell resolved relative
  paths against a broken `$PWD`), so every model-issued build/test command ran
  *outside* the workspace and failed. The shell, git, background, and
  verify-before-done child processes now spawn in a de-verbatim equivalent of the
  same directory (`Workspace::process_dir`, via `dunce`), while the verbatim
  containment root and its `starts_with` boundary are unchanged. Windows/Linux/
  macOS parity; no behaviour change off Windows.
- **Ingest keyword retrieval ranks by FTS bm25, and short query terms match whole
  tokens.** `knowledge_search`'s keyword tier now ranks by the FTS index's own
  **bm25** score (IDF-weighted, so a common token like `and` ranks far below a
  rare one), with the file-path column weighted above the body — replacing the old
  flat term-count + substring path bonus. Query terms of 3+ characters still match
  as prefixes (`pars` → `parser`); shorter terms match a whole token exactly, so
  `an` no longer matches `and` (and `do` no longer matches `docker`). This is a
  deliberate ranking change (ADR-0057, refining ADR-0025) — it reorders some
  results by design; the hybrid keyword-floor/vector blend shape is unchanged.

- **`knowledge_search` is hybrid keyword+vector retrieval when embeddings are
  configured.** With an embedding model set (and reachable), the query is embedded
  and the cosine-nearest chunk vectors are blended into the keyword results, so a
  semantically-relevant chunk the keyword query missed is recalled. Keyword
  (term-match) hits stay the **floor** — a keyword hit always ranks above a
  vector-only hit, so a strong keyword hit always surfaces; cosine only
  sub-orders. With no embedding model, or when the endpoint is unreachable, the
  result is **byte-identical** to the prior keyword-only ranking (a bounded vector
  window keeps the pass cheap).

- **Ingested chunks are embedded on ingest (best-effort, opt-in) into a chunk
  vector index.** When an embedding model is configured (the same
  `[inference]` embedding gate accepted-memory embedding uses — the local CPU
  embed server), each ingested chunk is embedded into a new rebuildable
  `ingest_chunk_vectors` table (schema v4, mirroring the accepted-memory
  `vector_index` shape). It is **best-effort**: an unchanged chunk is not
  re-embedded (content-fingerprinted), a down/unconfigured endpoint writes no
  vectors and never fails ingest, and chunk vectors are dropped with their chunks.
  With no embedding model configured this is a no-op, so ingest stays exactly the
  keyword path. `ingest run`/`refresh` report `embedded: N of M chunks` when
  embeddings are active. New `[ingest] embed_chunks` (default `true`) opts out of
  the per-chunk ingest embedding cost while keeping accepted-memory embeddings.

- **Ingested folder knowledge is language-tagged and `knowledge_search` filters
  to the workspace language.** Each ingested chunk now records its file's
  programming language (reusing LocalMind's `language_for_extension` map — the
  same one accepted-memory tagging uses), and `knowledge_search` filters hits to
  the workspace's dominant language (via `detect_workspace_language`), excluding
  off-language chunks while keeping language-neutral (`NULL`-tagged, e.g. docs)
  chunks eligible. A docs-only or mixed workspace detects no dominant language and
  applies no filter, so keyword retrieval stays byte-identical to before. The
  chunk store migrates additively (schema v3, nullable `language` column;
  pre-existing chunks read as untagged until re-ingested).

- **Accepted memory now has a proactive lifecycle: usage tracking + a freshness
  pass + an operator surface.** A memory's hit count is bumped when it is injected
  into a turn (best-effort, post-turn, off the retrieval path), so dead weight and
  high-value lessons are both visible. New `localpilot learning freshness` flags
  stale / never-retrieved / version-sensitive accepted memory **for review** — by
  age, never-retrieved-after-a-grace, and a version-sensitive heuristic, across the
  project and global stores (`--scope project|global|both`); it is **dry-run by
  default** (`--apply` writes), bounded by a per-run cap, and **never deletes** — a
  flagged lesson is resolved through the existing `learning review` / `memory
  delete` path. `localpilot learning lifecycle` lists the queues (flagged,
  never-retrieved, most-used, contradicted). Both honour `--format human|json`.

- **Optional source re-validation (`localpilot learning revalidate`, opt-in,
  default-off).** Asks the configured local model whether version-sensitive
  accepted lessons are still current and flags "no longer true" ones **for
  review** — never deletes. It is **network-touching and disclosed**: a preview
  (no `--apply`) counts candidates **offline and contacts nothing**; only
  `--apply` contacts the model (egress is disclosed on stderr). The offline
  `learning freshness` pass needs no model and stays the default; this deeper
  check is opportunistic.

- **`edit_file`/`multi_edit`/`apply_patch` match across CRLF/LF line endings.**
  The edit tools matched `old_text` against the raw file bytes, so a model that
  emits `old_text` with `\n` could not edit a CRLF-stored file — every attempt
  failed "old_text was not found", pushing the model to give up and rewrite the
  whole file (and to keep re-learning that workaround as a lesson). Matching now
  runs on a line-ending-normalized form; the file's original CRLF/LF style is
  preserved on write.

- **Injected memory's language filter now also catches idiom-named lessons.** A
  lesson learned in a language but named only by idiom (a Go `sort.Strings`
  pattern) is tagged with the session's language at promotion (LocalMind), so the
  workspace-language injection filter excludes it from other languages instead of
  leaking it as noise.

- **Injected memory is filtered by the workspace language.** The session's
  dominant language (a bounded, cached scan at session start) is pushed into
  accepted-memory retrieval, so a lesson clearly about another language is
  excluded inside LocalMind's query (schema v7) rather than retrieved and
  dropped afterward — a Python idiom no longer lands in a Rust task and wastes
  the injection budget. A lesson that names no single language stays eligible
  everywhere. Opt out with `[memory] injection_language_filter = false`. The
  extension→language table now lives in LocalMind, shared with the stored lesson
  tag, so the workspace signal and the tag cannot drift.

- **Learning is on by default (`localpilot eval` stays clean-room).** LocalMind
  learning now defaults **on** (D-LM-0019), so interactive and agentic runs
  accumulate reviewed, machine-wide memory out of the box — `local_only`, review-
  gated (candidates, never auto-active), opt out with `[learning] enabled = false`.
  Capability measurement is unaffected: **`localpilot eval` neither reads nor
  writes accumulated memory by default** (clean-room), and a new **`eval --learn`**
  flag opts a run into closing the session out into LocalMind (review-gated lesson
  candidates, scope-routed to the global store) — for turning a benchmark or
  scripted run into a learning corpus without contaminating a measurement arm.

- **Portable signed knowledge bundles (`learning export` / `learning import`).**
  Accepted memory can be exported to a portable, signed bundle and imported on
  another machine or from someone else. `learning export --out pack.json [--scope
  project|global|both]` writes a deterministic, re-redacted, Ed25519-signed pack;
  `learning import pack.json [--apply]` verifies it **fail-closed** (a tampered or
  unknown-version pack is rejected and never stored), classifies trust
  (trusted/untrusted by signing key), and is **review-gated** — a dry run by
  default, `--apply` enqueues entries as review candidates with import provenance,
  never straight into active memory. The CLI states plainly that *a verified
  author is not verified content*. Trust is local (a keypair + manual trust list,
  no PKI). The round-trip lives under `learning` because `memory export` is the
  code-graph snapshot. See `docs/localmind-integration.md`.

- **Machine-wide global memory (on by default, via LocalMind).** A **global**
  store shared across every project on the machine is now on by default, so
  cross-project knowledge (tool-use patterns, debugging recipes, durable user
  preferences) accumulates and "the more you use it the smarter it gets" fires
  across projects. The store lives under `~/.localmind/memory` (overridable by
  `global_memory_root` or `LOCALMIND_GLOBAL_ROOT`); a conservative classifier
  routes only clearly cross-project lessons there, promotion stays review-gated,
  and retrieval merges project + global with project precedence. `local_only`
  (same-machine, never remote). A project that wants project-only memory sets
  `allowed_scopes = ["project"]`. See
  [docs/localmind-integration.md](docs/localmind-integration.md) and LocalMind
  D-LM-0017.

- **Project instruction files are injected directly, every turn (default-on).**
  `CLAUDE.md`/`AGENTS.md` previously reached the model only through the
  review-gated learning store, so a fresh checkout's instructions might never be
  seen. LocalPilot now injects the merged instruction document **directly into
  the turn context every turn** — ungated and independent of learning — bounded by
  `[context] instruction_char_budget` (8000 chars, truncate-with-marker over
  budget) and redacted first. Discovery gains two conventions: a first-class
  **`Navigator.md`** (LocalPilot's own, highest precedence) and
  **`.github/copilot-instructions.md`** (lowest), alongside `CLAUDE.md`/`AGENTS.md`;
  within a tier they order by kind (`Navigator` > `CLAUDE` > `AGENTS` >
  copilot). Opt out with `[context] inject_instructions = false`. The ingest path
  is unchanged (still review-gated). See ADR-0056.

- **Built-in loop safety rails — default-behaviour change.** A fresh project with
  no `[harness]` budget/timeout used to run an **unbounded** loop that a weak
  model could spin to an external SIGKILL with no scorecard. The loop now applies
  a conservative built-in bound when the config leaves a rail unset (an explicit
  `[harness]` value always wins): a headless run (`eval`/`print`/`harness` step)
  self-bounds to **200** tool calls and **600 s**; an interactive session bounds a
  runaway at **500** tool calls with no default wall-clock (a long interactive
  turn is legitimate and cancellable). This is a safety default, not a feature
  lever — an unbounded loop is a defect — so it ships on; tune or lift it with
  explicit `tool_call_budget`/`turn_timeout_secs`. The verify gate now also stops
  a turn with `NoProgress` (not a clean `Done`) when its build never goes green
  within the re-entry cap, tying the no-progress signal to the build result. The
  built-in default fills only the hard ceiling (no soft start), so the cost
  controller's no-progress branch is inert under it; the always-on degenerate-loop
  guard (ADR-0052: repeated/cyclic calls or a run of consecutive failures) now
  stays active for the built-in default and only defers to the controller when an
  operator sets an **explicit** budget — so a spinning or failing loop stops early
  on `NoProgress` instead of burning the whole ceiling. See
  [docs/06-harness-spec.md](docs/06-harness-spec.md) §Built-In Safety Rails and
  ADR-0055 (refining ADR-0029/0052).

- **Verify-before-done gate (`[harness] verify_before_done`, default-off).** A
  solve loop ends when the model stops calling tools, which let a turn "finish"
  code it never built — the largest avoidable cause of compiled-language losses.
  When enabled, a turn that would finalize with no tool call first runs a
  build/test verification; on failure the diagnostics are fed back and the loop
  continues instead of declaring success. The command is detected from the
  workspace stack (`cargo test`, `go test ./...`, `npm test`, `python -m pytest`,
  `mvn`/`gradle test`, `make`) or set explicitly with `[harness] verify_command`.
  It reuses the permission-gated quality-gate runner (no second command engine or
  retry loop) and is bounded by the budget/timeout rails plus a fixed re-entry
  cap. `localpilot eval --verify` / `--verify-command <cmd>` enables it for one
  run so a benchmark arm can measure its lift. Off by default (a feature lever);
  see [docs/06-harness-spec.md](docs/06-harness-spec.md) §Verify-Before-Done Gate
  and ADR-0054.

## v1.0.0 - 2026-06-24

Coordinated LocalX 1.0 release. First stable: the CLI, configuration, and
provider contract are now under SemVer. Validated on real local models,
including a cross-model sweep (lesson-injection uplift holds on a second model;
the grammar tool-call lever ships opt-in, default-off — no validity headroom on
either model measured).

- **Google Cloud Vertex AI Gemini via ADC.** Added `kind = "google-vertex-openai"`
  with `auth = "google_adc"` for projects that require Application Default
  Credentials instead of API keys. LocalPilot derives the documented Vertex
  OpenAI-compatible base URL from `google_project` + `google_location`, reads a
  gcloud `authorized_user` ADC file (`google_adc_path`, `GOOGLE_APPLICATION_CREDENTIALS`,
  or the gcloud default), mints short-lived OAuth bearer tokens in-process, and
  uses the same auth path for chat, `localpilot models`, and `/model`.
  `doctor` reports only `google_adc` / `google_adc_file`, never ADC JSON or
  minted tokens.
  Gemini tool calls now also preserve and replay the OpenAI-compatible
  `extra_content.google.thought_signature` metadata, avoiding Vertex/Gemini
  `Function call is missing a thought_signature` errors on multi-step tool use.

- **Outward self-improvement drafts (`self-review propose-issue`/`propose-pr`/
  `emit-draft`, default-off).** The self-improvement loop can now author a **draft**
  issue/PR from a ranked self-review finding and — only with an explicit human
  `--approve` — publish it as a **draft** to an allowlisted repo via the `gh` CLI.
  It is human-gated by construction: the same value-typed approval token that
  promotes a patch is required to publish, and the autonomous loop can never mint
  one (it can propose but not publish). The surface is off by default
  (`[self_improvement] enabled` + an `outward_targets` allowlist, both required and
  fail-closed); publication is draft-only (never ready/merge), dry-run by default
  (`emit-draft` without `--approve` prints the `gh` plan and publishes nothing),
  redacted, and writes drafts to the git-ignored `.localpilot/outward/` store for
  inspection before any publish. `drafts list`/`show`/`discard` inspect them.
  (ADR-0053, extends ADR-0034.)

- **`fetch` fails fast on a stalled connect.** The network tool now sets a connect
  timeout (bounded under the request timeout) so a hung TCP/TLS connect errors
  quickly instead of blocking the agent loop for the full request window.

- **Always-on degenerate-loop guard.** A turn can no longer spin unbounded when the
  tool-call budget is off. Even with the budget disabled, the loop now stops with
  `NoProgress` if the no-progress detector trips (a repeated or cyclic successful
  call set) or a run of consecutive *failing* calls exceeds a fixed conservative
  limit — the denied/failing spin the detector never saw (it is fed only by
  successful calls), which had let a weak local model loop for thousands of
  messages. A productive turn is never cut, and when the budget is configured the
  existing controller still owns the no-progress stop. "Budget off" still means no
  *cost* ceiling. (ADR-0052.)

- **Opt-in argument-repair feedback to LocalMind (`[tools] repair_learning`, default
  off).** At session close, the session's argument-repair patterns are offered to
  LocalMind's existing review-gated queue as aggregate, redacted candidates (which
  model needed which repair on which tool). Reuse-only: it stores no raw
  inputs/paths/content, writes no accepted memory, and adds no new store — a human
  promotes a candidate or it expires in review. A repair signal is never auto-promoted
  to an always-on rule cue.

- **Opt-in, conservative tool-argument repair (`[tools] repair`, default off).** A
  validator-first stage that, when enabled, repairs a *shape-invalid* tool call
  (a bare string where an array of strings is expected, a stringified array/object
  of the right item type, or a markdown autolink in a path field) on **only** the
  fields the validator flagged, re-validates, and either runs the repaired call —
  with a model-visible note saying what changed — or falls back to the readable
  error. It is gated by the tool's safety contract: a destructive, external-write,
  irreversible, or MCP tool, and any content/command field, is **never** repaired
  (`run_shell`, `apply_patch`, `git_commit`, `git_restore`, `fetch` get a readable
  error, never a silent rewrite). Repair changes arguments, never authority — the
  permission engine runs on the repaired input. `warn` applies and logs each repair
  loudly; `off` (the default) reproduces the prior behaviour exactly. Every repair
  and every high-risk refusal is a redacted session event. (The git contracts
  `git_restore`/`git_commit`/`apply_patch` are reclassified to their honest
  side-effect class so this gate is provable from the contract alone; this is
  advisory metadata only — the permission path and prompts are unchanged.)

- **Schema-aware tool-input validation errors and a dormant validity metric, lit up.**
  When a tool call's arguments are well-formed JSON but do not match the tool's
  schema, the model now receives a concise, schema-aware message — the offending
  field, the expected shape, and a valid example drawn from the tool's contract —
  instead of the raw deserializer string, so it can self-correct on the next turn
  (the validator-first / retry-with-error pattern). On by default; set
  `[tools] readable_errors = false` to restore the raw message (the rollback). The
  raw detail is always retained in the logs/telemetry. Independently, the
  previously dormant tool-input validity metric is now lit up: each tool call is
  validated against its schema and recorded as a redacted `tool_input_valid` /
  `tool_input_invalid` session event (classified by malformed-argument shape, never
  carrying a raw value), and the `eval` scorecard reports `schema_valid_rate`. This
  is measurement plus a message improvement — dispatch behaviour is unchanged.

- **`doctor` and `models` are agent-consumable (ADR-0048 `--format`, extended).**
  `doctor` gains `--format human|json` (`--json` alias; JSON by default off a
  terminal): the JSON adds the resolved **binary path**, the `git describe`
  **version**, the **provider kind/base URL/model/context window**, the **memory
  store root**, and a list of **capability tokens** — enough for a wrapper to
  detect a stale PATH binary vs the repo build (drift detection is the caller's
  job) and to feature-detect a surface (e.g. the `--workspace` flag) instead of
  guessing from the version. `models` no longer prompts then silently skips
  non-interactively: it gains `--format human|json`, a `--yes` flag, and a clear
  terminal state — under no-TTY (or `--yes`) it never blocks on a prompt, reports
  `approval_required` rather than skipping, and **exits non-zero** when an endpoint
  is unreachable or approval was required without `--yes`. The credential is still
  reported as a source label only, never the value.

- **`print` survives a closed reader and bounds a long turn.** A dogfood `print
  --allow-writes` run hung for minutes, then panicked with `failed printing to
  stdout: The pipe is being closed` when its reader closed stdout. Two fixes: the
  streamed-answer writes are now checked — a closed reader (`BrokenPipe`, or the
  Windows `ERROR_BROKEN_PIPE`/`ERROR_NO_DATA` codes) is a clean stop that cancels
  the turn and exits `141` (the SIGPIPE convention) instead of the process panic;
  and a new optional `[harness] turn_timeout_secs` bounds a turn by wall-clock, so
  a long or stuck turn stops with a terminal state rather than hanging. Either way
  `print` now emits a one-line, machine-readable `handoff:` summary on stderr —
  stop reason, tool calls, files changed, and whether memory was written — so a
  non-interactive caller always reads a terminal state. The timeout is unset by
  default (no behaviour change); set it to opt a turn into the bound.

- **Code-authoring guardrails in `seed-packs/coding-lessons.json` + an opt-in
  `print --self-review`.** The curated coding pack gains six general, model-actionable
  lessons distilled from a dogfood run where the local author wrote compilable code that
  skipped unspecified rigor: propagate a subprocess child's exit code (and surface its
  stderr); drain child stdout/stderr concurrently (and don't claim concurrency you didn't
  write); pass process args as a list, not a quoted string; guard a process launch like a
  missing argument; factor duplicated parse/format logic into one helper; and don't claim
  a build or tests pass before running them. Because one-shot `localpilot print` *reads*
  accepted memory (it injects lessons; it just never closes out), seeding these reaches the
  author with no new wiring. `print --self-review` adds an opt-in, read-only repo-health
  pass after a run (advisory, on stderr; never edits or commits), and `print --help` now
  states the reads-memory-but-does-not-learn contract.

- **Discoverable structured output for `learning search` / `memory search` (ADR-0048).**
  Adding `--json` was not enough — a dogfood run showed both the operator and the local
  model missed it and tab-parsed the human table. Now the format is resolved from context:
  when stdout is **not a terminal** (piped or redirected) the commands emit a JSON array by
  default; a real terminal still gets the human table plus a one-line stderr hint pointing
  at the structured form. A uniform `--format human|json` overrides either way (`--json`
  kept as an alias) — `--format human` forces the table even when piped. `memory search`
  gains the same JSON output as `learning search`. Stdout stays script-stable; the hint and
  diagnostics ride on stderr.

- **Workspace-aware LocalMind store resolution.** `localpilot learning` and
  `localpilot memory` now resolve the store like `git` resolves its repo root —
  walking up from the current directory to the nearest ancestor holding
  `.localmind` — so running from a project subdirectory answers from the project's
  store instead of silently using or creating a different, empty one. The resolved
  root is logged to stderr. A new `--workspace <path>` flag pins the root
  explicitly (skipping the walk-up). `learning search` / `memory search` are now
  read-only (a search never creates a store) and distinguish three empty outcomes
  on stderr — no store found, an empty store, and a non-empty store the query
  missed — so a bare `no matches` is no longer ambiguous. Stdout stays
  script-stable (an empty `--json` result is still a valid empty array).

- **`learning search --json`.** Accepted-memory search can emit a JSON array (id, score,
  path, snippet, category) for agent consumption, alongside the default human-readable
  text. Empty results are a valid empty array.

- **`doctor` reports a truthful version after a same-branch rebuild.** The embedded
  `git describe` version is captured by `build.rs`, which previously only re-ran when
  `.git/HEAD` changed — but a commit on the current branch advances the branch ref, not
  HEAD, so the reported version went stale after a pull + rebuild. The build script now
  also retriggers on the resolved branch ref and `packed-refs`.
- **`localpilot init` no longer writes a dangling default provider.** The starter
  `.localpilot.toml` shipped `default = "local"` with `[providers.local]` commented out,
  so the first `ask`/`print`/`chat` failed to resolve a provider. The `default` line is
  now commented alongside the provider block, with guidance to uncomment both once a
  provider is configured.
- **`localpilot models` explains an empty result.** When the only configured providers
  speak a protocol with no `GET /models` listing (e.g. `anthropic`), the command names
  them and explains the served model is whatever the local server has loaded, rather than
  printing a blanket "no providers ... configured".

- **`learning seed` now records an audit row per lesson.** Seeding writes accepted
  memory directly (the human gate moves to authoring time), but previously left no
  trace in `learning audit`. Each seeded lesson now writes an audit event (actor
  `seed`, subject = memory id, metadata naming the source and category), so a seeded
  memory has the same provenance trail as a promoted one. A dry run still writes
  nothing.

- **Advisory whole-repo teardown sweep at completion.** When `[harness]
  teardown_sweep` is enabled, the harness runs a read-only cleanup-audit pass at
  the completion seam alongside the retrospective — surfacing dead/abandoned code,
  duplicate/parallel logic, over-engineering, redundant data access, and doc/test
  drift as ranked advisory findings (each with a category, confidence, risk,
  recommended action, and the hidden-usage channels ruled out). It extends the
  existing `localpilot-selfreview` scanner (no second scanner), leans on
  `cargo machete`/`clippy`/`cargo deny` for tool-owned categories rather than
  re-deriving them, and is advisory by construction: it never blocks completion,
  edits code, or commits. Off by default; the same pass is available on demand via
  `localpilot self-review --cleanup`. See ADR-0047 and docs/06-harness-spec.md.

- **Promote a curated lesson to an always-on rule cue.** A seed lesson tagged
  `rule-cue` is injected every turn as terse, always-present guidance (independent
  of prompt relevance) — a weak model acts on a short always-on rule better than
  on a retrieved paragraph. Advisory, not an enforced harness rule (ADR-0027); the
  cue is excluded from the relevance block so it is never injected twice. Opt-in;
  default unchanged. See ADR-0046.
- **Outcome-aware down-weighting routes a lesson to review.** `flag_unhelpful_lesson`
  flags a lesson the uplift eval found unhelpful for human re-review (it stays
  active and is never auto-deleted), reusing the engine's reasoned route-to-review
  flag. See ADR-0046.
- **Accepted-memory injection tuning (`[memory]`).** A new config section makes
  always-on memory injection earn its context cost, with every default preserving
  the prior behaviour: `injection_min_score` (gate out weak matches so they don't
  fill the per-turn budget), `injection_context_aware` (scale the injected char
  budget toward the model's context window — a small model gets less),
  `injection_char_budget` (the budget / ceiling), and `injection_skip_categories`
  (skip a category a rule already enforces, so injection adds signal not
  redundancy). Additive and opt-in; default-off pending the uplift eval. See
  ADR-0045 and docs/configuration.md.
- **Selectable constraint encoding (`constraint_mode`).** A provider can now
  choose how a tool-call constraint is encoded: `response_format` (default — the
  OpenAI structured-output wrapper, unchanged) or `json_schema` (a documented
  llama.cpp server extension that sends the schema as a top-level `json_schema`
  field the server compiles to a grammar). Use `json_schema` for a local server,
  such as a turboquant `llama-server` build, that rejects the `response_format`
  wrapper — so the constraint engages the server's grammar instead of falling
  back to native tool-calling. Opt-in per provider (`[providers.<id>.options]
  constraint_mode = "json_schema"`); default and fallback are unchanged. See
  ADR-0044 and docs/04-provider-contract.md. **Live finding (2026-06-22):** on a
  turboquant `q3635ba3bapex` server the `json_schema` field still `400`s on the
  model's `<think>` prefix (same as `response_format`); only a raw GBNF `grammar`
  field engages there — so a third encoding, `constraint_mode = "grammar"`, was
  added: it emits a top-level GBNF `grammar` (a valid-tool-call grammar built from
  the tool names, JSON sub-grammar authored from the JSON spec). Live-verified to
  engage (`200`, valid constrained tool call after `<think>`). Per-argument schema
  constraint (a json-schema→GBNF converter) remains a follow-up. All three
  encodings are opt-in, default `response_format`; default-off pending a
  discipline eval.
- **Constrained decoding is disabled after a server rejects it.** A local
  OpenAI-compatible server that declares constrained decoding but returns a
  client error on the schema-constrained request now has the constraint dropped
  for the rest of the session after the first rejection, instead of re-sending
  it (and logging a fallback warning) every turn. Native tool-calling is the
  fallback, unchanged.
- **Curated best-practice seed packs.** `seed-packs/` ships opt-in coding and
  research lesson packs plus long-form references; seed them with `localpilot
  learning seed --file` or `localpilot ingest run`. Nothing is auto-loaded.
- **Seed curated lessons + re-enable memory injection.** `localpilot learning
  seed --file <pack.json>` writes a curated, author-reviewed set of best-practice
  lessons straight into LocalMind accepted memory (idempotent — re-seeding skips
  lessons already present; `--dry-run` validates without writing). `localpilot
  memory enable` clears the injection-disable flag that `memory disable` sets, so
  a lesson-on/off comparison is scriptable. See ADR-0043.
- **Switch provider/model mid-conversation with `/model`.** In the `chat` REPL,
  `/model` lists the configured providers and their models; `/model <provider>`
  or `/model <provider> <model>` re-points the active session — for example start
  on a local model and continue the same conversation on Anthropic or OpenAI. The
  switch selects an already-built provider (no rebuild, no re-auth), takes effect
  at the next turn boundary, and keeps the full transcript. Listing reuses the
  `GET /models` discovery and degrades gracefully offline. See ADR-0041.
- **Store API keys with `localpilot login` (bring-your-own-key).** `localpilot
  login anthropic|openai` deep-links to the provider's key page, takes a pasted
  key, validates it with one minimal request (`--no-verify` skips), and stores it
  in the OS keychain (Windows Credential Manager) or a `0600` per-user file
  (macOS/Linux); `localpilot logout <provider>` removes it. A stored key needs no
  environment variable: resolution is keychain → file → `api_key_env` → config.
  `localpilot doctor` now reports each provider's credential *source* (keychain /
  file / env / not set), never the secret. Bring-your-own-key only — no "sign in
  with Claude/ChatGPT" and no subscription credentials (ADR-0042). The keychain
  backend is the opt-in `keychain` build feature.
- **Prompt history survives a restart, scoped to the project.** The `chat`
  composer's Up/Down recall is now seeded from a durable store, so a new session
  starts with your past prompts instead of an empty history. The store is one
  global append-only file (`prompt-history.jsonl`) under the per-user directory
  beside `config.toml`, with each prompt tagged by the directory it was typed in;
  recall shows **only the current project's** prompts by default, and **Ctrl-T**
  toggles a view of every project's. It is on by default and fully opt-out via
  `[history] persistence = "none"` (no read, no write). Prompts are stored raw so
  recall is faithful, protected by mode `0600` on unix (the per-user directory ACL
  on Windows) and a bounded size; see ADR-0040 and
  `docs/07-security-and-privacy.md` (§Prompt History At Rest).
- **Gated `self-review propose-patch` write loop.** The write half of the
  self-improvement loop (ADR-0034) is now wired: `localpilot self-review
  propose-patch --finding <rank> --model <model>` asks a model to author a minimal,
  scope-confined fix for a ranked finding into an isolated git worktree and stops;
  `localpilot self-review promote --id <id> --reviewer <you> --approve` applies it
  to the main branch (the `--approve` flag is the explicit human act that mints the
  approval token — without it promotion is refused; fast-forward only, never
  pushes); `localpilot self-review discard --id <id>` drops the proposal. A proposal
  persists across invocations, so review can happen between propose and promote. The
  agent never mints the token, never merges, and never pushes — the gate is structural.
- **Scroll-up history no longer loses the start of a conversation.** In the
  `chat` REPL the inline live region used to be torn down and re-created every time
  its height changed (composer, activity tail, pickers). Early in a session that
  dropped freshly committed transcript blocks before they had scrolled into the
  terminal's native scrollback, leaving a hole in scroll-up history — the
  conversation's start gone while pre-launch shell output survived. The live region
  is now a fixed-height band, re-initialised only on a terminal resize, so every
  committed block stays in scrollback. Trade-off: a small constant gap above the
  composer when idle (tunable via `LIVE_REGION_HEIGHT`). See ADR-0039.
- **A large file write no longer degrades the session.** When a local model
  cannot emit a big file-write tool call as one well-formed payload, the harness
  used to re-prompt blindly and degrade without ever writing the file. It now
  detects the failed write specifically (a typed `MalformedToolArguments`
  provider signal carrying the tool name) and steers the model to write the file
  in pieces — the first section with `write_file`, each remaining section with a
  new **`append_file`** builtin (atomic, newline-preserving, binary-refusing) —
  recovering the write within the existing repair budget. The recovery ladder's
  input-shrink actions, previously computed but never applied, now compact
  history on a repeated bad turn. See ADR-0038 and `docs/06-harness-spec.md`
  ("Bad-output recovery").
- **Ingestion shows a live progress loader.** In the `chat` REPL the walking
  ingest actions (`/ingest run`, `/ingest refresh`, `/ingest resume`) no longer
  block silently: a working spinner runs while stage notices report discovering,
  files-to-parse, parsed *N*/*total* (throttled), indexing, and writing, ending
  in an `ingestion completed: … file(s), … chunk(s)` summary. `Ctrl-C` pauses an
  in-flight run — the chunks already written are kept, so `/ingest resume`
  continues instead of restarting — and failures surface as a notice rather than
  leaving the UI stuck. The non-interactive `localpilot ingest run`/`refresh`
  also print stage banners. Backed by a new `ingest_run_with_progress` engine
  entry point (the old `run` is a no-op-callback shim, so behaviour is
  unchanged). Docs corrected to match: `docs/01-product-spec.md` drops the
  never-shipped `/search` command and fixes `/resume` (it reopens the previous
  session; the harness workflows are `/harness-resume` / `/wait-resume`), and the
  wiki How-To/Troubleshooting pages show real `ingest`/`knowledge` subcommands.
- **Plan mode carries planning judgment.** The planner now prefers steps that
  extend or reuse the existing code named in the repository summary over adding
  parallel code, and must cover every acceptance criterion in the brief. `brief.md`
  gains an optional `## Risks & Rollback` section (absent in older briefs,
  round-trips losslessly), and the per-step worker prompt asks the model to update
  the matching documentation in the same step as a behaviour change. When a run
  finishes its last step, an **advisory** completion retrospective reviews the work
  against the brief (unmet criteria, scope drift, test-quality) and appends durable
  lessons to a new root `LESSONS.md`; it reports only — it never blocks completion,
  edits code, or commits. See [docs/06-harness-spec.md](docs/06-harness-spec.md)
  §Completion Retrospective and ADR-0035.
- **Completion-retrospective lessons are offered to review.** Each lesson the
  completion retrospective records is now *also* offered to LocalMind's review-gated
  queue as a candidate, so a human can promote it to memory instead of it living only
  in the un-gated `LESSONS.md` (which stays the human-editable mirror). Advisory and
  non-blocking — a failed enqueue never breaks a finished run — and a candidate
  reaches memory only after human review. See
  [docs/localmind-integration.md](docs/localmind-integration.md) and ADR-0037.
- **Measured session-friction findings (self-review).** `localpilot self-review`
  gained a third, deterministic findings source: a captured run's capability
  scorecard `process` block is projected into the same ranked findings stream with
  no model in the loop (`--process-file <scorecard.json>`). Redundant tool calls, a
  budget-exceeded/no-progress stop, an edit before any observation, a done-claim
  with no test run, and a mid-task failure each surface as a friction finding; a
  clean run yields none. This is the auto-captured counterpart to the existing
  model-reported audit-prompt friction. See
  [docs/12-feature-specs.md](docs/12-feature-specs.md) §Self-Review.
- **Loop-outcome lesson writeback (self-improvement loop learning arc).** When a
  human accepts or rejects a patch proposal, the outcome is written back as a
  durable lesson through the existing review-gated LocalMind path (no new store):
  an accepted outcome becomes a process lesson, a rejected one a first-class
  negative-signal anti-pattern ("Avoid (rejected): …") carrying the
  change-provenance reference. Once accepted, the lesson is retrieved by
  `localpilot self-review` on the next run, so the loop stops repeating a mistake;
  a bad lesson is curated through the existing `memory delete`/review-reject
  paths. See [docs/localmind-integration.md](docs/localmind-integration.md)
  §Loop-Outcome Lesson Writeback (LocalMind decision D-LM-0014).
- **Human-gated patch generation (self-improvement loop write half).** A new
  crate turns an approved finding into a minimal change inside an isolated git
  worktree on its own branch (never the main working tree), scope-bound to the
  files the finding named, carrying a change-provenance record
  (prompt/model/tools/test-evidence/rationale/risks/rollback/lessons). The only
  operation that writes outside the worktree — promoting the change onto the main
  branch — requires an approval token a human-confirmation path mints; the agent
  never self-merges, promotion fast-forwards only and never pushes, and rollback
  is to drop the worktree. The git surface runs fixed subcommands as argv (no
  shell, no network). See [docs/12-feature-specs.md](docs/12-feature-specs.md)
  §Human-Approved Patch Generation and
  [docs/07-security-and-privacy.md](docs/07-security-and-privacy.md).
- **`localpilot self-review` (read-only repo-health scan).** A new subcommand
  walks the workspace and emits a ranked, advisory findings report — leftover
  `TODO`/`FIXME` markers, a decision index (registry) lagging the decision log,
  incomplete plan rows, broken doc links, and an opt-in missing-test heuristic —
  plus model-emitted harness-friction findings (`--audit-prompt` /
  `--friction-file`). Findings rank by severity × confidence; prior accepted
  lessons inform the scan. It writes nothing. `--json` emits the machine-readable
  report (`localpilot-selfreview-v1`). See
  [docs/12-feature-specs.md](docs/12-feature-specs.md) §Self-Review.
- **Project context files (`CLAUDE.md` / `AGENTS.md`).** LocalPilot now discovers
  project instruction files at the workspace root, in nested directories, and at
  a per-user global location (`~/.localpilot/`), resolves their `@`-import
  directives (cycle-detected and depth-bounded), and merges them by precedence
  (repo-root > nested > global) into one ordered context document. Folder
  ingestion captures the merged document as first-class derived knowledge under a
  synthetic `<project-context>` path, so `knowledge_search` can surface project
  conventions and constraints on demand. See
  [docs/configuration.md](docs/configuration.md) §Project context files.
- **Background processes.** A new `run_background` tool runs a long-running
  command — a dev server like `npm run dev` or `bun run index.ts`, or a watcher —
  detached from the turn: it confirms the process stayed up past a short grace
  period, captures its startup output, and tracks it so later turns can `list`,
  read `logs`, or `stop` it. The registry is session-scoped and in-memory; every
  child is killed when the session closes (no cross-invocation daemons).
  `run_shell` now recognizes a dev-server/watcher command and points at
  `run_background` instead of blocking until its timeout, and `bun`/`deno` are
  recognized by the command classifier. The interactive UI pins a running-process
  indicator to the bottom-right status corner, and a new `/bg` command lists them
  (`/bg`), stops one (`/bg stop <id>`), or stops all (`/bg stop all`).
- **Capability scorecard.** The golden-task evals now emit a machine-readable
  JSON scorecard per task run, widening the previous pass/fail line into three
  measured layers — `results` (pass/fail, regression-safety, partial credit),
  `quality` (diff size, vs-gold ratio, format/lint/type-check clean, complexity,
  tests-added), and `process` (tool-call count, redundant calls,
  reproduce-before-fix, test-before-done, retrieval utilization, exit reason,
  recovery) — read deterministically from the captured diff and the session event
  trace. A reported `speed` block (wall time, tokens) is a guardrail, never the
  headline. The one-line discipline scorecard is unchanged. See
  [docs/08-testing.md](docs/08-testing.md) §Golden-Task Evals.
- **Per-turn tool-call budget is now opt-in (behavior change).** The
  `[harness] tool_call_budget` / `tool_call_budget_max` keys default to **unset**,
  so a turn runs unbounded unless an operator configures a budget — previously
  both defaulted to a fixed `50`. Setting either key enables enforcement (a single
  configured bound serves as both the soft start and the hard ceiling); with the
  budget off, neither the cost ceiling nor the no-progress stop fires.
- **First-party capability corpus.** Added an original, clean-room corpus of
  small buggy tasks (each with its own failing→passing test) under
  `crates/localpilot-harness/tests/corpus/`, plus an in-repo runner that drives
  the harness loop headless against each task, emits the scorecard, and grades by
  building and running the task's own test in isolation. Includes a git-history
  extraction helper that surfaces fix-commit candidates as reviewable fixture
  stubs. Offline-deterministic by default; a live model path is gated behind
  `LOCALPILOT_LIVE_TESTS`.
- **LLM-as-judge quality rubric.** Added an original, blinded, calibrated
  LLM-as-judge that scores the quality dimensions static signals cannot see
  (readability, idiomatic style, abstraction fit, latent-bug risk) into the
  scorecard's optional `judge` block. Single-solution scoring is blind by
  construction; comparative judging randomizes solution order and maps the verdict
  back; a prompt-addressed cache makes scoring offline-deterministic; and
  `cohens_kappa` reports agreement against a human-labelled sample. See
  [docs/08-testing.md](docs/08-testing.md) §LLM-as-judge quality rubric.
- **Judge ranking self-test.** Added a cheap, per-run trust gate complementing
  calibration: the judge must score each authored `better` fixture strictly above
  its `worse` pair (`ranking_selftest_offline`, `RANKING_FIXTURES`) or scoring is
  refused (`score_offline_gated` → `JudgeError::Untrustworthy`, naming the failed
  fixture) rather than emitting a believed-but-wrong number. Runs offline with no
  model (the CI gate); `ranking_selftest_live` is the opportunistic live variant.
- **Ablation, attribution, and composite scoring.** Added an ablation arm matrix
  (`baseline`, `full`, and one arm per harness feature turned off, model pinned),
  per-feature attribution that maps each feature to the process signal it should
  move and flags a feature that is on but inert, and a composite score where
  correctness gates first and passers rank by quality + process + regression-safety
  (speed stays a reported guardrail). All deterministic and offline-testable, with
  an original clean-room set of adversarial tasks.
- **`localpilot eval` command.** A new headless subcommand runs the agent on one
  problem in the workspace and emits the capability scorecard (JSON) to stdout —
  the solver entry point an external benchmark runner drives. It runs the same
  harness a real session uses, captures the produced diff + the session trace,
  optionally grades with `--test <cmd>` (or leaves `results` for an external
  grader), and records `--arm`/`--task`/`--gold-diff` on the card. Only the JSON
  reaches stdout, so the line is pipe-safe.

## v0.3.0-beta.3 - 2026-06-18

Coordinated LocalX beta release.

- **Release hygiene.** Stamped every crate's `Cargo.toml` package version at
  `0.3.0-beta.3` and advanced the `external/localmind` submodule pin to the
  matching beta.3 LocalMind commit. The coordinated cut had moved the top-level
  `VERSION` but left the Rust packages and the embedded LocalMind a train behind.
- **RPC robustness.** The stdio line framer now caps an unterminated record
  (default 16 MiB) and returns a framing error instead of buffering without
  bound, so a peer that never sends a newline cannot exhaust memory.
- **Memory inspector accuracy.** The per-turn "memories used" record (shown by
  `localpilot memory inspect`) is now derived from the same single retrieval that
  builds the injected context, so it lists exactly what was injected — no longer
  over-reporting memories ranked past the injected cap, and now including the
  repository primer (`primer` layer) and push-mode ingested chunks (`ingest`
  layer) that were previously omitted. Each turn does one memory search instead of
  two.
- **Security (command classification).** An inline Windows shell command —
  `cmd /c …`, `powershell`/`pwsh -Command …`, `-EncodedCommand`, `-File` — is now
  treated as opaque and classified `unknown` (gated), exactly like `bash -c`,
  instead of being substring-classified. This closes a path where
  `cmd /c "echo data > file"` was auto-allowed as a read while the shell performed
  the write. Independently, an argument with an output redirection (`>`/`>>`) can
  no longer be classified `read-only`. The classifier fails toward a prompt, never
  a silent allow (ADR-0032).
- **Security (shell secret reads).** A read-only shell command (`cat`/`type`/
  `head`) whose path argument is secret-like (`.env`, `*.pem`, `~/.ssh/…`,
  `.aws/credentials`, …) or resolves outside the workspace now prompts, instead of
  being auto-allowed to read the file into model context. Ordinary in-workspace
  reads are unaffected (ADR-0032).
- The **no-unsupported-claim gate** is now reachable through configuration:
  `[harness] claim_gate = "warn"` (default `"off"`) flags a completed-action
  claim in the final reply that no verified tool call this turn supports. Matching
  is now **per claim** — a verified action no longer excuses a different,
  unverified one — and a verified shell command (opaque) backs any category while
  the structured file tools match by kind. The expanded lexicon recognizes more
  completions (added, implemented, generated, ran, pushed, merged, …) while
  present-tense and plan phrasing stay untouched. An offline false-positive/recall
  benchmark scores the gate without a live model (ADR-0023).
- Added a **pull-based tool surface** (ADR-0031), off by default. With `[tools]
  broker = true`, each turn advertises only a small working-set of tool *schemas*
  (a configurable core plus the broker's own tools plus what has been revealed)
  instead of every tool's schema; tool names are still listed cheaply. Two
  read-only tools, `tool_search` and `tool_load`, let the model find and reveal a
  tool on demand. A call to a tool that is not advertised (unknown,
  out-of-working-set, or retired) no longer returns a bare `unknown tool` error —
  the broker resolves it to the closest available tool, reveals it, and asks the
  model to retry, without running the attempted call. An opt-in `[tools] marker`
  lets the model write a `NEED: <capability>` line to request a tool proactively.
  **Reveal-never-grant:** revealing changes visibility only; a revealed
  write/network tool still passes the full permission gate. The broker searches a
  live, fingerprinted catalog of the registry (MCP tools attributed to their
  server; a retired tool drops out, with an optional old→replacement overlay since
  MCP carries no deprecation field). With `[tools] learning = true` the broker
  re-ranks tools by past success, graduates frequently-revealed tools into the
  always-advertised set (persisted across sessions), and records redacted
  `tool_resolution` telemetry. All `[tools]` defaults reproduce prior behaviour.
- Added a **look-before-launch** discipline (ADR-0030). The agent is now nudged to
  inspect a named target before standing up its own competing server. A new
  always-on system-prompt convention states it, and a deterministic
  `check_before_launch` rule enforces it: when the task prompt named a local
  serveable target (a loopback host, or any `host:port` with an explicit port) that
  has not been probed this session, an attempt to launch a local HTTP server
  (`python -m http.server`, `npx serve`, `php -S`, `vite`, …) or scaffold a
  competing `index.html` surfaces a model-visible verdict — *probe it first; only
  launch your own server if the probe fails*. The probe state is read from the
  session evidence ledger (a successful `fetch`, or a `curl`/`Invoke-WebRequest`
  probe command), never the model's claim. It is advisory and tighten-only: default
  `warn` (the call still runs), tunable via `[harness.rules] check_before_launch` to
  `block` (refuses the launch) or `off`. Auto-extracted targets ignore external
  reference URLs without a port.
- The per-turn tool-call ceiling is now **progress-aware** (ADR-0029). A turn that
  keeps making forward progress runs up to a hard cost ceiling instead of stopping
  at a single fixed count; a turn that spins on the same successful calls gets a
  strategy-change nudge and then stops on a distinct `no_progress` reason at the
  soft start, rather than wasting the rest of the budget. The hard ceiling always
  stops the loop, so a turn can never run unbounded. Two new `[harness]` keys —
  `tool_call_budget` (soft start) and `tool_call_budget_max` (hard ceiling) — both
  default to `50`, so behaviour is unchanged until an operator raises the maximum.
- Added a cross-context **handoff**: `localpilot handoff` writes a redacted,
  git-ignored snapshot (`.localpilot/handoffs/<id>.md`) of the latest session's
  durable state — a machine-checkable header plus a body separating confirmed facts
  from assumptions, referencing `brief.md`/`PROGRESS.md`/`DECISIONS.md` by path rather
  than copying them. `localpilot handoff resume <id>` runs a deterministic check
  (branch, commit, dirty-state, referenced paths/session) and surfaces mismatches as
  warnings before a fresh agent acts. A handoff is an execution record — never
  committed and never promoted into LocalMind memory.
- Project-local skills (advisory prompt modules under `.localpilot/skills/` or
  `.agents/skills/`) are now a live, pull-based surface. `localpilot skills list`
  and `localpilot skills show <name>` read them deterministically; with `[skills]
  autonomous_discovery = true` (off by default) the model can also discover them on
  demand via the read-only `skill_search` / `skill_load` tools. The loader now
  respects a skill's `disable-model-invocation` flag — a user-only skill is reached
  only by exact name, never auto-surfaced by search. Loading a skill runs nothing;
  declared permissions are surfaced, not granted, and the workspace trust gate and
  permission engine still apply.

## 2026-06-17 - Retrieval and learning

- Ingested chunks are now prefixed with offline document context (front matter
  or leading line) before indexing, so a chunk split mid-thought still matches
  its document's subject. Opt-in model-written prefixes are gated and audited.
- Added a layered retrieval contract — `knowledge_expand` and `knowledge_fetch`
  tools alongside `knowledge_search` — so a turn spends a bounded number of
  tokens to locate the right knowledge before paying for full bodies.
- Off-machine learning extraction is now gated: model-backed extraction runs
  against a loopback endpoint by default, and an off-machine endpoint is reached
  only with the `LOCALPILOT_LEARNING_ALLOW_REMOTE` opt-in (audited); otherwise
  close-out falls back to the deterministic extractor and the transcript stays
  local.
- Added a local "memories used this turn" inspector: a `memory used` CLI
  subcommand and a TUI panel showing each used memory's provenance, confidence,
  epistemic status, contradictions, and staleness. Fully offline.
- Fixed a TUI-only build break in the `ingest resume` path.

## 2026-06-17 - Documentation

- README now documents the `ingest` and `knowledge` commands and the
  `localpilot-verify` crate, which had shipped without a README entry.
- Added an in-repo wiki source (`docs/wiki/`) one-way CI-synced to the GitHub
  Wiki, a `docs/README.md` doc-ownership index, and an offline link check over
  the docs.

## 0.3.0-beta.2 - 2026-06-15

Coordinated LocalX beta release. The learning loop now closes end to end.

- The learning adapter selects the model-backed extractor when an `[inference]`
  endpoint is configured (with graceful deterministic fallback), instead of
  always running deterministic. See ADR-0019.
- New learning projects auto-wire `[inference]` to the host's own loopback
  provider endpoint, so local models do the learning jobs with no manual config;
  a remote provider is never wired automatically (remote-egress policy).
- Added a read-only `active_skills` tool: active skills are advisory prompt
  modules surfaced with provenance, never installed or executed. See ADR-0020.
- Committed an end-to-end learning-loop regression fixture (closeout → promote →
  durable memory + audit + retrieval).
- Extracted the `run_shell` builtin into its own module.
- Docs: scoped `context-intelligence-vision.md` against LocalMind's vision; added
  the extractor-selection and skill-consumption contracts to the integration doc.

## 0.3.0-beta.1 - 2026-06-12

- Fixed interactive input editing: the caret is visible, and Left/Right,
  Home/End, Backspace, Delete, newlines, and pastes edit at the cursor. Provider
  streams that disconnect before a completion marker now recover instead of
  persisting a visibly truncated response as complete.
- Made the session context budget configurable with `[harness]
  context_token_limit` (default 24000) so a model's full context window is used
  for compaction instead of a fixed default.
- Reworked the REPL input box: it grows with multi-line content up to a cap and
  then scrolls; newlines now work across terminals (a trailing `\` before Enter,
  plus Ctrl+J / Shift+Enter where the terminal reports enhanced keys); large
  pastes collapse to a `[pasted #n · N lines]` placeholder and expand to full
  text on submit.
- Added a first-run trust gate: the REPL shows the workspace folder and asks
  whether to trust it before acting, remembering the answer per folder (skipped
  under `--bypass`).
- Added the Anthropic Messages API provider (`kind = "anthropic"`), a second,
  protocol-distinct adapter implemented clean-room from the public API:
  top-level `system`, `tool_use`/`tool_result` blocks, required `max_tokens`,
  `x-api-key` + `anthropic-version`, and a typed SSE stream (ADR-0008).
- Added `localpilot update [--check]`: checks the repository for a newer release
  tag and, on confirmation, reinstalls from source with the same feature set
  (MSVC toolchain on Windows for the TUI). The REPL and bare launch also do a
  cached, once-a-day check; disable with `LOCALPILOT_NO_UPDATE_CHECK`. The
  binary now embeds a real version via `build.rs`.
- Fixed the installers to build `--features tui,learning`, initialize the
  LocalMind submodule, and prefer the MSVC toolchain on Windows for the TUI.
- Documented the configuration reference and stability policy
  (`docs/configuration.md`) and consolidated the extension points into
  `docs/extending.md`.
- Updated the vendored LocalMind engine to the coordinated LocalX
  `v0.3.0-beta.1` release train and exposed active LocalMind skills through
  the adapter.

## 0.1.0-alpha.6

- Fixed the interactive REPL: drain buffered events so a fast response is shown
  (not dropped) and surface provider/stream errors instead of failing silently;
  handle only key *press* events (Windows no longer doubles typed characters);
  add a working spinner + elapsed timer; support bracketed paste and Alt+Enter
  for a newline.
- Added a task checklist panel driven by an `update_plan` tool.
- Retry transient provider connection failures (network/5xx) with exponential
  backoff and a notice; rate-limit/quota errors still pause.

## 0.1.0-alpha.5

- Integrated the LocalMind learning engine (vendored as a git submodule) behind
  the opt-in `learning` feature: session closeout, the review queue, memory
  promotion and search, skill drafts, an audit log, retrieved-context injection
  before turns, and automatic closeout on REPL exit — one-way edge, bundled into
  the binary, all state local under `.localmind/`. New `localpilot learning`
  commands.

## 0.1.0-alpha.4

- Added interactive tool-approval prompts in the REPL (the approval interface is
  now asynchronous); default-profile sessions can perform approved actions
  without `--bypass`.
- Connected MCP servers and exposed their tools to the session through the same
  permission engine and redaction.
- Sized quota pauses from provider rate-limit metadata; show live tokens/sec and
  a quota reset timer in the footer.

## 0.1.0-alpha.3

- Added `localpilot harness wait-resume` to continue a run paused on a provider
  quota/rate limit once it is safe.

## 0.1.0-alpha.2

- Made the `chat` REPL launchable and bundled the `tui` feature into release
  builds; the bare `localpilot` command launches the REPL when a provider and
  model are configured.

## 0.1.0-alpha.1

- Created the clean-room Rust workspace and the product/architecture/harness/
  provider/security/testing/release specifications, with two operating modes
  (agent and enforced harness) and configurable permission profiles.
- Added the full crate roster (`localpilot-memory`, `-skills`, `-recovery`,
  `-quota`, and the rest) and centralized the lint policy in `[workspace.lints]`
  (`unsafe_code` forbidden; `unwrap`/`expect`/`todo`/`dbg!` denied on library
  runtime paths, relaxed in tests).
- Added real `doctor` diagnostics: version, platform, config search paths,
  provider credential presence (never values), tool availability, trust state.
- Added the provider runtime: an object-safe provider trait with typed
  capabilities, a stable error taxonomy, and quota metadata behind one streaming
  contract. The OpenAI-compatible adapter serves local servers and the official
  OpenAI API, with streaming, tool calls, reasoning round-trip, and a
  config-driven registry. Added `localpilot ask`.
- Added the sandbox: a workspace path boundary, per-OS command risk
  classification, and a permission engine with `default`/`relaxed`/`bypass`
  profiles, a secret-file guard, and a workspace-trust floor.
- Added the tool system: a permission-gated registry and the builtin tools
  (`read_file`, `write_file`, `edit_file`, `list_files`, `search_text`,
  `run_shell`, `git_status`, `git_commit`) with generated schemas, atomic writes,
  and output redaction on every profile.
- Added the shared agent-mode session runtime (cancellable streaming loop, tool
  execution, transcript persistence, context compaction, loop limits) with
  bad-output detection and a budgeted recovery ladder, plus `localpilot print`
  and the `chat` REPL behind the opt-in `tui` feature.
- Added the harness core: lossless `brief.md` / `PROGRESS.md` documents; the
  `init`, `harness status`, `intake`, `plan`, `feature`, and `resume` commands;
  original intake/planner prompts; a deterministic rule engine with protected
  critical rules; and an anti-sunk-cost worker that commits one step at a time.
- Added the v1 extensions: quota wait/resume with safety gates, a local redacted
  memory store with ranked retrieval and `memory` commands, the skill
  manifest/loading/suggestion system, and an MCP client.
- Added the terminal UI: a dense ratatui view (header, transcript with live
  streaming, always-visible footer, optional thinking panel, approval modal,
  slash commands, model/provider picker, transcript search, responsive collapse)
  snapshot-tested with a test backend.
- Updated pinned dependencies for security (`tokio` → 1.44.2,
  `tracing-subscriber` → 0.3.20); no MSRV change. Added editor/CI tooling and an
  opt-in pre-commit gate; CI runs tests under `cargo nextest` plus a
  supply-chain job (`cargo deny`, `cargo audit`).
