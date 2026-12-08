//! The tool registry and permission-gated dispatch.

use localpilot_config::redact::redact;
use localpilot_core::{ToolCall, ToolOutcome, ToolResult};
use localpilot_sandbox::{
    Approver, Decision, Effect, ExactCommand, PermissionEngine, PermissionRequest, Profile,
};
use serde_json::Value;

use crate::contract::{Confirmation, Reversibility};

use crate::builtins::{
    AppendFile, ApplyPatch, Delegate, EditFile, Fetch, FindFiles, GitAdd, GitCommit, GitDiff,
    GitLog, GitRestore, GitStatus, ListFiles, MultiEdit, ReadFile, ReadImage, ReadToolOutput,
    ReplaceInFile, SearchText, UpdatePlan, WebSearch, WriteFile,
};
use crate::builtins_ask::AskUser;
use crate::builtins_background::RunBackground;
use crate::builtins_shell::RunShell;
use crate::builtins_swarm::Swarm;
use crate::catalog::{Catalog, ToolSource};
use crate::tool::{FileReadLimits, ShellOutput, Tool, ToolContext, ToolOutputPresentation};

/// Context-size bound on a tool result. Output beyond this is kept as head +
/// tail in context, with the full text spilled to the retention store under
/// the call id so `read_tool_output` can fetch it.
const CONTEXT_OUTPUT_BYTES: usize = 16 * 1024;
/// How much of the tail survives in context when output is bounded.
const CONTEXT_TAIL_BYTES: usize = 2 * 1024;

/// A set of tools. Dispatch is the single entry point: it authorizes every effect
/// through the permission engine before invoking a tool and redacts every output,
/// so neither the model nor the harness can reach a side effect another way.
pub struct ToolRegistry {
    tools: Vec<std::sync::Arc<dyn Tool>>,
    /// Provenance of each tool, kept in lockstep with `tools`, so the catalog
    /// projection can discriminate a builtin from a specific MCP server's tool.
    sources: Vec<ToolSource>,
    context_output_bytes: usize,
    file_read_limits: Option<FileReadLimits>,
    work_read_limits: Option<FileReadLimits>,
}

/// One authorized tool dispatch with both its model-facing result and an
/// optional typed host presentation. Both projections have crossed the same
/// registry redaction boundary.
pub struct ToolDispatchResult {
    pub result: ToolResult,
    pub presentation: Option<ToolOutputPresentation>,
    pub touches: Vec<crate::touch::FileTouch>,
    /// An authorized invocation could have written, even if it returned an
    /// error without touches. False for pre-invoke refusals. Host accounting
    /// only: this is not part of the model-facing or persisted wire result.
    pub mutation_may_have_run: bool,
    /// Fresh backend absence reported by the invoked tool, never parsed from text.
    pub unavailable_backend: Option<&'static str>,
    /// Pre-invoke permission refusal, separate from the model-facing result.
    pub permission_denial: Option<PermissionDenial>,
    /// Host-only classification; never inferred from model-visible output.
    pub work_envelope_refusal: bool,
    /// The task guidance the invoked tool says its output carries. Host
    /// accounting only; empty for a refusal or a failed invocation.
    pub guidance: Vec<localpilot_core::GuidanceSource>,
}

/// Fresh permission evidence. Human guidance has crossed the redaction boundary.
pub struct PermissionDenial {
    pub reason: &'static str,
    /// Internal identity only; persisted diagnostics must not expose inputs.
    pub retry_identity: Value,
    pub human_guidance: String,
}

