//! The `run_shell` builtin tool: shell command lines and direct program
//! invocations, with classification, timeout, and captured output.
//!
//! Extracted from `builtins.rs` to keep that file focused on the file/edit/
//! search tools. Shares the output cap with the rest of the builtins; everything
//! else here is shell-specific.

use std::time::Duration;

use async_trait::async_trait;
use localpilot_sandbox::{classify, CommandClass, Effect, ExactCommand};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::Value;

#[cfg(windows)]
use crate::builtins::CREATE_NO_WINDOW;
use crate::builtins::{binary_placeholder, looks_binary, MAX_OUTPUT_BYTES};
use crate::contract::{
    Idempotency, Postcondition, Reversibility, SideEffectClass, ToolContract, VerificationMethod,
};
use crate::error::ToolError;
use crate::tool::{
    detail_preview, parse_input, schema_for, ShellOutput, Tool, ToolContext, ToolOutput,
    ToolOutputPresentation,
};
use localpilot_core::ToolOutcome;

#[derive(Debug, Deserialize, JsonSchema)]
struct RunShellInput {
    /// Shell command line to execute through the platform shell.
    #[serde(default)]
    #[schemars(schema_with = "crate::schema_intent::command_string")]
    command: Option<String>,
    /// Program to execute directly when `args` is provided; otherwise treated as a shell command line.
    #[serde(default)]
    #[schemars(schema_with = "crate::schema_intent::command_string")]
    program: Option<String>,
    /// Arguments passed to `program` for direct execution.
    #[serde(default)]
    args: Vec<String>,
    /// Timeout in seconds. Defaults to 60.
    #[serde(default)]
    timeout_secs: Option<u64>,
}

const DEFAULT_TIMEOUT_SECS: u64 = 60;

pub(crate) enum RunShellExecution {
    Direct { program: String, args: Vec<String> },
    Shell { command: String },
}

struct NormalizedRunShellInput {
    execution: RunShellExecution,
    timeout_secs: Option<u64>,
}

/// Owns the spawned command's process tree until the child has been reaped.
/// Dropping an in-flight `run_shell` future must not orphan a shell wrapper's
/// grandchildren. Windows owns a kernel job; Unix signals the process group.
pub struct ProcessTreeGuard {
    #[cfg(not(windows))]
    pid: Option<u32>,
    #[cfg(windows)]
    job: Option<localpilot_winsec::ProcessJob>,
    drained: bool,
}

impl ProcessTreeGuard {
    /// Spawn only after the caller's command permission gate has allowed the
    /// prepared command. Ownership setup must complete before user code runs.
    ///
    /// # Errors
    /// Process/job setup failed; no unowned fallback is started.
    pub fn spawn(
        command: &mut tokio::process::Command,
    ) -> std::io::Result<(tokio::process::Child, Self)> {
        #[cfg(windows)]
        {
            let (child, job) = localpilot_winsec::spawn_in_job(command, CREATE_NO_WINDOW)?;
            Ok((
                child,
                Self {
                    job: Some(job),
                    drained: false,
                },
            ))
        }
        #[cfg(not(windows))]
        {
            command.kill_on_drop(true);
            #[cfg(unix)]
            command.process_group(0);
            let child = command.spawn()?;
            let guard = Self {
                pid: child.id(),
                drained: false,
            };
            Ok((child, guard))
        }
    }

    /// Request termination while retaining OS ownership for later confirmation.
    /// Release/wait the direct Child before `confirm_stopped`, especially on
    /// Windows where process handles can delay job accounting updates.
    pub async fn request_stop(&mut self) {
        #[cfg(windows)]
        if let Some(job) = &self.job {
            let _ = job.request_termination();
        }
        #[cfg(not(windows))]
        if let Some(pid) = self.pid {
            kill_process_tree(pid).await;
        }
    }