impl ToolDispatchResult {
    fn plain(result: ToolResult) -> Self {
        Self {
            result,
            presentation: None,
            touches: Vec::new(),
            mutation_may_have_run: false,
            unavailable_backend: None,
            permission_denial: None,
            work_envelope_refusal: false,
            guidance: Vec::new(),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum DispatchIntent {
    Model,
    UserShell,
}

impl ToolRegistry {
    /// An empty registry.
    #[must_use]
    pub fn new() -> Self {
        Self {
            tools: Vec::new(),
            sources: Vec::new(),
            context_output_bytes: CONTEXT_OUTPUT_BYTES,
            file_read_limits: None,
            work_read_limits: None,
        }
    }

    /// Tighten retained output projection; full redacted output stays pageable.
    pub fn set_context_output_limit(&mut self, bytes: usize) {
        self.context_output_bytes = bytes.clamp(1024, CONTEXT_OUTPUT_BYTES);
    }

    /// Bound implicit builtin file reads after their effects are authorized.
    pub fn set_file_read_limits(&mut self, max_lines: usize, max_bytes: usize) {
        self.file_read_limits = Some(FileReadLimits {
            max_lines,
            max_bytes,
            output_bytes: CONTEXT_OUTPUT_BYTES,
        });
    }

    /// Apply the current work profile's tool limits alongside registry limits.
    pub fn set_work_limits(&mut self, max_lines: usize, max_bytes: usize) {
        self.work_read_limits = Some(FileReadLimits {
            max_lines,
            max_bytes,
            output_bytes: CONTEXT_OUTPUT_BYTES,
        });
    }

    /// Remove the work profile's limits.
    pub fn clear_work_limits(&mut self) {
        self.work_read_limits = None;
    }

    fn effective_output_bytes(&self) -> usize {
        self.work_read_limits
            .map_or(self.context_output_bytes, |work| {
                self.context_output_bytes.min(work.max_bytes.max(1024))
            })
    }

    /// A read's page and its continuation note fit the context bound together,
    /// so a page is never cut and spilled after the fact.
    fn effective_read_limits(&self) -> Option<FileReadLimits> {
        let limits = match (self.file_read_limits, self.work_read_limits) {
            (Some(base), Some(work)) => Some(FileReadLimits {
                max_lines: base.max_lines.min(work.max_lines),
                max_bytes: base.max_bytes.min(work.max_bytes),
                output_bytes: CONTEXT_OUTPUT_BYTES,
            }),
            (base, work) => base.or(work),
        };
        let output_bytes = self.effective_output_bytes();
        limits.map(|limits| FileReadLimits {
            max_bytes: limits.max_bytes.min(output_bytes),
            output_bytes,
            ..limits
        })
    }

    /// `read_tool_output` pages itself within the context bound; the registry
    /// does not bound it again.
    fn read_limits_for(&self, tool: &str) -> Option<FileReadLimits> {
        if tool == "read_tool_output" {
            let output_bytes = self.effective_output_bytes();
            return Some(FileReadLimits {
                max_lines: usize::MAX,
                max_bytes: output_bytes,
                output_bytes,
            });
        }
        self.effective_read_limits()
    }

    /// A registry with all builtin tools.
    #[must_use]
    pub fn with_builtins() -> Self {
        let mut registry = Self::new();
        registry.register(Box::new(ReadFile));
        registry.register(Box::new(ReadImage));
        registry.register(Box::new(WriteFile));
        registry.register(Box::new(AppendFile));
        registry.register(Box::new(EditFile));
        registry.register(Box::new(MultiEdit));
        registry.register(Box::new(ReplaceInFile));
        registry.register(Box::new(ListFiles));
        registry.register(Box::new(FindFiles));
        registry.register(Box::new(SearchText));
        registry.register(Box::new(ApplyPatch));
        registry.register(Box::new(RunShell));
        registry.register(Box::new(RunBackground));
        registry.register(Box::new(Fetch));
        registry.register(Box::new(WebSearch));
        registry.register(Box::new(ReadToolOutput));
        registry.register(Box::new(GitStatus));
        registry.register(Box::new(GitDiff));
        registry.register(Box::new(GitLog));
        registry.register(Box::new(GitAdd));
        registry.register(Box::new(GitRestore));
        registry.register(Box::new(GitCommit));
        registry.register(Box::new(Delegate));
        registry.register(Box::new(AskUser));
        registry.register(Box::new(Swarm));
        registry.register(Box::new(UpdatePlan));
        registry
    }

    /// Add a builtin tool.
    pub fn register(&mut self, tool: Box<dyn Tool>) {
        self.register_from(tool, ToolSource::Builtin);
    }

    /// Add a tool from a known source (a builtin, or a specific MCP server). The
    /// source feeds the catalog projection and the content fingerprint; it does
    /// not change dispatch or permission behaviour in any way.
    pub fn register_from(&mut self, tool: Box<dyn Tool>, source: ToolSource) {
        self.tools.push(std::sync::Arc::from(tool));
        self.sources.push(source);
    }

    /// Project the current registry into a live, fingerprinted [`Catalog`] — the
    /// searchable surface the pull-discovery broker resolves needs against. The
    /// catalog is derived and disposable; the registry stays the source of truth.
    #[must_use]
    pub fn catalog(&self) -> Catalog {
        Catalog::project(self.tools.iter().zip(&self.sources).map(|(tool, source)| {
            (
                tool.name().to_string(),
                tool.description().to_string(),
                tool.schema(),
                source.clone(),
            )
        }))
    }

    /// Look up a tool by name.
    #[must_use]
    pub fn get(&self, name: &str) -> Option<&dyn Tool> {
        self.tools
            .iter()
            .find(|t| t.name() == name)
            .map(AsRef::as_ref)
    }

    /// Fresh absence snapshot for this workspace; no cached or persisted state.
    pub fn unavailable_backends(
        &self,
        workspace: &localpilot_sandbox::Workspace,
    ) -> Vec<(String, crate::UnavailableBackend)> {
        self.tools
            .iter()
            .filter_map(|tool| {
                tool.unavailable_backend(workspace)
                    .map(|absence| (tool.name().to_string(), absence))
            })
            .collect()
    }

    /// Whether the named tool is served by an MCP server (vs. a builtin). An MCP
    /// tool has no typed schema to guide a safe repair, so the argument-repair
    /// stage refuses it. An unknown name reports `false`.
    #[must_use]
    pub fn is_mcp(&self, name: &str) -> bool {
        self.tools
            .iter()
            .zip(&self.sources)
            .find(|(tool, _)| tool.name() == name)
            .is_some_and(|(_, source)| matches!(source, ToolSource::Mcp(_)))
    }

    /// A registry holding only the named tools, sharing the same tool instances.
    ///
    /// This is how a child session's tool set is built: by **filtering the
    /// parent's own registry**, never by assembling a new one from the catalog.
    /// The distinction is the whole containment story — filtering can only ever
    /// remove, so a child cannot end up with a tool its parent did not hold, and
    /// no runtime check has to be remembered for that to stay true.
    #[must_use]
    pub fn narrowed(&self, keep: &[String]) -> Self {
        let mut tools = Vec::new();
        let mut sources = Vec::new();
        for (tool, source) in self.tools.iter().zip(&self.sources) {
            if keep.iter().any(|name| name == tool.name()) {
                tools.push(std::sync::Arc::clone(tool));
                sources.push(source.clone());
            }
        }
        Self {
            tools,
            sources,
            context_output_bytes: self.context_output_bytes,
            file_read_limits: self.file_read_limits,
            work_read_limits: self.work_read_limits,
        }
    }

    /// The registered tool names.
    #[must_use]
    pub fn names(&self) -> Vec<&str> {
        self.tools.iter().map(|t| t.name()).collect()
    }

    /// The registered tools' name + JSON schema pairs.
    #[must_use]
    pub fn schemas(&self) -> Vec<(&str, Value)> {
        self.tools.iter().map(|t| (t.name(), t.schema())).collect()
    }

    /// The registered tools' name, description, and JSON schema, for building
    /// provider tool specifications.
    #[must_use]
    pub fn specs(&self) -> Vec<(&str, &str, Value)> {
        self.tools
            .iter()
            .map(|t| (t.name(), t.description(), t.schema()))
            .collect()
    }

    /// The specs as a model is shown them: a builtin's schema without its
    /// generated annotations ([`crate::advertised_schema`]); an MCP tool's
    /// schema exactly as its server sent it. Dispatch, validation and repair
    /// keep using the full schema from [`Self::specs`].
    #[must_use]
    pub fn advertised_specs(&self) -> Vec<(&str, &str, Value)> {
        self.tools
            .iter()
            .zip(&self.sources)
            .map(|(tool, source)| {
                let schema = match source {
                    ToolSource::Builtin => crate::advertised_schema(&tool.schema()),
                    ToolSource::Mcp(_) => tool.schema(),
                };
                (tool.name(), tool.description(), schema)
            })
            .collect()
    }

    /// Dispatch a tool call: authorize every effect, invoke, then redact. A
    /// failure or denial is returned as an error [`ToolResult`], never a panic.
    pub async fn dispatch(
        &self,
        call: &ToolCall,
        ctx: &ToolContext<'_>,
        engine: &PermissionEngine,
        approver: &dyn Approver,
    ) -> ToolResult {
        self.dispatch_detailed(call, ctx, engine, approver)
            .await
            .result
    }

    /// Dispatch through the ordinary permission/redaction pipeline while also
    /// retaining typed host presentation data when the tool supplies it.
    pub async fn dispatch_detailed(
        &self,
        call: &ToolCall,
        ctx: &ToolContext<'_>,
        engine: &PermissionEngine,
        approver: &dyn Approver,
    ) -> ToolDispatchResult {
        self.dispatch_detailed_with_intent(call, ctx, engine, approver, DispatchIntent::Model)
            .await
    }

    /// Check headless model permission without invoking the tool or prompting.
    /// This is a snapshot for evaluation setup, not an execution grant: actual
    /// dispatch still rechecks every effect and the current authority.
    ///
    /// # Errors
    /// Returns a redacted setup explanation when an effect cannot run headlessly.
    pub fn check_headless_permissions(
        &self,
        call: &ToolCall,
        ctx: &ToolContext<'_>,
        engine: &PermissionEngine,
    ) -> Result<(), String> {
        let tool = self
            .get(&call.name)
            .ok_or_else(|| format!("unknown tool: {}", call.name))?;
        let engine = engine.resolved();
        let command = tool.exact_command(&call.input);
        let vetted = command
            .as_ref()
            .is_some_and(|command| engine.allows_command(command));
        let contract = tool.contract();
        let force_confirm = !matches!(engine.profile(), Profile::Bypass | Profile::Unrestricted)
            && (matches!(contract.reversibility, Reversibility::Irreversible)
                || matches!(contract.confirmation, Confirmation::Always));
        let effects = tool
            .effects(&call.input, ctx)
            .map_err(|error| redact(&error.to_string()))?;
        for effect in effects {
            let request = PermissionRequest {
                tool: tool.name().to_string(),
                effect,
                interactivity: localpilot_sandbox::Interactivity::NonInteractive,
                trusted: ctx.trusted,
                detail: tool.approval_detail(&call.input),
            };
            if engine.decide_command(&request, command.as_ref()) != Decision::Allow {
                return Err(redact(&denial_message(
                    tool.name(),
                    &request,
                    &engine,
                    command.as_ref(),
                    true,
                )));
            }
            if force_confirm && !vetted {
                return Err(format!(
                    "{} requires interactive confirmation without an existing command grant",
                    tool.name()
                ));
            }
        }
        Ok(())
    }

    /// Dispatch a shell action the user explicitly authored. The submitted
    /// command-risk effect is already confirmed; the permission engine still
    /// decides every effect, retains denial, and can ask for separate protected
    /// access such as network or out-of-workspace reads.
    pub async fn dispatch_user_shell_detailed(
        &self,
        call: &ToolCall,
        ctx: &ToolContext<'_>,
        engine: &PermissionEngine,
        approver: &dyn Approver,
    ) -> ToolDispatchResult {
        if call.name != "run_shell" {
            return ToolDispatchResult::plain(unusable_result(
                &call.name,
                &call.id,
                "the explicit user-shell dispatch accepts only run_shell",
                ctx,
                self.effective_output_bytes(),
            ));
        }
        self.dispatch_detailed_with_intent(call, ctx, engine, approver, DispatchIntent::UserShell)
            .await
    }

    /// [`ToolRegistry::dispatch`], also returning what the tool reported touching.
    ///
    /// The touches are deliberately *not* on [`ToolResult`]: that type is the
    /// durable wire shape written into every transcript. Callers that care ask
    /// for them; the rest use `dispatch` and never see them.
    pub async fn dispatch_reporting(
        &self,
        call: &ToolCall,
        ctx: &ToolContext<'_>,
        engine: &PermissionEngine,
        approver: &dyn Approver,
    ) -> (ToolResult, Vec<crate::touch::FileTouch>) {
        let dispatch = self
            .dispatch_detailed_with_intent(call, ctx, engine, approver, DispatchIntent::Model)
            .await;
        (dispatch.result, dispatch.touches)
    }

    async fn dispatch_detailed_with_intent(
        &self,
        call: &ToolCall,
        ctx: &ToolContext<'_>,
        engine: &PermissionEngine,
        approver: &dyn Approver,
        intent: DispatchIntent,
    ) -> ToolDispatchResult {
        let Some(tool) = self.get(&call.name) else {
            return ToolDispatchResult::plain(unusable_result(
                &call.name,
                &call.id,
                &format!("unknown tool: {}", call.name),
                ctx,
                self.effective_output_bytes(),
            ));
        };

        // One reading of the session's write authority governs the whole call.
        let resolved = engine.resolved();
        let engine = &resolved;

        let effects = match tool.effects(&call.input, ctx) {
            Ok(effects) => effects,
            Err(err) => {
                return ToolDispatchResult::plain(unusable_result(
                    tool.name(),
                    &call.id,
                    &err.to_string(),
                    ctx,
                    self.effective_output_bytes(),
                ))
            }
        };

        // Reversibility-aware confirmation: an irreversible tool (or one that
        // asks to always confirm) raises an `Allow` to `Ask`, so even the
        // relaxed profile pauses for a destructive, un-undoable action. This is
        // tighten-only — it never turns a `Deny` into anything weaker — and it
        // does not add contract prompts to `bypass` or `unrestricted`.
        // Protected path and opaque-code decisions remain independent.
        let contract = tool.contract();
        let force_confirm = intent == DispatchIntent::Model
            && !matches!(engine.profile(), Profile::Bypass | Profile::Unrestricted)
            && (matches!(contract.reversibility, Reversibility::Irreversible)
                || matches!(contract.confirmation, Confirmation::Always));

        // The tool supplies its own approval detail — it knows its schema; the
        // registry does not guess at input keys. Display-only, never decisive.
        let detail = tool.approval_detail(&call.input);
        // A direct command on the user's exact list: the entry is the user's
        // advance confirmation of it, so allowed effects need no duplicate
        // contract confirmation. The engine still decides every path effect.
        let command = tool.exact_command(&call.input);
        let vetted = command
            .as_ref()
            .is_some_and(|command| engine.allows_command(command));
        // An execution is confirmed once. Individual path Ask/Deny decisions
        // remain independent; adding safe path effects must not repeat the
        // irreversible-command confirmation the user already gave.
        let mut confirmed = vetted;
        for effect in &effects {
            let request = PermissionRequest {
                tool: tool.name().to_string(),
                effect: *effect,
                interactivity: ctx.interactivity,
                trusted: ctx.trusted,
                detail: detail.clone(),
            };
            let allowed = match engine.decide_command(&request, command.as_ref()) {
                Decision::Allow if force_confirm && !confirmed => approver.approve(&request).await,
                Decision::Allow => true,
                Decision::Ask
                    if intent == DispatchIntent::UserShell
                        && matches!(effect, Effect::RunCommand(_) | Effect::UnscopedCommand) =>
                {
                    true
                }
                Decision::Ask => approver.approve(&request).await,
                Decision::Deny => false,
            };
            if !allowed {
                let human_guidance =
                    denial_message(tool.name(), &request, engine, command.as_ref(), true);
                let model_message =
                    denial_message(tool.name(), &request, engine, command.as_ref(), false);
                let mut dispatch = ToolDispatchResult::plain(unusable_result(
                    tool.name(),
                    &call.id,
                    if intent == DispatchIntent::UserShell {
                        &human_guidance
                    } else {
                        &model_message
                    },
                    ctx,
                    self.effective_output_bytes(),
                ));
                dispatch.permission_denial = Some(PermissionDenial {
                    reason: permission_denial_kind(&request, engine, command.as_ref()),
                    retry_identity: serde_json::json!({ "target": tool.permission_denial_target(&call.input), "policy": format!(
                        "{:?}:{:?}:{}:{}:{:?}:{:?}:{}",
                        request.effect,
                        engine.profile(),
                        request.trusted,
                        engine.incognito(),
                        engine.lease_denial(),
                        engine.decide_command(&request, command.as_ref()),
                        vetted
                    ) }),
                    human_guidance: redact(&human_guidance),
                });
                return dispatch;
            }
            if matches!(effect, Effect::RunCommand(_) | Effect::UnscopedCommand) {
                confirmed = true;
            }
        }

        let mutation_may_have_run = effects.iter().any(|effect| {
            matches!(
                effect,
                Effect::WritePath { .. } | Effect::ScratchPath { write: true, .. }
            ) || effect.may_create_files()
        });
        match tool
            .invoke_with_file_read_limits(
                call.input.clone(),
                ctx,
                self.read_limits_for(tool.name()),
            )
            .await
        {
            // Redaction happens here, for every profile including bypass.
            Ok(output) => {
                let redacted = redact(&output.text);
                let bounded = bound_output_with_limit(
                    tool.name(),
                    &call.id,
                    &redacted,
                    ctx,
                    self.effective_output_bytes(),
                );
                ToolDispatchResult {
                    result: ToolResult {
                        id: call.id.clone(),
                        output: format_tool_output(tool.name(), &bounded, output.outcome),
                        outcome: output.outcome,
                        image: output.image,
                    },
                    presentation: output.presentation.map(redact_presentation),
                    touches: output.touches,
                    mutation_may_have_run,
                    unavailable_backend: output.unavailable_backend,
                    permission_denial: None,
                    work_envelope_refusal: false,
                    guidance: output.guidance,
                }
            }
            Err(err) => ToolDispatchResult {
                mutation_may_have_run,
                work_envelope_refusal: matches!(&err, crate::ToolError::WorkEnvelope(_)),
                ..ToolDispatchResult::plain(unusable_result(
                    tool.name(),
                    &call.id,
                    &err.to_string(),
                    ctx,
                    self.effective_output_bytes(),
                ))
            },
        }
    }
}

fn redact_presentation(presentation: ToolOutputPresentation) -> ToolOutputPresentation {
    match presentation {
        ToolOutputPresentation::Shell(shell) => ToolOutputPresentation::Shell(ShellOutput {
            exit_code: shell.exit_code,
            stdout: redact(&shell.stdout),
            stderr: redact(&shell.stderr),
        }),
    }
}

fn permission_denial_kind(
    request: &PermissionRequest,
    engine: &PermissionEngine,
    command: Option<&ExactCommand>,
) -> &'static str {
    if engine.lease_denial().is_some()
        && command.is_none_or(|command| !engine.allows_command(command))
        && matches!(
            request.effect,
            Effect::WritePath { .. }
                | Effect::ScratchPath { write: true, .. }
                | Effect::RunCommand(_)
                | Effect::UnscopedCommand
        )
    {
        "readonly_lease"
    } else if request.effect.is_outside_workspace() {
        "outside_workspace"
    } else if !request.trusted {
        "untrusted_workspace"
    } else if engine.incognito() && request.effect.may_create_files() {
        "incognito_confirmation"
    } else if request.effect == Effect::UnscopedCommand {
        "opaque_command"
    } else if engine.profile() == Profile::ReadOnly {
        "readonly_profile"
    } else {
        "approval_required_or_declined"
    }
}

/// The single exit for every result the model sees without the tool having
/// produced a normal output: tool errors and the registry's own synthesized
/// refusals (unknown tool, effects error, denial, gate block). An error is
/// model-visible data like any other result, so it takes the same redaction
/// and the same context bound as the success arm — the safety invariant in
/// `docs/05-tool-system.md` holds per result, not per happy path.
fn unusable_result(
    tool_name: &str,
    call_id: &localpilot_core::ToolUseId,
    text: &str,
    ctx: &ToolContext<'_>,
    limit: usize,
) -> ToolResult {
    let redacted = redact(text);
    let bounded = bound_output_with_limit(tool_name, call_id, &redacted, ctx, limit);
    ToolResult::error(
        call_id.clone(),
        format_tool_output(tool_name, &bounded, ToolOutcome::Unusable),
    )
}

/// Two audiences share the factual reason, but only the user gets grant setup.
fn denial_message(
    tool: &str,
    request: &PermissionRequest,
    engine: &PermissionEngine,
    command: Option<&ExactCommand>,
    human_guidance: bool,
) -> String {
    let mut message = denial_reason(tool, request, engine, command, human_guidance);
    if !human_guidance {
        message.push_str(" This call was not executed. This operation is not permitted in the current session; cosmetic retries cannot change that. Use permitted file tools or another permitted operation, and report any verification you could not perform. Permission changes require the user; do not edit permission settings or request unrestricted execution yourself.");
        if command.is_none()
            && matches!(
                request.effect,
                Effect::RunCommand(_) | Effect::UnscopedCommand
            )
        {
            message.push_str(" If the user has already granted an exact command, use its matching structured program and args; a free-text command cannot match that grant.");
        }
    }
    message
}

fn denial_reason(
    tool: &str,
    request: &PermissionRequest,
    engine: &PermissionEngine,
    command: Option<&ExactCommand>,
    human_guidance: bool,
) -> String {
    let mut message = format!("permission denied for {tool}");
    if let Some(reason) = engine.lease_denial() {
        if matches!(
            request.effect,
            Effect::WritePath { .. }
                | Effect::ScratchPath { write: true, .. }
                | Effect::RunCommand(_)
                | Effect::UnscopedCommand
        ) && command.is_none_or(|command| !engine.allows_command(command))
        {
            message.push_str(&format!(
                ": this session does not let this participant write ({reason}), so it runs \
                 as readonly."
            ));
            return message;
        }
    }
    let vetted = command.filter(|command| engine.allows_command(command));
    if let (Some(command), Effect::RunCommand(_)) = (vetted, request.effect) {
        // The grant exists; say what stopped it, so nobody adds it again.
        let reason = if !request.trusted {
            if human_guidance {
                "the workspace is not trusted (see `localpilot trust`)"
            } else {
                "the workspace is not trusted"
            }
        } else if engine.incognito() {
            "an incognito session never runs a command that may leave files behind \
             without a confirmation"
        } else {
            "the approval was declined"
        };
        message.push_str(&format!(
            ": `{}` is in permissions.allow_commands, but {reason}.",
            command.program
        ));
        return message;
    }
    if engine.profile() == Profile::ReadOnly {
        match request.effect {
            Effect::WritePath { .. } | Effect::ScratchPath { write: true, .. } => {
                message.push_str(": the readonly profile denies every write.");
            }
            Effect::RunCommand(_) => match command {
                Some(command) => message.push_str(&format!(
                    ": `{}` is not in permissions.allow_commands, and the readonly profile \
                     denies every command above read-only.",
                    command.program
                )),
                None => message.push_str(
                    ": the readonly profile denies every command above read-only, and a \
                     free-text `command` never matches permissions.allow_commands (use \
                     `program` with `args`).",
                ),
            },
            _ => {}
        }
    }
    if request.effect.is_outside_workspace() {
        if !request.detail.is_empty() {
            message.push_str(&format!(" ({})", request.detail));
        }
        message.push_str(": the path is outside the workspace.");
        if human_guidance {
            message.push_str(
                " The user can approve the prompt in an \
             interactive session, grant standing read access by listing the directory in \
             `extra_read_roots` under `[permissions]` in .localpilot.toml, or relaunch with \
             `--permission unrestricted`.",
            );
        }
    }
    if request.effect == Effect::UnscopedCommand {
        message.push_str(": this command's file targets cannot be inspected. Bypass does not authorize opaque file targets.");
        if human_guidance {
            message.push_str(" Approve it interactively, vet the exact structured program and argument prefix in user permissions.allow_commands, or explicitly select unrestricted.");
        }
    }
    message
}

/// Bound an output to the context budget: keep the head and tail, spill the
/// full (already redacted) text to the retention store under the call id, and
/// say so explicitly — truncation is never silent.
fn bound_output_with_limit(
    tool: &str,
    id: &localpilot_core::ToolUseId,
    text: &str,
    ctx: &ToolContext<'_>,
    limit: usize,
) -> String {
    if text.len() <= limit || tool == "read_tool_output" {
        return text.to_string();
    }
    let retention_note = match ctx.retention {
        Some(retention) => {
            let key = retention_key(id.as_str());
            match retention.retain(&key, text) {
                Ok(()) => {
                    format!("full output retained under id {key}; use read_tool_output to fetch it")
                }
                Err(reason) => format!("full output could not be retained: {reason}"),
            }
        }
        None => "full output was not retained in this session".to_string(),
    };
    let tail = CONTEXT_TAIL_BYTES.min(limit / 4);
    let head_end = floor_char_boundary(text, limit - tail);
    let tail_start = floor_char_boundary(text, text.len() - tail);
    format!(
        "{}\n... [output truncated: {} of {} bytes shown; {}] ...\n{}",
        &text[..head_end],
        limit,
        text.len(),
        retention_note,
        &text[tail_start..]
    )
}

/// A retention key derived from the provider-assigned call id, restricted to
/// storage-safe characters.
fn retention_key(call_id: &str) -> String {
    let cleaned: String = call_id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
        .collect();
    if cleaned.is_empty() {
        "tool-output".to_string()
    } else {
        cleaned
    }
}

fn floor_char_boundary(text: &str, mut index: usize) -> usize {
    index = index.min(text.len());
    while index > 0 && !text.is_char_boundary(index) {
        index -= 1;
    }
    index
}

impl Default for ToolRegistry {
    fn default() -> Self {
        Self::new()
    }
}

fn format_tool_output(tool: &str, output: &str, outcome: ToolOutcome) -> String {
    format!(
        "tool: {tool}\nstatus: {}\noutput:\n{output}",
        outcome.status_label()
    )
}

#[cfg(test)]
mod retention_tests {
    use super::*;
    use crate::tool::OutputRetention;
    use async_trait::async_trait;
    use localpilot_core::{ToolCall, ToolUseId};
    use localpilot_sandbox::{
        Effect, Interactivity, PermissionEngine, Profile, ScriptedApprover, Workspace,
    };
    use serde_json::{json, Value};
    use std::collections::HashMap;
    use std::sync::Mutex;

    /// An in-memory retention store standing in for the host's disk-backed one.
    #[derive(Default)]
    struct MemoryRetention(Mutex<HashMap<String, String>>);

    impl crate::tool::OutputRetention for MemoryRetention {
        fn retain(&self, id: &str, output: &str) -> Result<(), String> {
            self.0
                .lock()
                .unwrap()
                .insert(id.to_string(), output.to_string());
            Ok(())
        }
        fn fetch(&self, id: &str) -> Result<Option<String>, String> {
            Ok(self.0.lock().unwrap().get(id).cloned())
        }
    }

    /// A tool that emits a large output through `cap`, exactly as a real builtin
    /// (`search_text`, `run_shell`, …) does — the seam the fix touches.
    struct BigTool(String);

    #[async_trait]
    impl Tool for BigTool {
        fn name(&self) -> &str {
            "big"
        }
        fn description(&self) -> &str {
            "emits a large output"
        }
        fn schema(&self) -> Value {
            json!({ "type": "object" })
        }
        fn effects(
            &self,
            _input: &Value,
            _ctx: &ToolContext<'_>,
        ) -> Result<Vec<Effect>, crate::error::ToolError> {
            Ok(Vec::new())
        }
        async fn invoke(
            &self,
            _input: Value,
            _ctx: &ToolContext<'_>,
        ) -> Result<crate::ToolOutput, crate::error::ToolError> {
            Ok(crate::builtins::cap(self.0.clone()))
        }
    }

    #[tokio::test]
    async fn output_over_the_per_tool_cap_is_retained_in_full_and_readable() {
        // A ~128 KiB output — well past the old 64 KiB per-tool cap — with a unique
        // marker on its own final line. Before the fix the per-tool cap dropped
        // everything past 64 KiB *before* retention, so the tail marker never
        // reached the store and `read_tool_output` could not recover it.
        let tail = "END-OF-BIG-OUTPUT-MARKER";
        let body = format!("{}\n", "a".repeat(63)).repeat(2000);
        let tail_line = 2001; // the 2000 body lines, then the marker on line 2001
        let big = format!("{body}{tail}");
        assert!(big.len() > 64 * 1024);

        let dir = tempfile::tempdir().unwrap();
        let ws = Workspace::new(dir.path()).unwrap();
        let retention = MemoryRetention::default();
        let ctx = ToolContext {
            workspace: &ws,
            interactivity: Interactivity::NonInteractive,
            trusted: true,
            retention: Some(&retention),
            processes: None,
            agents: None,
            prompter: None,
            peers: None,
            web: None,
        };

        let mut registry = ToolRegistry::new();
        registry.register(Box::new(BigTool(big.clone())));
        registry.register(Box::new(crate::builtins::ReadToolOutput));
        let engine = PermissionEngine::new(Profile::Bypass, Vec::new());
        let approver = ScriptedApprover::always();

        // An alphanumeric call id so the retention key equals it (retention_key
        // only strips storage-unsafe characters).
        let call = ToolCall::new(ToolUseId::new("bigcall1"), "big", json!({}));
        let result = registry.dispatch(&call, &ctx, &engine, &approver).await;
        assert!(!result.is_error());
        assert!(
            result.output.contains("retained under id bigcall1"),
            "the bounded result must point at the retained output: {}",
            result.output
        );

        // The store holds the FULL output, tail included — the whole point.
        let stored = retention.fetch("bigcall1").unwrap().unwrap();
        assert_eq!(stored.len(), big.len(), "the full output must be retained");
        assert!(
            stored.ends_with(tail),
            "content past the old 64 KiB cap must be retained"
        );

        // And `read_tool_output` can page to the tail via the line range (the
        // marker is on the last line).
        let read = ToolCall::new(
            ToolUseId::new("readback1"),
            "read_tool_output",
            json!({ "id": "bigcall1", "start_line": tail_line, "end_line": tail_line }),
        );
        let readback = registry.dispatch(&read, &ctx, &engine, &approver).await;
        assert!(!readback.is_error());
        assert!(
            readback.output.contains(tail),
            "read_tool_output must recover the tail: {}",
            readback.output
        );
    }

    fn tabbed_lines(count: usize) -> String {
        (1..=count)
            .map(|n| format!("\t\t\t\t[\"0.{n:02}:0.37:0.56:0.53\"] = {n}, -- Outpost {n}, Crossroads, Sun Rock\n"))
            .collect()
    }

    #[tokio::test]
    async fn a_bounded_read_page_fits_the_context_bound_with_its_continuation() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("flight.lua"), tabbed_lines(900)).unwrap();
        let ws = Workspace::new(dir.path()).unwrap();
        let retention = MemoryRetention::default();
        let ctx = ToolContext {
            workspace: &ws,
            interactivity: Interactivity::NonInteractive,
            trusted: true,
            retention: Some(&retention),
            processes: None,
            agents: None,
            prompter: None,
            peers: None,
            web: None,
        };
        let engine = PermissionEngine::new(Profile::Bypass, Vec::new());
        let approver = ScriptedApprover::always();
        for (work_bytes, context_bytes) in [(12 * 1024, 16 * 1024), (12 * 1024, 4096)] {
            let mut registry = ToolRegistry::with_builtins();
            registry.set_work_limits(400, work_bytes);
            registry.set_context_output_limit(context_bytes);
            let call = ToolCall::new(
                ToolUseId::new("page1"),
                "read_file",
                json!({ "path": "flight.lua", "start_line": 200 }),
            );
            let result = registry.dispatch(&call, &ctx, &engine, &approver).await;
            assert!(!result.is_error(), "{}", result.output);
            assert!(
                !result.output.contains("output truncated"),
                "a page must not be cut and spilled by the context bound ({context_bytes}): {}",
                result.output
            );
            assert!(result.output.contains("[bounded read] Returned lines 200"));
        }
    }

    #[tokio::test]
    async fn read_tool_output_pages_under_a_lowered_bound_instead_of_spilling_again() {
        let dir = tempfile::tempdir().unwrap();
        let ws = Workspace::new(dir.path()).unwrap();
        let retention = MemoryRetention::default();
        let ctx = ToolContext {
            workspace: &ws,
            interactivity: Interactivity::NonInteractive,
            trusted: true,
            retention: Some(&retention),
            processes: None,
            agents: None,
            prompter: None,
            peers: None,
            web: None,
        };
        let mut registry = ToolRegistry::new();
        registry.register(Box::new(BigTool(tabbed_lines(300))));
        registry.register(Box::new(crate::builtins::ReadToolOutput));
        registry.set_context_output_limit(4096);
        let engine = PermissionEngine::new(Profile::Bypass, Vec::new());
        let approver = ScriptedApprover::always();
        let call = ToolCall::new(ToolUseId::new("bigcall2"), "big", json!({}));
        let result = registry.dispatch(&call, &ctx, &engine, &approver).await;
        assert!(result.output.contains("retained under id bigcall2"));

        let mut next = json!({ "id": "bigcall2" });
        let mut seen = String::new();
        for page in 0..40 {
            let read = ToolCall::new(
                ToolUseId::new(format!("readback{page}")),
                "read_tool_output",
                next.clone(),
            );
            let readback = registry.dispatch(&read, &ctx, &engine, &approver).await;
            assert!(!readback.is_error(), "{}", readback.output);
            assert!(
                !readback.output.contains("retained under id"),
                "a read-back must never be spilled under a new id: {}",
                readback.output
            );
            assert!(readback.output.len() <= 4096 + 64);
            seen.push_str(&readback.output);
            let Some(hint) = readback.output.split("Retry with: ").nth(1) else {
                break;
            };
            let hint: Value = serde_json::from_str(hint.trim()).unwrap();
            next = hint["arguments"].clone();
        }
        assert!(seen.contains("Outpost 1,"));
        assert!(
            seen.contains("Outpost 300,"),
            "paging must reach the last line"
        );
        assert_eq!(
            retention.0.lock().unwrap().len(),
            1,
            "only the original output is retained"
        );
    }