    /// Observe owned job/group emptiness within four seconds. An unsupported
    /// platform, failed observation or deadline returns false, never a clean pass.
    pub async fn confirm_stopped(&mut self) -> bool {
        if self.drained {
            return true;
        }
        let deadline = tokio::time::Instant::now() + Duration::from_secs(4);
        loop {
            #[cfg(windows)]
            let empty = match self.job.as_ref().map(|job| job.active_processes()) {
                Some(Ok(count)) => count == 0,
                _ => return false,
            };
            #[cfg(unix)]
            let empty = match self.pid {
                Some(pid) => match observed_process_group(pid).await {
                    Ok(present) => !present,
                    Err(_) => return false,
                },
                None => return false,
            };
            #[cfg(not(any(windows, unix)))]
            let empty = false;
            if empty {
                self.drained = true;
                #[cfg(windows)]
                {
                    self.job = None;
                }
                #[cfg(not(windows))]
                {
                    self.pid = None;
                }
                return true;
            }
            if tokio::time::Instant::now() >= deadline {
                return false;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    pub(crate) fn disarm(&mut self) {
        #[cfg(not(windows))]
        {
            self.pid = None;
        }
        #[cfg(windows)]
        {
            // A completed foreground call does not own session-long daemons.
            // Closing its job also retires descendants left behind by the leader.
            self.job = None;
        }
    }

    pub(crate) async fn kill(&mut self) {
        #[cfg(windows)]
        {
            self.job = None;
        }
        #[cfg(not(windows))]
        if let Some(pid) = self.pid {
            kill_process_tree(pid).await;
            self.pid = None;
        }
    }
}

#[cfg(unix)]
async fn observed_process_group(group: u32) -> std::io::Result<bool> {
    use tokio::io::AsyncReadExt;
    // An exit status from `kill -0` conflates absent processes with permission
    // refusal. Read the documented numeric process-group column instead, and
    // fail closed when the bounded observation cannot be established.
    tokio::time::timeout(Duration::from_secs(1), async {
        let program = ["/bin/ps", "/usr/bin/ps"]
            .into_iter()
            .find(|path| std::path::Path::new(path).is_file())
            .ok_or_else(|| {
                std::io::Error::new(
                    std::io::ErrorKind::NotFound,
                    "system process observer unavailable",
                )
            })?;
        let mut child = tokio::process::Command::new(program)
            .args(["-A", "-o", "pid=", "-o", "pgid="])
            .env("LC_ALL", "C")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .kill_on_drop(true)
            .spawn()?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| std::io::Error::other("missing process snapshot"))?;
        let mut bytes = Vec::new();
        stdout.take(1024 * 1024 + 1).read_to_end(&mut bytes).await?;
        let status = child.wait().await?;
        if !status.success() || bytes.len() > 1024 * 1024 {
            return Err(std::io::Error::other(
                "process snapshot unavailable or oversized",
            ));
        }
        let text = std::str::from_utf8(&bytes)
            .map_err(|_| std::io::Error::other("nonnumeric process snapshot"))?;
        let mut present = false;
        let mut observed_self = false;
        for line in text.lines().filter(|line| !line.trim().is_empty()) {
            let mut fields = line.split_whitespace();
            let pid = fields.next().and_then(|s| s.parse::<u32>().ok());
            let pgid = fields.next().and_then(|s| s.parse::<u32>().ok());
            if pid.is_none() || pgid.is_none() || fields.next().is_some() {
                return Err(std::io::Error::other("invalid process-group snapshot"));
            }
            present |= pgid == Some(group);
            observed_self |= pid == Some(std::process::id());
        }
        if !observed_self {
            return Err(std::io::Error::other("incomplete process-group snapshot"));
        }
        Ok(present)
    })
    .await
    .map_err(|_| std::io::Error::new(std::io::ErrorKind::TimedOut, "process snapshot timed out"))?
}

impl Drop for ProcessTreeGuard {
    fn drop(&mut self) {
        #[cfg(not(windows))]
        if let Some(pid) = self.pid.take() {
            kill_process_tree_detached(pid);
        }
    }
}

/// Resolve the `command` / `program` + `args` fields shared by `run_shell` and
/// `run_background` into a single execution: a `command` (or a bare `program`
/// with no args) runs through the platform shell; a `program` with `args` runs
/// directly. Returns [`ToolError::InvalidInput`] when neither is usable.
pub(crate) fn normalize_execution(
    command: Option<String>,
    program: Option<String>,
    args: Vec<String>,
) -> Result<RunShellExecution, ToolError> {
    if let Some(command) = command {
        let command = command.trim().to_string();
        if command.is_empty() {
            return Err(ToolError::InvalidInput(
                "command must not be empty".to_string(),
            ));
        }
        // `command` runs through the platform shell. Silently dropping a
        // `program` or `args` sent with it would run something other than the
        // caller meant, so only a `program` that names that same shell is
        // accepted alongside it.
        if !args.is_empty() {
            return Err(ToolError::InvalidInput(
                "pass either `command` (one shell command line) or `program` with `args`, not both; `args` would be ignored next to `command`".to_string(),
            ));
        }
        if let Some(program) = program.as_deref().map(str::trim) {
            if !program.is_empty() && !names_platform_shell(program) {
                return Err(ToolError::InvalidInput(format!(
                    "`command` runs through {}, not `{program}`; to run `{program}`, put it inside `command` or pass `program` with `args` and no `command`",
                    platform_shell_label()
                )));
            }
        }
        return Ok(RunShellExecution::Shell { command });
    }

    let Some(program) = program else {
        return Err(ToolError::InvalidInput(
            "expected `command` or `program`".to_string(),
        ));
    };
    let program = program.trim().to_string();
    if program.is_empty() {
        return Err(ToolError::InvalidInput(
            "program must not be empty".to_string(),
        ));
    }

    if args.is_empty() {
        return Ok(RunShellExecution::Shell { command: program });
    }

    Ok(RunShellExecution::Direct { program, args })
}

/// Whether `program` names the shell that `command` lines run through, so it
/// is redundant rather than conflicting next to `command`.
fn names_platform_shell(program: &str) -> bool {
    let base = std::path::Path::new(program)
        .file_name()
        .map(|name| name.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    let base = base.strip_suffix(".exe").unwrap_or(&base);
    #[cfg(windows)]
    {
        matches!(base, "pwsh" | "powershell")
    }
    #[cfg(not(windows))]
    {
        let configured = std::env::var("SHELL").ok().and_then(|shell| {
            std::path::Path::new(&shell)
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
        });
        base == "sh" || configured.as_deref() == Some(base)
    }
}

fn platform_shell_label() -> &'static str {
    #[cfg(windows)]
    {
        "PowerShell"
    }
    #[cfg(not(windows))]
    {
        "the login shell"
    }
}

fn normalize_run_shell_input(input: RunShellInput) -> Result<NormalizedRunShellInput, ToolError> {
    Ok(NormalizedRunShellInput {
        execution: normalize_execution(input.command, input.program, input.args)?,
        timeout_secs: input.timeout_secs,
    })
}

pub(crate) fn split_command_line(command: &str) -> Result<Vec<String>, ToolError> {
    let mut parts = Vec::new();
    let mut current = String::new();
    let mut quote = None;

    for ch in command.trim().chars() {
        match (quote, ch) {
            (Some(q), c) if c == q => quote = None,
            (None, '"' | '\'') => quote = Some(ch),
            (None, c) if c.is_whitespace() => {
                if !current.is_empty() {
                    parts.push(std::mem::take(&mut current));
                }
            }
            _ => current.push(ch),
        }
    }

    if quote.is_some() {
        return Err(ToolError::Failed(
            "malformed command line: unterminated quote".to_string(),
        ));
    }
    if !current.is_empty() {
        parts.push(current);
    }
    Ok(parts)
}

fn command_text(program: &str, args: &[String]) -> String {
    if args.is_empty() {
        program.to_string()
    } else {
        format!("{program} {}", args.join(" "))
    }
}

pub(crate) fn execution_text(execution: &RunShellExecution) -> String {
    match execution {
        RunShellExecution::Direct { program, args } => command_text(program, args),
        RunShellExecution::Shell { command } => command.clone(),
    }
}

/// Whether a `run_shell` call, as the model wrote it, can only read files. A
/// call that does not parse is not read-only.
#[must_use]
pub fn shell_call_is_read_only(input: &Value) -> bool {
    serde_json::from_value::<RunShellInput>(input.clone())
        .ok()
        .and_then(|input| normalize_run_shell_input(input).ok())
        .is_some_and(|normalized| {
            // Also a `( read-only pipeline ).Property` read, which the effect
            // classifier leaves opaque: this check only decides what the work
            // envelope still lets through after a refused write.
            crate::command_paths::is_read_only_with_property_reads(&normalized.execution)
        })
}

pub(crate) fn execution_class(execution: &RunShellExecution) -> Result<CommandClass, ToolError> {
    match execution {
        RunShellExecution::Direct { program, args } => Ok(classify(program, args)),
        RunShellExecution::Shell { command } => classify_shell_command(command),
    }
}

fn classify_shell_command(command: &str) -> Result<CommandClass, ToolError> {
    let parts = split_command_line(command)?;
    let Some((program, args)) = parts.split_first() else {
        return Err(ToolError::InvalidInput(
            "command must not be empty".to_string(),
        ));
    };
    if has_shell_metachar(command) {
        return Ok(CommandClass::Unknown);
    }
    Ok(classify(program, args))
}

fn has_shell_metachar(command: &str) -> bool {
    command.chars().any(|ch| {
        matches!(
            ch,
            '\n' | '\r'
                | '|'
                | '&'
                | ';'
                | '<'
                | '>'
                | '('
                | ')'
                | '`'
                | '$'
                | '*'
                | '?'
                | '{'
                | '}'
                | '['
                | ']'
                | '%'
                | '!'
        )
    })
}

fn command_output(code: i32, stdout: &str, stderr: &str) -> String {
    format!("exit: {code}\n--- stdout ---\n{stdout}\n--- stderr ---\n{stderr}")
}

fn cap_shell_streams(code: i32, stdout: String, stderr: String) -> (String, String, bool) {
    let overhead = command_output(code, "", "").len();
    let budget = MAX_OUTPUT_BYTES.saturating_sub(overhead);
    if stdout.len().saturating_add(stderr.len()) <= budget {
        return (stdout, stderr, false);
    }

    const MARKER: &str = "\n... [output truncated]";
    let payload_budget = budget.saturating_sub(MARKER.len());
    if stdout.len() > payload_budget {
        let end = floor_char_boundary(&stdout, payload_budget);
        return (format!("{}{}", &stdout[..end], MARKER), String::new(), true);
    }

    let remaining = payload_budget.saturating_sub(stdout.len());
    let end = floor_char_boundary(&stderr, remaining);
    (stdout, format!("{}{}", &stderr[..end], MARKER), true)
}

fn floor_char_boundary(text: &str, mut index: usize) -> usize {
    index = index.min(text.len());
    while index > 0 && !text.is_char_boundary(index) {
        index -= 1;
    }
    index
}

/// Render a captured stream as text, substituting a placeholder when the bytes
/// look binary so raw control bytes never reach the model context.
pub(crate) fn render_stream(bytes: &[u8]) -> String {
    if looks_binary(bytes) {
        binary_placeholder(bytes.len())
    } else {
        strip_terminal_escapes(&String::from_utf8_lossy(bytes))
    }
}

/// Remove terminal escape sequences (colours, cursor movement, window titles)
/// from captured output. Children are asked for plain output through
/// `NO_COLOR`, but not every program honours it, and the sequences carry no
/// meaning for the model while costing tokens and splitting words.
pub(crate) fn strip_terminal_escapes(text: &str) -> String {
    const ESC: char = '\u{1b}';
    const CSI: char = '\u{9b}';
    const BEL: char = '\u{7}';
    if !text.contains(ESC) && !text.contains(CSI) {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        let csi = match ch {
            CSI => true,
            ESC => match chars.peek() {
                Some('[') => {
                    chars.next();
                    true
                }
                Some(']') => {
                    // OSC: runs to BEL or ST (ESC backslash).
                    chars.next();
                    while let Some(next) = chars.next() {
                        if next == BEL {
                            break;
                        }
                        if next == ESC && chars.peek() == Some(&'\\') {
                            chars.next();
                            break;
                        }
                    }
                    false
                }
                Some(_) => {
                    // A two-character escape such as ESC = or ESC 7.
                    chars.next();
                    false
                }
                None => false,
            },
            _ => {
                out.push(ch);
                continue;
            }
        };
        if csi {
            // Parameter and intermediate characters, then one final in @..~.
            for next in chars.by_ref() {
                if ('\u{40}'..='\u{7e}').contains(&next) {
                    break;
                }
            }
        }
    }
    out
}

pub(crate) fn shell_program_and_args(command: &str) -> (String, Vec<String>) {
    #[cfg(windows)]
    {
        // Prefer PowerShell 7+ (`pwsh`) when it is on PATH: it supports the
        // `&&`/`||` pipeline-chain operators that Windows PowerShell 5.1
        // (`powershell.exe`) does not, so a chained command the model emits
        // (`cargo build && cargo test`) actually runs instead of erroring — which
        // is what taught the model junk "PowerShell doesn't support `&&`" lessons.
        // Fall back to the always-present `powershell.exe` when `pwsh` is absent;
        // this is "prefer", not "require". Both take the same flags.
        let program = windows_shell_program();
        (
            program.to_string(),
            vec![
                "-NoProfile".to_string(),
                "-NonInteractive".to_string(),
                "-Command".to_string(),
                command.to_string(),
            ],
        )
    }
    #[cfg(not(windows))]
    {
        let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/sh".to_string());
        (shell, vec!["-lc".to_string(), command.to_string()])
    }
}

/// The Windows shell program to wrap a command with: `pwsh.exe` (PowerShell 7+)
/// when it is on PATH, else `powershell.exe` (Windows PowerShell 5.1, always
/// present). The detection is run once and cached for the process — PATH does not
/// change mid-session and a per-command PATH scan would be wasteful.
#[cfg(windows)]
fn windows_shell_program() -> &'static str {
    use std::sync::OnceLock;
    static SHELL: OnceLock<&'static str> = OnceLock::new();
    SHELL.get_or_init(|| {
        if executable_on_path("pwsh.exe") {
            "pwsh.exe"
        } else {
            "powershell.exe"
        }
    })
}

/// Whether `exe` is found in one of the `PATH` directories. A plain filesystem
/// lookup — no process is spawned to probe for it.
#[cfg(windows)]
fn executable_on_path(exe: &str) -> bool {
    let Some(path) = std::env::var_os("PATH") else {
        return false;
    };
    std::env::split_paths(&path).any(|dir| dir.join(exe).is_file())
}

/// Program basenames that are long-running servers/watchers whenever they lead a
/// command, regardless of arguments (`nodemon app.js`, `serve ./dist`).
const ALWAYS_SERVER_PROGRAMS: &[&str] =
    &["nodemon", "caddy", "serve", "http-server", "live-server"];

/// Dev tools that are long-running only for their server subcommands — they also
/// have one-shot subcommands (`vite build`, `next build`) that must not match.
const DEV_TOOL_PROGRAMS: &[&str] = &["vite", "next", "nuxt"];

/// Package managers and runtimes whose `dev`/`start`/`serve`/`watch` script (or
/// `run`/`task` script of that name) starts a long-running process.
const PACKAGE_LAUNCHERS: &[&str] = &[
    "npm", "pnpm", "yarn", "bun", "deno", "npx", "pnpx", "bunx", "node",
];

/// Script/subcommand names that denote a long-running process.
const LONG_RUNNING_SCRIPTS: &[&str] = &["dev", "start", "serve", "watch"];

/// The basename of `program`, lowercased and stripped of a Windows launcher
/// extension, so `C:\\tools\\bun.exe` and `bun` compare equal.
fn program_stem(program: &str) -> String {
    let base = program.rsplit(['/', '\\']).next().unwrap_or(program);
    let base = base
        .strip_suffix(".exe")
        .or_else(|| base.strip_suffix(".cmd"))
        .or_else(|| base.strip_suffix(".bat"))
        .unwrap_or(base);
    base.to_lowercase()
}

/// The lowercased program-and-argument tokens of an execution.
fn execution_tokens(execution: &RunShellExecution) -> Vec<String> {
    let raw = match execution {
        RunShellExecution::Direct { program, args } => {
            let mut v = Vec::with_capacity(args.len() + 1);
            v.push(program.clone());
            v.extend(args.iter().cloned());
            v
        }
        RunShellExecution::Shell { command } => split_command_line(command).unwrap_or_default(),
    };
    raw.into_iter().map(|t| t.to_lowercase()).collect()
}

/// Whether an execution looks like a long-running server or watcher — a command
/// that does not exit on its own and so belongs in `run_background` rather than
/// `run_shell`. Deliberately conservative: it recognizes clear dev-server and
/// watch launchers and leaves ambiguous cases (e.g. `bun run index.ts`) to the
/// `run_shell` timeout path, so a short command is never wrongly diverted.
pub(crate) fn looks_long_running(execution: &RunShellExecution) -> bool {
    let tokens = execution_tokens(execution);
    let Some((first, rest)) = tokens.split_first() else {
        return false;
    };
    let stem = program_stem(first);

    // A persistent `--watch` flag anywhere keeps any of these commands alive.
    if rest.iter().any(|t| t == "--watch" || t == "-w") {
        return true;
    }

    // An always-server launcher leading the command.
    if ALWAYS_SERVER_PROGRAMS.contains(&stem.as_str()) {
        return true;
    }

    // The first non-flag argument after the launcher: the script or subcommand.
    // `run`/`task` indirection (`npm run dev`, `deno task dev`) is unwrapped to
    // the script name that follows.
    let non_flags: Vec<&str> = rest
        .iter()
        .map(String::as_str)
        .filter(|t| !t.starts_with('-'))
        .collect();
    let script = match non_flags.first() {
        Some(&("run" | "task")) => non_flags.get(1).copied(),
        other => other.copied(),
    };

    if DEV_TOOL_PROGRAMS.contains(&stem.as_str()) {
        // `vite` / `next` / `nuxt`: a server subcommand, or bare (defaults to dev).
        return script.is_none_or(|s| LONG_RUNNING_SCRIPTS.contains(&s));
    }

    if PACKAGE_LAUNCHERS.contains(&stem.as_str()) {
        return script.is_some_and(|s| LONG_RUNNING_SCRIPTS.contains(&s));
    }

    false
}

pub struct RunShell;

#[async_trait]
impl Tool for RunShell {
    fn name(&self) -> &'static str {
        "run_shell"
    }
    fn contract(&self) -> ToolContract {
        ToolContract {
            model_description: "Run a shell command line or program in the workspace.",
            // A shell command can do anything, so the contract is conservative:
            // potentially destructive, not automatically reversible, and its
            // general effects cannot be cheaply verified beyond exit status.
            side_effect: SideEffectClass::Destructive,
            reversibility: Reversibility::Irreversible,
            idempotency: Idempotency::Unknown,
            postconditions: &[Postcondition::ResultStatus],
            verification: VerificationMethod::Unverifiable,
            ..ToolContract::default()
        }
    }
    fn approval_detail(&self, input: &Value) -> String {
        // The user must see the full command line they are approving.
        parse_input(input)
            .and_then(normalize_run_shell_input)
            .map(|input| detail_preview(&execution_text(&input.execution)))
            .unwrap_or_default()
    }
    fn description(&self) -> &'static str {
        #[cfg(windows)]
        {
            "Run with timeout: program+args directly; command uses pwsh, else PowerShell 5.1 (no &&)."
        }
        #[cfg(not(windows))]
        {
            "Run a shell command or direct program invocation with a timeout."
        }
    }
    fn exact_command(&self, input: &Value) -> Option<ExactCommand> {
        let input = parse_input(input)
            .and_then(normalize_run_shell_input)
            .ok()?;
        match input.execution {
            RunShellExecution::Direct { program, args } => Some(ExactCommand { program, args }),
            RunShellExecution::Shell { .. } => None,
        }
    }
    fn schema(&self) -> Value {
        schema_for::<RunShellInput>()
    }
    fn permission_denial_target(&self, input: &Value) -> Value {
        let Ok(input) = parse_input(input).and_then(normalize_run_shell_input) else {
            return input.clone();
        };
        // Preserve mode and all execution arguments: a structured correction
        // can match a grant; another interpreter or argument can change targets.
        match input.execution {
            RunShellExecution::Direct { program, args } => {
                serde_json::json!({"program":program,"args":args})
            }
            RunShellExecution::Shell { command } => serde_json::json!({"command":command}),
        }
    }
    fn effects(&self, input: &Value, ctx: &ToolContext<'_>) -> Result<Vec<Effect>, ToolError> {
        let input: RunShellInput = parse_input(input)?;
        let input = normalize_run_shell_input(input)?;
        crate::command_paths::effects(&input.execution, ctx)
    }
    async fn invoke(&self, input: Value, ctx: &ToolContext<'_>) -> Result<ToolOutput, ToolError> {
        let input: RunShellInput = parse_input(&input)?;
        let input = normalize_run_shell_input(input)?;

        // A recognized dev-server or watcher never exits, so running it here
        // would only block until the timeout and then kill it. Point the model at
        // `run_background` instead of waiting. Ambiguous commands are not diverted
        // here — the timeout path below carries the same hint if they hang.
        if looks_long_running(&input.execution) {
            let detail = execution_text(&input.execution);
            return Ok(ToolOutput::ok(format!(
                "`{detail}` looks like a long-running server or watcher, which would \
                 block this call until it timed out. Start it with the `run_background` \
                 tool instead; then use `run_background` again to read its logs or stop it."
            )));
        }

        let timeout = Duration::from_secs(input.timeout_secs.unwrap_or(DEFAULT_TIMEOUT_SECS));

        let (program, args) = match input.execution {
            RunShellExecution::Direct { program, args } => (program, args),
            RunShellExecution::Shell { command } => shell_program_and_args(&command),
        };

        let mut command = tokio::process::Command::new(&program);
        command
            .args(&args)
            // The de-verbatim spawn cwd: a launched shell cannot `cd` into the
            // verbatim `\\?\…` containment root, so it must run in `process_dir()`.
            .current_dir(ctx.workspace.process_dir())
            // Never inherit the interactive console's stdin: the child (and its
            // grandchildren under the shell wrapper) would share the TUI's input
            // handle, and any of them that reads stdin steals the user's
            // keystrokes — including the Ctrl+C key event raw mode relies on.
            // A command that needs input gets immediate EOF instead of hanging.
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            // Captured output is read by the model, not a terminal: ask for
            // plain text (PowerShell 7.4+ and most CLIs honour NO_COLOR).
            .env("NO_COLOR", "1")
            // We reap the whole process tree explicitly on timeout (below). Do not
            // let a dropped future kill only the immediate child: on Windows that
            // kills the shell wrapper first and orphans the grandchild that is the
            // real workload (a hung test run can hold gigabytes).
            .kill_on_drop(false);
        // On Unix, lead a new process group so a timeout can signal the whole tree
        // with a single negative-pid kill, even after the group leader exits. The
        // new group is also never the terminal's foreground group, so a child
        // that opens `/dev/tty` directly gets SIGTTIN/SIGTTOU instead of the
        // TUI's keystrokes or terminal modes.
        #[cfg(unix)]
        command.process_group(0);
        // On Windows, give the child its own invisible console instead of
        // attaching it to the TUI's. A shared console lets any child (or
        // grandchild) read the console input buffer via CONIN$ — stealing
        // keystrokes even with a null stdin — or re-cook the shared console
        // mode with SetConsoleMode, breaking raw mode and the keyboard
        // protocol out from under crossterm.
        #[cfg(windows)]
        command.creation_flags(CREATE_NO_WINDOW);

        let scratch = ctx.workspace.scratch_process_dir();
        crate::command_paths::scratch_environment(&mut command, scratch.as_deref());
        let (child, mut process_tree) = ProcessTreeGuard::spawn(&mut command)
            .map_err(|e| ToolError::Failed(format!("failed to start {program}: {e}")))?;
        let output = match tokio::time::timeout(timeout, child.wait_with_output()).await {
            Ok(Ok(output)) => {
                process_tree.disarm();
                output
            }
            Ok(Err(e)) => {
                process_tree.kill().await;
                return Err(ToolError::Failed(e.to_string()));
            }
            Err(_) => {
                process_tree.kill().await;
                return Err(ToolError::Failed(format!(
                    "command timed out after {}s. If this is a long-running server or \
                     watcher, start it with the `run_background` tool instead.",
                    timeout.as_secs()
                )));
            }
        };

        let stdout = render_stream(&output.stdout);
        let stderr = render_stream(&output.stderr);
        let code = output.status.code().unwrap_or(-1);
        let text = command_output(code, &stdout, &stderr);
        let (presentation_stdout, presentation_stderr, presentation_truncated) =
            cap_shell_streams(code, stdout, stderr);
        let outcome = if output.status.success() {
            ToolOutcome::Ok
        } else {
            // A completed command that exited non-zero is the world saying no,
            // not the tool breaking: spawn, wait and capture all worked.
            ToolOutcome::ReportedFailure
        };
        Ok(ToolOutput {
            text,
            outcome,
            truncated: presentation_truncated,
            image: None,
            presentation: Some(ToolOutputPresentation::Shell(ShellOutput {
                exit_code: code,
                stdout: presentation_stdout,
                stderr: presentation_stderr,
            })),
            touches: Vec::new(),
            unavailable_backend: None,
            guidance: Vec::new(),
        })
    }
}