    #[tokio::test]
    async fn a_read_past_the_end_says_so_with_the_line_count() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("short.lua"), tabbed_lines(12)).unwrap();
        let ws = Workspace::new(dir.path()).unwrap();
        let ctx = ToolContext {
            workspace: &ws,
            interactivity: Interactivity::NonInteractive,
            trusted: true,
            retention: None,
            processes: None,
            agents: None,
            prompter: None,
            peers: None,
            web: None,
        };
        let engine = PermissionEngine::new(Profile::Bypass, Vec::new());
        let approver = ScriptedApprover::always();
        for bounded in [true, false] {
            let mut registry = ToolRegistry::with_builtins();
            if bounded {
                registry.set_work_limits(150, 12 * 1024);
            }
            for start in [13, 1040] {
                let call = ToolCall::new(
                    ToolUseId::new("eof1"),
                    "read_file",
                    json!({ "path": "short.lua", "start_line": start }),
                );
                let result = registry.dispatch(&call, &ctx, &engine, &approver).await;
                assert!(
                    result.output.contains("past the end") && result.output.contains("12 lines"),
                    "bounded={bounded} start={start}: {}",
                    result.output
                );
            }
        }
    }
}

#[cfg(test)]
mod catalog_tests {
    use super::*;
    use async_trait::async_trait;
    use localpilot_sandbox::Effect;
    use serde_json::json;

    #[test]
    fn typed_shell_presentation_crosses_the_same_redaction_boundary() {
        let secret = "sk-abcdefghijklmnopqrstuvwxyz0123";
        let redacted = redact_presentation(ToolOutputPresentation::Shell(ShellOutput {
            exit_code: 9,
            stdout: format!("stdout {secret}"),
            stderr: format!("stderr {secret}"),
        }));
        let ToolOutputPresentation::Shell(shell) = redacted;
        assert_eq!(shell.exit_code, 9);
        assert!(!shell.stdout.contains(secret));
        assert!(!shell.stderr.contains(secret));
        assert!(shell.stdout.contains(localpilot_config::redact::REDACTED));
        assert!(shell.stderr.contains(localpilot_config::redact::REDACTED));
    }

    /// A minimal tool used to drive catalog projection without a live workspace.
    struct FakeTool {
        name: &'static str,
        description: &'static str,
    }

    #[async_trait]
    impl Tool for FakeTool {
        fn name(&self) -> &str {
            self.name
        }
        fn description(&self) -> &str {
            self.description
        }
        fn schema(&self) -> Value {
            json!({ "type": "object" })
        }
        fn effects(
            &self,
            _input: &Value,
            _ctx: &ToolContext<'_>,
        ) -> Result<Vec<Effect>, crate::error::ToolError> {
            Ok(Vec::new())
        }
        async fn invoke(
            &self,
            _input: Value,
            _ctx: &ToolContext<'_>,
        ) -> Result<crate::ToolOutput, crate::error::ToolError> {
            Ok(crate::ToolOutput::ok(""))
        }
    }