/// Kill a timed-out command's entire process tree. `kill_on_drop` reaps only the
/// immediate child; a shell-wrapped command (`cmd /c` / `sh -c`) leaves its real
/// workload as a grandchild that would otherwise orphan and leak — a hung test
/// run or runaway model solution can hold gigabytes for the rest of the session.
/// On Windows `taskkill /T` walks and force-kills the child tree; on Unix the
/// child leads its own process group (set at spawn), so a negative pid signals
/// the whole group even after the leader exits. Best-effort: an unreapable
/// process is the OS's to report, never surfaced as a tool error.
pub async fn kill_process_tree(pid: u32) {
    #[cfg(windows)]
    {
        let _ = tokio::process::Command::new("taskkill")
            .args(["/T", "/F", "/PID", &pid.to_string()])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .await;
    }
    #[cfg(unix)]
    {
        // `-s KILL` and the `--` separator are both required: procps `kill`
        // parses `-KILL -1234` as two option words, exits 0, and signals
        // nothing at all — a silent no-op that left every timed-out tree alive.
        let Some(program) = system_kill() else {
            return;
        };
        let _ = tokio::process::Command::new(program)
            .args(["-s", "KILL", "--", &format!("-{pid}")])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .kill_on_drop(true)
            .status()
            .await;
    }
    #[cfg(not(any(windows, unix)))]
    {
        let _ = pid;
    }
}

/// The same reap, for callers that cannot await: a UI command running off the
/// turn loop, or the session-close path. Fire-and-forget by design — the point
/// is that the signal reaches the *group* before the caller forgets the child,
/// so nothing is left holding an inherited pipe or a port.
#[cfg(not(windows))]
pub(crate) fn kill_process_tree_detached(pid: u32) {
    #[cfg(unix)]
    {
        // See the note in `kill_process_tree`: without `-s`/`--` this signals
        // nothing and still reports success.
        let Some(program) = system_kill() else {
            return;
        };
        let _ = std::process::Command::new(program)
            .args(["-s", "KILL", "--", &format!("-{pid}")])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn();
    }
    #[cfg(not(any(windows, unix)))]
    {
        let _ = pid;
    }
}

#[cfg(unix)]
fn system_kill() -> Option<&'static str> {
    ["/bin/kill", "/usr/bin/kill"]
        .into_iter()
        .find(|path| std::path::Path::new(path).is_file())
}

#[cfg(test)]
mod tests {
    use super::*;
    use localpilot_sandbox::{Interactivity, Workspace};
    use serde_json::json;

    #[test]
    fn a_property_read_check_after_a_refused_write_counts_as_read_only() {
        let check = json!({
            "command": "(Get-Content index.html | Measure-Object -Line).Lines; Get-Content index.html -Tail 5"
        });
        assert!(shell_call_is_read_only(&check));
        // A group that could change something is still not provably read-only.
        for command in [
            "(Get-Content index.html).Delete()",
            "(Get-Content index.html | ForEach-Object { Remove-Item $_ }).Lines",
            "(Get-Content index.html).Lines; Set-Content index.html x",
        ] {
            assert!(
                !shell_call_is_read_only(&json!({ "command": command })),
                "{command}"
            );
        }
    }