    #[test]
    fn catalog_projects_one_entry_per_tool_and_tags_its_source() {
        let mut registry = ToolRegistry::new();
        registry.register(Box::new(FakeTool {
            name: "alpha",
            description: "first",
        }));
        registry.register_from(
            Box::new(FakeTool {
                name: "beta",
                description: "second",
            }),
            ToolSource::Mcp("files".to_string()),
        );

        let catalog = registry.catalog();
        assert_eq!(catalog.len(), registry.names().len());
        assert_eq!(
            catalog.get("alpha").map(|e| &e.source),
            Some(&ToolSource::Builtin)
        );
        assert_eq!(
            catalog.get("beta").map(|e| &e.source),
            Some(&ToolSource::Mcp("files".to_string()))
        );
    }

    #[test]
    fn is_mcp_distinguishes_an_mcp_tool_from_a_builtin() {
        // The repair stage refuses MCP tools (no typed schema); the registry is how
        // it tells an MCP tool from a builtin.
        let mut registry = ToolRegistry::new();
        registry.register(Box::new(FakeTool {
            name: "builtin_tool",
            description: "b",
        }));
        registry.register_from(
            Box::new(FakeTool {
                name: "mcp_tool",
                description: "m",
            }),
            ToolSource::Mcp("server".to_string()),
        );
        assert!(!registry.is_mcp("builtin_tool"));
        assert!(registry.is_mcp("mcp_tool"));
        assert!(!registry.is_mcp("unknown"), "an unknown tool is not MCP");
    }