    fn effects_of(value: Value) -> Vec<Effect> {
        let dir = tempfile::tempdir().unwrap();
        let ws = Workspace::new(dir.path()).unwrap();
        let ctx = ToolContext {
            workspace: &ws,
            interactivity: Interactivity::Interactive,
            trusted: true,
            retention: None,
            processes: None,
            agents: None,
            prompter: None,
            peers: None,
            web: None,
        };
        RunShell.effects(&value, &ctx).unwrap()
    }

    #[tokio::test]
    async fn run_shell_times_out_and_reaps_a_hung_command() {
        let dir = tempfile::tempdir().unwrap();
        let ws = Workspace::new(dir.path()).unwrap();
        let ctx = ToolContext {
            workspace: &ws,
            interactivity: Interactivity::Interactive,
            trusted: true,
            retention: None,
            processes: None,
            agents: None,
            prompter: None,
            peers: None,
            web: None,
        };
        // A command that sleeps well past the 1s timeout: the timeout path must
        // return a "timed out" error and exercise the tree-reap (kill_process_tree
        // runs in this branch). Not a dev-server/watcher, so it is not diverted.
        #[cfg(windows)]
        let command = "ping 127.0.0.1 -n 10";
        #[cfg(unix)]
        let command = "sleep 10";
        let input = json!({ "command": command, "timeout_secs": 1 });
        let err = RunShell.invoke(input, &ctx).await.unwrap_err();
        assert!(
            format!("{err:?}").contains("timed out"),
            "expected a timeout error, got {err:?}"
        );
    }

    #[tokio::test]
    async fn run_shell_never_hands_the_interactive_stdin_to_the_child() {
        // `sort` with no input file reads stdin until EOF. With an inherited
        // interactive stdin the child would sit consuming the console's input
        // — stealing the TUI's keystrokes — until the timeout reaped it. With
        // stdin nulled it sees immediate EOF and exits at once.
        let dir = tempfile::tempdir().unwrap();
        let ws = Workspace::new(dir.path()).unwrap();
        let ctx = ToolContext {
            workspace: &ws,
            interactivity: Interactivity::Interactive,
            trusted: true,
            retention: None,
            processes: None,
            agents: None,
            prompter: None,
            peers: None,
            web: None,
        };
        let input = json!({ "program": "sort", "timeout_secs": 10 });
        let output = RunShell
            .invoke(input, &ctx)
            .await
            .expect("sort on a null stdin must exit promptly, not hit the timeout");
        assert!(
            !output.is_error(),
            "sort on a null stdin should exit cleanly: {}",
            output.text
        );
        let Some(ToolOutputPresentation::Shell(shell)) = output.presentation else {
            panic!("run_shell must retain typed captured streams");
        };
        assert_eq!(shell.exit_code, 0);
        assert!(shell.stdout.is_empty());
        assert!(shell.stderr.is_empty());
    }