    #[test]
    fn rebuilding_without_a_tool_drops_it_from_the_catalog() {
        // A registry rebuild that no longer registers a tool (e.g. an MCP server
        // that stopped advertising it) drops it; the catalog delta says `removed`.
        let mut before = ToolRegistry::new();
        before.register(Box::new(FakeTool {
            name: "keep",
            description: "stays",
        }));
        before.register(Box::new(FakeTool {
            name: "gone",
            description: "leaves",
        }));

        let mut after = ToolRegistry::new();
        after.register(Box::new(FakeTool {
            name: "keep",
            description: "stays",
        }));

        let delta = before.catalog().delta(&after.catalog());
        assert_eq!(delta.removed, vec!["gone".to_string()]);
        assert!(delta.added.is_empty());
        assert!(after.catalog().get("gone").is_none());
    }
}

#[cfg(test)]
mod narrowing_tests {
    use super::*;

    #[test]
    fn narrowing_can_only_remove() {
        let full = ToolRegistry::with_builtins();
        let all: Vec<String> = full.names().iter().map(|n| (*n).to_string()).collect();

        // A name the registry does not hold cannot be conjured into existence.
        let mut asked = all.clone();
        asked.push("teleport".to_string());
        let narrowed = full.narrowed(&asked);
        assert_eq!(
            narrowed.names().len(),
            all.len(),
            "asking for an unheld tool must not add one"
        );
        assert!(!narrowed.names().contains(&"teleport"));

        // Every narrowing is a subset of the source registry.
        let subset = full.narrowed(&["read_file".to_string(), "search_text".to_string()]);
        assert_eq!(subset.names().len(), 2);
        for name in subset.names() {
            assert!(full.names().contains(&name), "{name} was not in the parent");
        }
    }

    #[test]
    fn narrowing_to_nothing_yields_an_empty_registry() {
        let full = ToolRegistry::with_builtins();
        assert!(full.narrowed(&[]).names().is_empty());
    }

    #[test]
    fn a_narrowed_registry_keeps_each_tools_provenance() {
        let full = ToolRegistry::with_builtins();
        let narrowed = full.narrowed(&["read_file".to_string()]);
        assert_eq!(narrowed.specs().len(), 1, "the spec projection still works");
    }
}