    #[test]
    fn structured_shell_stream_cap_preserves_utf8_and_the_typed_exit_code() {
        let stdout = "界".repeat(MAX_OUTPUT_BYTES);
        let (stdout, stderr, truncated) = cap_shell_streams(7, stdout, "late stderr".to_string());
        let rendered = command_output(7, &stdout, &stderr);
        assert!(truncated);
        assert!(rendered.len() <= MAX_OUTPUT_BYTES);
        assert!(stdout.ends_with("... [output truncated]"));
        assert!(stderr.is_empty());
    }

    #[tokio::test]
    async fn dropping_run_shell_reaps_the_process_tree_before_a_grandchild_can_write() {
        let dir = tempfile::tempdir().unwrap();
        let ws = Workspace::new(dir.path()).unwrap();
        let ctx = ToolContext {
            workspace: &ws,
            interactivity: Interactivity::Interactive,
            trusted: true,
            retention: None,
            processes: None,
            agents: None,
            prompter: None,
            peers: None,
            web: None,
        };
        let started = dir.path().join("started.txt");
        let leaked = dir.path().join("leaked.txt");
        // How long the fixture waits before its grandchild writes. It must be
        // well past the reaper's worst case: on a loaded Windows runner a
        // cold, detached `taskkill /T` alone has taken more than the 3 s this
        // used to allow (LocalHub#198). `ping -n N` waits about N-1 seconds.
        const DELAY_SECS: u64 = 10;
        #[cfg(windows)]
        const DELAY_PINGS: u64 = DELAY_SECS + 1;

        #[cfg(windows)]
        let input = json!({
            "program": "powershell.exe",
            "args": [
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                format!(
                    "Set-Content -LiteralPath '{}' -Value ready; ping.exe -n {DELAY_PINGS} 127.0.0.1 | Out-Null; Set-Content -LiteralPath '{}' -Value leaked",
                    started.display().to_string().replace('\'', "''"),
                    leaked.display().to_string().replace('\'', "''")
                )
            ],
            "timeout_secs": 30
        });
        #[cfg(not(windows))]
        let input = json!({
            "program": "sh",
            "args": [
                "-c",
                format!(
                    "printf ready > '{}'; sleep {DELAY_SECS}; printf leaked > '{}'",
                    started.display(),
                    leaked.display()
                )
            ],
            "timeout_secs": 30
        });

        let mut invocation = Box::pin(RunShell.invoke(input, &ctx));
        // Generous: this waits for a cold PowerShell to start, which is not
        // what the test measures and can take several seconds on a loaded
        // Windows runner.
        tokio::time::timeout(Duration::from_secs(30), async {
            loop {
                tokio::select! {
                    result = &mut invocation => {
                        panic!("fixture command exited before cancellation: {result:?}")
                    }
                    () = tokio::time::sleep(Duration::from_millis(20)) => {
                        if started.is_file() {
                            break;
                        }
                    }
                }
            }
        })
        .await
        .expect("fixture command should publish its started marker");

        drop(invocation);
        tokio::time::sleep(Duration::from_secs(DELAY_SECS + 2)).await;
        assert!(
            !leaked.exists(),
            "a dropped run_shell future must reap the delayed process tree"
        );
    }

    fn reads_a_secret(effects: &[Effect]) -> bool {
        effects.iter().any(|e| {
            matches!(
                e,
                Effect::ReadPath {
                    secret_like: true,
                    ..
                }
            )
        })
    }

    fn reads_outside_workspace(effects: &[Effect]) -> bool {
        effects.iter().any(|e| {
            matches!(
                e,
                Effect::ReadPath {
                    inside_workspace: false,
                    ..
                }
            )
        })
    }

    #[test]
    fn a_read_only_command_reading_a_secret_is_gated() {
        // `cat`/`type` of a credential file would otherwise be auto-allowed and
        // pull the secret into model context. It now carries a gated ReadPath.
        assert!(reads_a_secret(&effects_of(
            json!({ "program": "cat", "args": [".env"] })
        )));
        assert!(reads_a_secret(&effects_of(
            json!({ "program": "cat", "args": ["/home/u/.ssh/id_rsa"] })
        )));
        // The shell-string form is gated too.
        assert!(reads_a_secret(&effects_of(
            json!({ "command": "cat .env" })
        )));
    }

    #[test]
    fn a_read_only_command_reading_outside_the_workspace_is_gated() {
        let outside = if cfg!(windows) {
            "C:/Windows/System32/drivers/etc/hosts"
        } else {
            "/etc/hosts"
        };
        assert!(reads_outside_workspace(&effects_of(
            json!({ "program": "cat", "args": [outside] })
        )));
    }

    #[test]
    fn an_ordinary_in_workspace_read_is_not_gated() {
        let effects = effects_of(json!({ "program": "cat", "args": ["src/main.rs"] }));
        assert!(!reads_a_secret(&effects));
        assert!(!reads_outside_workspace(&effects));
        // Declared targets retain the ordinary read-only permission decision.
        let engine = localpilot_sandbox::PermissionEngine::new(
            localpilot_sandbox::Profile::Default,
            Vec::new(),
        );
        for effect in effects {
            assert_eq!(
                engine.decide(&localpilot_sandbox::PermissionRequest {
                    tool: "run_shell".into(),
                    effect,
                    interactivity: localpilot_sandbox::Interactivity::NonInteractive,
                    trusted: true,
                    detail: String::new(),
                }),
                localpilot_sandbox::Decision::Allow
            );
        }
    }

    fn long_running(command: &str) -> bool {
        looks_long_running(&RunShellExecution::Shell {
            command: command.to_string(),
        })
    }

    #[test]
    fn dev_servers_and_watchers_are_recognized_as_long_running() {
        for command in [
            "npm run dev",
            "pnpm dev",
            "yarn start",
            "npm run start",
            "bun serve",
            "bun dev",
            "bun run dev",
            "deno task dev",
            "vite",
            "next dev",
            "nuxt dev",
            "nodemon app.js",
            "serve ./dist",
            "jest --watch",
        ] {
            assert!(long_running(command), "`{command}` should be long-running");
        }
    }

    #[test]
    fn one_shot_commands_are_not_recognized_as_long_running() {
        for command in [
            "npm run build",
            "npm install",
            "bun run index.ts",
            "vite build",
            "next build",
            "ls -la",
            "cargo test",
            "echo hello",
            "git status",
        ] {
            assert!(
                !long_running(command),
                "`{command}` should not be diverted to run_background"
            );
        }
    }

    #[test]
    fn recognition_handles_direct_program_form_and_windows_extensions() {
        assert!(looks_long_running(&RunShellExecution::Direct {
            program: "npm".to_string(),
            args: vec!["run".to_string(), "dev".to_string()],
        }));
        assert!(looks_long_running(&RunShellExecution::Direct {
            program: "C:\\tools\\bun.exe".to_string(),
            args: vec!["serve".to_string()],
        }));
    }

    #[test]
    fn command_with_args_is_refused_instead_of_dropping_the_args() {
        let result = normalize_execution(
            Some("cmd /c dir".to_string()),
            None,
            vec!["Test-Path x".to_string()],
        );
        assert!(
            matches!(result, Err(ToolError::InvalidInput(message)) if message.contains("not both"))
        );
    }

    #[test]
    fn command_with_a_foreign_program_is_refused() {
        let result =
            normalize_execution(Some("dir".to_string()), Some("cmd".to_string()), Vec::new());
        assert!(
            matches!(result, Err(ToolError::InvalidInput(message)) if message.contains("`cmd`"))
        );
    }

    #[test]
    fn command_with_the_platform_shell_named_as_program_still_runs() {
        let shell = if cfg!(windows) { "pwsh" } else { "sh" };
        let result = normalize_execution(
            Some("echo hi".to_string()),
            Some(shell.to_string()),
            Vec::new(),
        );
        assert!(matches!(result, Ok(RunShellExecution::Shell { command }) if command == "echo hi"));
    }

    #[test]
    fn terminal_escapes_are_stripped_from_captured_output() {
        let raw = "\u{1b}[32;1mName\u{1b}[0m\r\n\u{1b}[32;1m----\u{1b}[0m\r\nfile\u{1b}]0;title\u{7}\n\u{1b}=done";
        assert_eq!(strip_terminal_escapes(raw), "Name\r\n----\r\nfile\ndone");
        assert_eq!(render_stream(b"\x1b[31mred\x1b[0m"), "red");
        assert_eq!(
            strip_terminal_escapes("plain [text] stays"),
            "plain [text] stays"
        );
    }
}
