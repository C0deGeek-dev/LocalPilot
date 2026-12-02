//! Anthropic Messages API provider adapter.
//!
//! Implemented from the public Anthropic Messages API documentation. It speaks
//! the documented official endpoint only; no private or undocumented behaviour
//! is used. The wire shape differs from the OpenAI adapter: a top-level `system`
//! string, `tool_use` / `tool_result` content blocks, a required `max_tokens`,
//! and a typed server-sent-event stream (`message_start`, `content_block_*`,
//! `message_delta`, `message_stop`).
//!
//! Provenance: request and streaming shapes implemented from the public
//! Anthropic API reference (<https://docs.anthropic.com/en/api/messages>). No
//! vendor SDK code, prompts, or identifiers were copied.
#![forbid(unsafe_code)]

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::time::Duration;

use futures::StreamExt;
use indexmap::IndexMap;
use localpilot_core::{ContentBlock, Message, Role, Secret, TokenUsage};
use serde_json::{json, Value};

use localpilot_llm_core::error::{ProviderError, QuotaInfo};
use localpilot_llm_core::event::{InlineThinkingFilter, ModelEvent, ModelEventStream};
use localpilot_llm_core::headers::{parse_retry_after, parse_rfc3339_epoch};
use localpilot_llm_core::provider::{
    AuthRequirement, Capabilities, InputBlockKind, ModelProvider, ProviderDeclaration,
    ReasoningReplay, ReasoningShape, SourceType, ToolCallShape,
};
use localpilot_llm_core::request::{ModelRequest, ToolSpec};

/// The documented Messages API version header value.
const ANTHROPIC_VERSION: &str = "2023-06-01";
/// `max_tokens` is required by the API; used when the request does not set one.
/// Sized for a coding agent that writes whole files in one reply — a low cap
/// surfaces as routine truncation warnings. Override per provider with the
/// `max_tokens` option in the provider's `options` table.
const DEFAULT_MAX_TOKENS: u64 = 8192;

/// An Anthropic Messages API provider.
pub struct AnthropicProvider {
    declaration: ProviderDeclaration,
    client: reqwest::Client,
    /// Longest silence tolerated while a response is open — from sending the
    /// request to the first byte, and between stream chunks after that. A
    /// liveness bound, not a total-duration bound: a slow server that keeps
    /// streaming is never cut off mid-response.
    stall_timeout: Duration,
    base_url: String,
    api_key: Option<Secret>,
    default_options: IndexMap<String, Value>,
    /// When set, place a prompt-cache breakpoint on the stable prefix (tools +
    /// the stable leading system block). Off by default; opt-in per provider.
    prompt_caching: bool,
}

/// Default stall window (`request_timeout_secs`): the longest silence
/// tolerated on an open response before the request is abandoned.
const DEFAULT_STALL_TIMEOUT: Duration = Duration::from_secs(600);

/// TCP connect budget. Separate from the stall window: an unreachable server
/// should fail in seconds, not minutes.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(30);

impl AnthropicProvider {
    /// Build a provider against `base_url` (without a trailing `/messages`).
    #[must_use]
    pub fn new(
        id: impl Into<String>,
        display_name: impl Into<String>,
        base_url: impl Into<String>,
        api_key: Option<Secret>,
    ) -> Self {
        let auth = if api_key.is_some() {
            AuthRequirement::ApiKey
        } else {
            AuthRequirement::None
        };
        Self {
            declaration: ProviderDeclaration {
                id: id.into(),
                display_name: display_name.into(),
                source_type: SourceType::OfficialApi,
                supported_input_blocks: vec![
                    InputBlockKind::Text,
                    InputBlockKind::Reasoning,
                    InputBlockKind::ToolResult,
                    InputBlockKind::Image,
                ],
                tool_call_shape: ToolCallShape::AnthropicToolUse,
                reasoning_shape: ReasoningShape::Content,
                capabilities: Capabilities {
                    parallel_tool_calls: true,
                    incremental_tool_json: true,
                    reasoning: true,
                    usage_during_stream: true,
                    per_request_tool_disable: true,
                    quota_reset_metadata: true,
                    needs_no_tool_prompt_path: false,
                    // Hosted Anthropic uses native tool-calling, not a schema
                    // constraint through this path.
                    constrained_decoding: false,
                },
                max_context_tokens: None,
                // No provider default_options yet, so the request would fall back
                // to DEFAULT_MAX_TOKENS; with_default_options refines this when a
                // provider sets its own max_tokens.
                max_output_tokens: Some(DEFAULT_MAX_TOKENS),
                auth,
                rate_limit_behavior: None,
            },
            client: reqwest_client(),
            stall_timeout: DEFAULT_STALL_TIMEOUT,
            base_url: base_url.into(),
            api_key,
            default_options: IndexMap::new(),
            prompt_caching: false,
        }
    }

    /// Enable prompt caching: place an ephemeral `cache_control` breakpoint on the
    /// stable prefix so tools and the stable system prompt are cached across turns.
    /// Off by default (opt-in per provider); harmless against a backend that does
    /// not implement caching.
    #[must_use]
    pub fn with_prompt_caching(mut self, enabled: bool) -> Self {
        self.prompt_caching = enabled;
        self
    }

    /// Override the stall window (`request_timeout_secs`): the longest
    /// tolerated silence on an open response, not a total request deadline.
    #[must_use]
    pub fn with_timeout(mut self, timeout: Option<Duration>) -> Self {
        self.stall_timeout = timeout.unwrap_or(DEFAULT_STALL_TIMEOUT);
        self
    }

    /// Provider-level request options merged into every request body before
    /// request-specific options.
    #[must_use]
    pub fn with_default_options(mut self, options: IndexMap<String, Value>) -> Self {
        self.default_options = options;
        // Mirror request construction: the wire `max_tokens` is the provider's
        // configured value or DEFAULT_MAX_TOKENS. Publish it so the session
        // budget can reserve exactly what the response will claim.
        self.declaration.max_output_tokens = Some(
            self.default_options
                .get("max_tokens")
                .and_then(Value::as_u64)
                .unwrap_or(DEFAULT_MAX_TOKENS),
        );
        self
    }

    /// Declare the model's context window, consumed by the session budget.
    #[must_use]
    pub fn with_max_context_tokens(mut self, tokens: Option<u64>) -> Self {
        self.declaration.max_context_tokens = tokens;
        self
    }

    /// Build the JSON request body sent to `/messages`. A requested reasoning
    /// effort clamps to a no-op on this wire: mapping it onto the extended-
    /// thinking request shape changes the response stream contract, which is a
    /// deliberate future change, not a side effect of an effort knob.
    #[must_use]
    pub fn build_body(&self, request: &ModelRequest) -> Value {
        let (system, messages) = translate_messages(&request.messages);
        let max_tokens = request
            .options
            .get("max_tokens")
            .or_else(|| self.default_options.get("max_tokens"))
            .and_then(Value::as_u64)
            .unwrap_or(DEFAULT_MAX_TOKENS);

        let mut body = json!({
            "model": request.model,
            "max_tokens": max_tokens,
            "messages": messages,
            "stream": true,
        });

        let mut tools: Vec<Value> = request.tools.iter().map(translate_tool).collect();
        // With caching on, put one ephemeral breakpoint on the stable prefix. The
        // stable system prompt is the first leading-system block; the breakpoint
        // sits on it, so everything before it in the tools -> system -> messages
        // render order — all tools and the stable system prompt — is cached, while
        // the per-turn volatile system context after it is re-sent each turn. If
        // there is no system prompt, fall back to a breakpoint on the last tool.
        if !system.is_empty() {
            if self.prompt_caching {
                let last = system.len() - 1;
                let stable_idx = if system.len() >= 2 { 0 } else { last };
                let blocks: Vec<Value> = system
                    .iter()
                    .enumerate()
                    .map(|(i, text)| {
                        let mut block = json!({ "type": "text", "text": text });
                        if i == stable_idx {
                            block["cache_control"] = ephemeral_cache_control();
                        }
                        block
                    })
                    .collect();
                body["system"] = Value::Array(blocks);
            } else {
                body["system"] = json!(system.join("\n"));
            }
        } else if self.prompt_caching {
            if let Some(last) = tools.last_mut() {
                last["cache_control"] = ephemeral_cache_control();
            }
        }
        if !tools.is_empty() {
            body["tools"] = Value::Array(tools);
        }
        if let Value::Object(map) = &mut body {
            for (key, value) in self.default_options.iter().chain(request.options.iter()) {
                if key != "max_tokens" && key != "suppress_thinking" {
                    map.insert(key.clone(), value.clone());
                }
            }
        }
        body
    }

    fn endpoint(&self) -> String {
        // Normalize to the documented `/v1/messages` path so a base URL given in
        // either the Anthropic-SDK convention (no `/v1`, e.g. from
        // `ANTHROPIC_BASE_URL`) or with a trailing `/v1` both resolve correctly.
        let base = self.base_url.trim_end_matches('/');
        let base = base.strip_suffix("/v1").unwrap_or(base);
        format!("{base}/v1/messages")
    }
}

fn reqwest_client() -> reqwest::Client {
    // No whole-request `.timeout()`: it would put a hard deadline on the total
    // duration of a streamed response, cutting off a slow-but-healthy server
    // mid-generation. Liveness is enforced per await instead — the stall
    // window around opening the response and reading each chunk.
    let builder = reqwest::Client::builder().connect_timeout(CONNECT_TIMEOUT);
    match builder.build() {
        Ok(client) => client,
        Err(err) => {
            tracing::warn!(error = %err, "failed to build configured HTTP client");
            reqwest::Client::new()
        }
    }
}

#[async_trait::async_trait]
impl ModelProvider for AnthropicProvider {
    fn declaration(&self) -> &ProviderDeclaration {
        &self.declaration
    }

    /// A thinking block goes back only with its signature (`translate_blocks`).
    fn replays_reasoning(&self) -> ReasoningReplay {
        ReasoningReplay::SignedOnly
    }

    async fn stream(&self, request: ModelRequest) -> Result<ModelEventStream, ProviderError> {
        let mut builder = self
            .client
            .post(self.endpoint())
            .header("anthropic-version", ANTHROPIC_VERSION)
            .json(&self.build_body(&request));
        if let Some(key) = &self.api_key {
            // The credential is set as a header here and never logged.
            builder = builder.header("x-api-key", key.expose());
        }
        tracing::debug!(model = %request.model, "starting provider stream");

        // Opening the response (connect, request write, response headers) is
        // bounded by the stall window, not a total-request deadline.
        let response = tokio::time::timeout(self.stall_timeout, builder.send())
            .await
            .map_err(|_| ProviderError::stream_stalled(self.stall_timeout))??;
        let status = response.status();
        if !status.is_success() {
            return Err(classify_error_response(status.as_u16(), response).await);
        }

        let body = response.bytes_stream();
        Ok(into_event_stream(body, self.stall_timeout))
    }
}

fn translate_tool(tool: &ToolSpec) -> Value {
    json!({
        "name": tool.name,
        "description": tool.description,
        "input_schema": tool.input_schema,
    })
}

/// Translate the internal message list into Anthropic's `(system, messages)`
/// pair. Only the *leading* run of system messages is hoisted to the top-level
/// string; a system message injected later in the conversation keeps its
/// position and is delivered as user-role content, since this wire has no
/// positional system role (see docs/04 §Late System Messages). Tool results
/// become `tool_result` blocks in a user message; consecutive messages that map
/// to the same role are merged, since the API requires alternating roles.
fn translate_messages(messages: &[Message]) -> (Vec<String>, Vec<Value>) {
    // The leading system run is returned as its ordered text blocks (not joined),
    // so the caller can either join them (no caching) or emit a block array with a
    // cache breakpoint on the stable prefix. The stable system prompt is the first
    // block; per-turn volatile context (memory, project instructions) follows it.
    let mut system: Vec<String> = Vec::new();
    let mut turns: Vec<(&'static str, Vec<Value>)> = Vec::new();
    let mut in_leading_system = true;

    for message in messages {
        if message.role == Role::System && in_leading_system {
            for block in &message.content {
                if let ContentBlock::Text { text } = block {
                    system.push(text.clone());
                }
            }
            continue;
        }
        in_leading_system = false;

        let role = anthropic_role(message.role);
        let blocks = translate_blocks(message);
        if blocks.is_empty() {
            continue;
        }
        match turns.last_mut() {
            Some((last_role, last_blocks)) if *last_role == role => last_blocks.extend(blocks),
            _ => turns.push((role, blocks)),
        }
    }

    let messages = turns
        .into_iter()
        .map(|(role, content)| json!({ "role": role, "content": anthropic_content(content) }))
        .collect();
    (system, messages)
}

/// An ephemeral prompt-cache breakpoint marker.
fn ephemeral_cache_control() -> Value {
    json!({ "type": "ephemeral" })
}

fn anthropic_content(blocks: Vec<Value>) -> Value {
    let mut text_parts = Vec::new();
    for block in &blocks {
        let Some(text) = block
            .as_object()
            .filter(|obj| obj.get("type").and_then(Value::as_str) == Some("text"))
            .and_then(|obj| obj.get("text"))
            .and_then(Value::as_str)
        else {
            return Value::Array(blocks);
        };
        text_parts.push(text);
    }
    json!(text_parts.join("\n"))
}

fn translate_blocks(message: &Message) -> Vec<Value> {
    let mut blocks = Vec::new();
    for block in &message.content {
        match block {
            ContentBlock::Text { text } => blocks.push(json!({ "type": "text", "text": text })),
            // A thinking block may only be sent back with its signature; one
            // without a signature is dropped from the request.
            ContentBlock::Reasoning {
                text,
                signature: Some(signature),
                ..
            } => blocks.push(json!({
                "type": "thinking",
                "thinking": text,
                "signature": signature,
            })),
            ContentBlock::ToolUse(call) => blocks.push(json!({
                "type": "tool_use",
                "id": call.id.as_str(),
                "name": call.name,
                "input": call.input,
            })),
            ContentBlock::ToolResult(result) => {
                let content = match &result.image {
                    Some(image) => json!([
                        { "type": "text", "text": result.output },
                        {
                            "type": "image",
                            "source": {
                                "type": "base64",
                                "media_type": image.media_type,
                                "data": image.data,
                            }
                        }
                    ]),
                    None => json!(result.output),
                };
                blocks.push(json!({
                    "type": "tool_result",
                    "tool_use_id": result.id.as_str(),
                    "content": content,
                    "is_error": result.is_error(),
                }));
            }
            ContentBlock::Image { media_type, data } => blocks.push(json!({
                "type": "image",
                "source": {
                    "type": "base64",
                    "media_type": media_type,
                    "data": data,
                },
            })),
            _ => {}
        }
    }
    blocks
}

fn anthropic_role(role: Role) -> &'static str {
    match role {
        // Tool results and surfaced shell runs are delivered in a user turn.
        Role::User | Role::Tool | Role::UserShell => "user",
        Role::Assistant => "assistant",
        // A non-leading system message keeps its position as user-role content;
        // this wire has no positional system role.
        Role::System => "user",
    }
}

async fn classify_error_response(status: u16, response: reqwest::Response) -> ProviderError {
    let request_id = response
        .headers()
        .get("request-id")
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);
    let quota = quota_from_headers(response.headers());
    let body = response.text().await.unwrap_or_default();
    // Surface the provider's error payload (e.g. on a 500) for the run log. The
    // body is the API's own error JSON and never echoes the credential.
    tracing::error!(
        status,
        request_id = request_id.as_deref().unwrap_or("-"),
        body = %body,
        "anthropic provider returned an error response"
    );
    let code = serde_json::from_str::<Value>(&body)
        .ok()
        .and_then(|v| v["error"]["type"].as_str().map(str::to_string));
    ProviderError::from_http(status, code.as_deref(), request_id, quota)
}

fn quota_from_headers(headers: &reqwest::header::HeaderMap) -> QuotaInfo {
    let header = |name: &str| headers.get(name).and_then(|v| v.to_str().ok());
    // `retry-after` is delay-seconds (or an HTTP-date); the documented
    // `anthropic-ratelimit-*-reset` headers carry RFC 3339 timestamps.
    // Unparseable values degrade to absent metadata, never an error.
    let retry_after = header("retry-after")
        .and_then(|value| parse_retry_after(value, std::time::SystemTime::now()));
    let mut reset_at = None;
    let mut limit_kind = None;
    for kind in ["requests", "tokens", "input-tokens", "output-tokens"] {
        let name = format!("anthropic-ratelimit-{kind}-reset");
        if let Some(epoch) = header(&name).and_then(parse_rfc3339_epoch) {
            reset_at = Some(epoch);
            limit_kind = Some(kind.to_string());
            break;
        }
    }
    if limit_kind.is_none() && headers.contains_key("anthropic-ratelimit-requests-limit") {
        limit_kind = Some("requests".to_string());
    }
    QuotaInfo {
        retry_after,
        reset_at,
        limit_kind,
        retryable: true,
        raw_provider_code: None,
    }
}

fn into_event_stream<S, B>(body: S, stall_timeout: Duration) -> ModelEventStream
where
    S: futures::Stream<Item = reqwest::Result<B>> + Send + 'static,
    B: AsRef<[u8]> + Send + 'static,
{
    struct StreamState<S> {
        body: std::pin::Pin<Box<S>>,
        decoder: SseDecoder,
        queue: VecDeque<Result<ModelEvent, ProviderError>>,
        /// Set once the stall window elapsed between chunks; the stream ends
        /// after the queued stall error is drained instead of polling a body
        /// that already proved silent.
        stalled: bool,
    }

    let state = StreamState {
        body: Box::pin(body),
        decoder: SseDecoder::default(),
        queue: VecDeque::new(),
        stalled: false,
    };

    futures::stream::unfold(state, move |mut state| async move {
        loop {
            if let Some(item) = state.queue.pop_front() {
                return Some((item, state));
            }
            if state.stalled {
                return None;
            }
            match tokio::time::timeout(stall_timeout, state.body.next()).await {
                Err(_elapsed) => {
                    state.stalled = true;
                    state
                        .queue
                        .push_back(Err(ProviderError::stream_stalled(stall_timeout)));
                }
                Ok(Some(Ok(bytes))) => state.decoder.push(bytes.as_ref(), &mut state.queue),
                Ok(Some(Err(err))) => state
                    .queue
                    .push_back(Err(ProviderError::from_response_body_error(err))),
                Ok(None) => {
                    state.decoder.finish(&mut state.queue);
                    return state.queue.pop_front().map(|item| (item, state));
                }
            }
        }
    })
    .boxed()
}

type EventQueue = VecDeque<Result<ModelEvent, ProviderError>>;

/// Incremental decoder for Anthropic's typed server-sent events. Tool input
/// arrives as `input_json_delta` fragments accumulated per content-block index
/// and assembled into a single [`ModelEvent::ToolCall`] at `content_block_stop`.
/// Raw bytes are buffered and only complete lines are decoded, so a multi-byte
/// UTF-8 character split across network chunks is never corrupted.
///
/// A tool block whose accumulated arguments do not parse is *not* judged at
/// `content_block_stop`: `stop_reason` arrives one event later, on
/// `message_delta`, and it decides the fate. When the provider stopped at
/// `max_tokens` the arguments were cut off by the output cap — the partial
/// call is discarded (never repaired, never emitted) and the
/// [`ModelEvent::OutputLimit`] names the tool; any other ending reports the
/// complete-but-invalid payload as [`ProviderError::MalformedToolArguments`]
/// with the tool name and byte count so the harness can steer a chunked
/// retry.
#[derive(Default)]
struct SseDecoder {
    buf: Vec<u8>,
    thinking: InlineThinkingFilter,
    tools: BTreeMap<u64, ToolAccum>,
    /// Tool blocks that closed with unparseable arguments, in block order,
    /// waiting for the stop reason to decide whether they were truncated by
    /// the output cap or genuinely malformed.
    unparsed_tools: Vec<UnparsedTool>,
    open_blocks: BTreeSet<u64>,
    closed_blocks: usize,
    saw_content_delta: bool,
    input_tokens: u64,
    cache_creation_input_tokens: u64,
    cache_read_input_tokens: u64,
    done: bool,
    warned_stop_reason: bool,
    saw_stop_reason: bool,
    /// `stop_reason: max_tokens` was seen: later unparseable tool blocks are
    /// output-cap truncations, not malformed calls.
    output_limited: bool,
}

#[derive(Default)]
struct ToolAccum {
    id: String,
    name: String,
    input: String,
}

/// A closed tool block whose arguments did not parse as JSON.
struct UnparsedTool {
    name: String,
    bytes: usize,
    reason: String,
}

/// Drives the SSE decoder over arbitrary bytes for the fuzz harness: the
/// input is split at a fuzzer-chosen point so chunk-boundary buffering is
/// exercised, then finished, with every produced event consumed.
#[cfg(feature = "fuzzing")]
#[doc(hidden)]
pub fn fuzz_sse_decoder(data: &[u8]) {
    let mut out = EventQueue::new();
    let mut decoder = SseDecoder::default();
    let split = data
        .first()
        .map(|byte| usize::from(*byte) % data.len().max(1))
        .unwrap_or(0);
    let (head, tail) = data.split_at(split.min(data.len()));
    decoder.push(head, &mut out);
    decoder.push(tail, &mut out);
    decoder.finish(&mut out);
    out.clear();
}

impl SseDecoder {
    fn push(&mut self, bytes: &[u8], out: &mut EventQueue) {
        // Buffer raw bytes; only complete lines are decoded. A multi-byte
        // character cannot contain a newline byte, so splitting at `\n` never
        // splits a character.
        self.buf.extend_from_slice(bytes);
        while let Some(pos) = self.buf.iter().position(|&b| b == b'\n') {
            let line: Vec<u8> = self.buf.drain(..=pos).collect();
            let line = String::from_utf8_lossy(&line);
            self.process_line(line.trim(), out);
        }
    }

    fn finish(&mut self, out: &mut EventQueue) {
        if !self.buf.is_empty() {
            let tail = std::mem::take(&mut self.buf);
            let line = String::from_utf8_lossy(&tail);
            if !line.trim().is_empty() {
                self.process_line(line.trim(), out);
            }
        }
        self.flush_thinking(out);
        // No stop reason ever arrived: an unparseable tool payload cannot be
        // blamed on the output cap, so it is reported as malformed.
        self.report_malformed_tools(out);
        if !self.done {
            if self.saw_stop_reason && self.open_blocks.is_empty() && self.content_complete() {
                self.emit_done(out);
            } else {
                self.done = true;
                out.push_back(Err(ProviderError::StreamTruncated {
                    detail: "stream ended before a completion marker".to_string(),
                }));
            }
        }
    }

    fn content_complete(&self) -> bool {
        !self.saw_content_delta || self.closed_blocks > 0
    }

    fn flush_thinking(&mut self, out: &mut EventQueue) {
        for event in self.thinking.finish() {
            out.push_back(Ok(event));
        }
    }

    fn emit_done(&mut self, out: &mut EventQueue) {
        if !self.done {
            self.flush_thinking(out);
            self.done = true;
            out.push_back(Ok(ModelEvent::Done));
        }
    }

    fn process_line(&mut self, line: &str, out: &mut EventQueue) {
        // Only `data:` lines carry JSON; the `event:` line duplicates the
        // payload's `type` field, so it is ignored.
        let Some(payload) = line.strip_prefix("data:") else {
            return;
        };
        let payload = payload.trim();
        if payload.is_empty() {
            return;
        }
        match serde_json::from_str::<Value>(payload) {
            Ok(event) => self.handle_event(&event, out),
            Err(e) => out.push_back(Err(ProviderError::StreamDecode(e.to_string()))),
        }
    }

    fn handle_event(&mut self, event: &Value, out: &mut EventQueue) {
        match event["type"].as_str() {
            Some("message_start") => {
                let usage = &event["message"]["usage"];
                self.input_tokens = usage["input_tokens"].as_u64().unwrap_or(0);
                // Prompt-cache tokens are reported here, on message_start, not in
                // the message_delta that carries output_tokens.
                self.cache_creation_input_tokens =
                    usage["cache_creation_input_tokens"].as_u64().unwrap_or(0);
                self.cache_read_input_tokens =
                    usage["cache_read_input_tokens"].as_u64().unwrap_or(0);
            }
            Some("content_block_start") => {
                let index = event["index"].as_u64().unwrap_or(0);
                self.open_blocks.insert(index);
                if event["content_block"]["type"].as_str() == Some("tool_use") {
                    let accum = self.tools.entry(index).or_default();
                    accum.id = event["content_block"]["id"]
                        .as_str()
                        .unwrap_or("")
                        .to_string();
                    accum.name = event["content_block"]["name"]
                        .as_str()
                        .unwrap_or("")
                        .to_string();
                }
            }
            Some("content_block_delta") => {
                self.saw_content_delta = true;
                self.handle_delta(event, out);
            }
            Some("content_block_stop") => {
                let index = event["index"].as_u64().unwrap_or(0);
                if self.open_blocks.remove(&index) {
                    self.closed_blocks = self.closed_blocks.saturating_add(1);
                }
                self.flush_tool(index, out);
            }
            Some("message_delta") => {
                if let Some(output_tokens) = event["usage"]["output_tokens"].as_u64() {
                    out.push_back(Ok(ModelEvent::Usage(TokenUsage {
                        input_tokens: self.input_tokens,
                        output_tokens,
                        cache_creation_input_tokens: self.cache_creation_input_tokens,
                        cache_read_input_tokens: self.cache_read_input_tokens,
                    })));
                }
                if let Some(reason) = event["delta"]["stop_reason"].as_str() {
                    self.saw_stop_reason = true;
                    if reason == "max_tokens" {
                        self.output_limited = true;
                    } else {
                        // Any other ending means the model finished the call on
                        // its own terms: an unparseable payload is malformed.
                        self.report_malformed_tools(out);
                    }
                    self.warn_for_stop_reason(reason, out);
                }
            }
            Some("message_stop") => {
                self.report_malformed_tools(out);
                if self.open_blocks.is_empty() && self.content_complete() {
                    self.emit_done(out);
                } else {
                    // `message_stop` arrived with a content block still open (or no
                    // content framed): the response was cut mid-content, not a
                    // malformed event — a truncation the turn loop can retry.
                    self.done = true;
                    out.push_back(Err(ProviderError::StreamTruncated {
                        detail: "stream stopped before content lifecycle completed".to_string(),
                    }));
                }
            }
            Some("error") => {
                let message = event["error"]["message"]
                    .as_str()
                    .unwrap_or("stream error")
                    .to_string();
                out.push_back(Err(ProviderError::StreamDecode(message)));
            }
            // `ping` and unknown event types are ignored.
            _ => {}
        }
    }

    fn handle_delta(&mut self, event: &Value, out: &mut EventQueue) {
        let delta = &event["delta"];
        match delta["type"].as_str() {
            Some("text_delta") => {
                if let Some(text) = delta["text"].as_str() {
                    if !text.is_empty() {
                        for event in self.thinking.push(text) {
                            out.push_back(Ok(event));
                        }
                    }
                }
            }
            Some("thinking_delta") => {
                if let Some(text) = delta["thinking"].as_str() {
                    if !text.is_empty() {
                        out.push_back(Ok(ModelEvent::ReasoningDelta(text.to_string())));
                    }
                }
            }
            Some("input_json_delta") => {
                if let Some(fragment) = delta["partial_json"].as_str() {
                    let index = event["index"].as_u64().unwrap_or(0);
                    self.tools
                        .entry(index)
                        .or_default()
                        .input
                        .push_str(fragment);
                }
            }
            _ => {}
        }
    }

    fn flush_tool(&mut self, index: u64, out: &mut EventQueue) {
        let Some(accum) = self.tools.remove(&index) else {
            return;
        };
        if accum.name.is_empty() {
            return;
        }
        let input_json = if accum.input.trim().is_empty() {
            json!({})
        } else {
            match serde_json::from_str::<Value>(&accum.input) {
                Ok(value) => value,
                Err(e) => {
                    // Do not judge yet: whether this is a cap truncation or a
                    // malformed call is known only once the stop reason
                    // arrives. Never repair the JSON — a truncated file write
                    // that "succeeds" is worse than one that fails.
                    if !self.output_limited {
                        self.unparsed_tools.push(UnparsedTool {
                            name: accum.name,
                            bytes: accum.input.len(),
                            reason: e.to_string(),
                        });
                    }
                    return;
                }
            }
        };
        out.push_back(Ok(ModelEvent::ToolCall {
            id: accum.id,
            name: accum.name,
            input_json,
            provider_metadata: None,
        }));
    }

    /// Report every parked unparseable tool block as a malformed call. A no-op
    /// once the output cap has been blamed: those blocks were discarded.
    fn report_malformed_tools(&mut self, out: &mut EventQueue) {
        if self.output_limited {
            self.unparsed_tools.clear();
            return;
        }
        for tool in std::mem::take(&mut self.unparsed_tools) {
            out.push_back(Err(ProviderError::MalformedToolArguments {
                tool: tool.name,
                bytes: tool.bytes,
                reason: tool.reason,
            }));
        }
    }

    /// "`write_file` arguments (41806 bytes)" for one truncated block, or a
    /// comma-joined list for several; `None` when no tool block was cut off.
    fn unparsed_tool_summary(&self) -> Option<String> {
        if self.unparsed_tools.is_empty() {
            return None;
        }
        let parts: Vec<String> = self
            .unparsed_tools
            .iter()
            .map(|tool| format!("`{}` arguments ({} bytes)", tool.name, tool.bytes))
            .collect();
        Some(parts.join(", "))
    }

    fn warn_for_stop_reason(&mut self, reason: &str, out: &mut EventQueue) {
        if self.warned_stop_reason {
            return;
        }
        let message = match reason {
            "end_turn" | "tool_use" => None,
            "max_tokens" => {
                self.warned_stop_reason = true;
                let summary = self.unparsed_tool_summary();
                let truncated_tools: Vec<String> = std::mem::take(&mut self.unparsed_tools)
                    .into_iter()
                    .map(|tool| tool.name)
                    .collect();
                let message = match summary {
                    Some(summary) => {
                        let (subject, verb) = if truncated_tools.len() == 1 {
                            ("the partial tool call", "was")
                        } else {
                            ("the partial tool calls", "were")
                        };
                        format!(
                            "provider stopped at max_tokens while streaming {summary}; {subject} {verb} \
                             discarded — the output cap is shared with any prose before the call, so write the \
                             file in smaller pieces (write_file, then append_file), skip a long preamble, or \
                             raise provider max_tokens"
                        )
                    }
                    None => "provider stopped at max_tokens; output may be truncated".to_string(),
                };
                out.push_back(Ok(ModelEvent::OutputLimit {
                    message,
                    truncated_tools,
                }));
                return;
            }
            "pause_turn" => Some(
                "provider paused during server-tool processing; a continuation may be required"
                    .to_string(),
            ),
            "refusal" => Some("provider refused the request".to_string()),
            "stop_sequence" => Some(
                "provider stopped at a configured stop sequence; output may be partial".to_string(),
            ),
            other if other.trim().is_empty() => None,
            other => Some(format!("provider stopped with reason `{other}`")),
        };
        if let Some(message) = message {
            self.warned_stop_reason = true;
            out.push_back(Ok(ModelEvent::ProviderWarning { message }));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures::StreamExt;

    fn collect_sse(chunks: &[&str]) -> Vec<Result<ModelEvent, ProviderError>> {
        let mut decoder = SseDecoder::default();
        let mut out = EventQueue::new();
        for chunk in chunks {
            decoder.push(chunk.as_bytes(), &mut out);
        }
        decoder.finish(&mut out);
        out.into_iter().collect()
    }

    #[test]
    fn parses_streaming_text_and_usage() {
        let events = collect_sse(&[
            "data: {\"type\":\"message_start\",\"message\":{\"usage\":{\"input_tokens\":7}}}\n",
            "data: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"text\",\"text\":\"\"}}\n",
            "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"Hel\"}}\n",
            "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"lo\"}}\n",
            "data: {\"type\":\"content_block_stop\",\"index\":0}\n",
            "data: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"end_turn\"},\"usage\":{\"output_tokens\":5}}\n",
            "data: {\"type\":\"message_stop\"}\n",
        ]);
        let text: String = events
            .iter()
            .filter_map(|e| match e {
                Ok(ModelEvent::TextDelta(t)) => Some(t.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(text, "Hello");
        assert!(events.iter().any(|e| matches!(
            e,
            Ok(ModelEvent::Usage(u)) if u.input_tokens == 7 && u.output_tokens == 5
        )));
        assert!(matches!(events.last(), Some(Ok(ModelEvent::Done))));
    }

    #[test]
    fn parses_prompt_cache_usage_from_message_start() {
        // Cache tokens are reported on message_start (alongside input_tokens),
        // not on the message_delta that carries output_tokens; the decoder must
        // carry them forward onto the emitted usage.
        let events = collect_sse(&[
            "data: {\"type\":\"message_start\",\"message\":{\"usage\":{\"input_tokens\":12,\"cache_creation_input_tokens\":50,\"cache_read_input_tokens\":100000}}}\n",
            "data: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"text\",\"text\":\"\"}}\n",
            "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"hi\"}}\n",
            "data: {\"type\":\"content_block_stop\",\"index\":0}\n",
            "data: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"end_turn\"},\"usage\":{\"output_tokens\":3}}\n",
            "data: {\"type\":\"message_stop\"}\n",
        ]);
        let usage = events
            .iter()
            .find_map(|e| match e {
                Ok(ModelEvent::Usage(u)) => Some(*u),
                _ => None,
            })
            .expect("a usage event");
        assert_eq!(usage.input_tokens, 12);
        assert_eq!(usage.cache_creation_input_tokens, 50);
        assert_eq!(usage.cache_read_input_tokens, 100_000);
        assert_eq!(usage.output_tokens, 3);
        // Effective input = fresh + created + read (the whole prompt the model saw).
        assert_eq!(usage.effective_input_tokens(), 100_062);
    }

    #[test]
    fn accepts_the_normalized_prism_proxy_lifecycle() {
        // Prism's llama.cpp fork omits content_block_start. LocalBox's shared
        // proxy normalizes that server output and flushes its held text before
        // content_block_stop; LocalPilot remains strict and accepts the result.
        let events = collect_sse(&[
            "event: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"usage\":{\"input_tokens\":4}}}\n\n",
            "event: content_block_start\ndata: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"text\",\"text\":\"\"}}\n\n",
            "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"\"}}\n\n",
            "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"OK\"}}\n\n",
            "event: content_block_stop\ndata: {\"type\":\"content_block_stop\",\"index\":0}\n\n",
            "event: message_delta\ndata: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"end_turn\"},\"usage\":{\"output_tokens\":2}}\n\n",
            "event: message_stop\ndata: {\"type\":\"message_stop\"}\n\n",
        ]);
        let text: String = events
            .iter()
            .filter_map(|event| match event {
                Ok(ModelEvent::TextDelta(text)) => Some(text.as_str()),
                _ => None,
            })
            .collect();

        assert_eq!(text, "OK");
        assert!(matches!(events.last(), Some(Ok(ModelEvent::Done))));
        assert!(!events
            .iter()
            .any(|event| matches!(event, Err(ProviderError::StreamTruncated { .. }))));
    }

    #[test]
    fn assembles_incremental_tool_use() {
        let events = collect_sse(&[
            "data: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"tool_use\",\"id\":\"toolu_1\",\"name\":\"read_file\",\"input\":{}}}\n",
            "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"input_json_delta\",\"partial_json\":\"{\\\"path\\\":\"}}\n",
            "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"input_json_delta\",\"partial_json\":\"\\\"a.rs\\\"}\"}}\n",
            "data: {\"type\":\"content_block_stop\",\"index\":0}\n",
            "data: {\"type\":\"message_stop\"}\n",
        ]);
        let call = events.iter().find_map(|e| match e {
            Ok(ModelEvent::ToolCall {
                id,
                name,
                input_json,
                ..
            }) => Some((id.clone(), name.clone(), input_json.clone())),
            _ => None,
        });
        let (id, name, input) = call.expect("a tool call was emitted");
        assert_eq!(id, "toolu_1");
        assert_eq!(name, "read_file");
        assert_eq!(input["path"], "a.rs");
    }

    #[test]
    fn parses_thinking_delta() {
        let events = collect_sse(&[
            "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"thinking_delta\",\"thinking\":\"hmm\"}}\n",
            "data: {\"type\":\"message_stop\"}\n",
        ]);
        assert!(events
            .iter()
            .any(|e| matches!(e, Ok(ModelEvent::ReasoningDelta(r)) if r == "hmm")));
    }

    #[test]
    fn routes_inline_think_tags_to_reasoning() {
        let events = collect_sse(&[
            "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"visible <think>private</think> tail\"}}\n",
            "data: {\"type\":\"message_stop\"}\n",
        ]);
        let text: String = events
            .iter()
            .filter_map(|e| match e {
                Ok(ModelEvent::TextDelta(t)) => Some(t.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(text, "visible  tail");
        assert!(events
            .iter()
            .any(|e| matches!(e, Ok(ModelEvent::ReasoningDelta(r)) if r == "private")));
    }

    #[test]
    fn error_event_yields_typed_error() {
        let events = collect_sse(&[
            "data: {\"type\":\"error\",\"error\":{\"type\":\"overloaded_error\",\"message\":\"overloaded\"}}\n",
        ]);
        assert!(events
            .iter()
            .any(|e| matches!(e, Err(ProviderError::StreamDecode(m)) if m == "overloaded")));
    }

    #[test]
    fn max_tokens_stop_reason_yields_warning() {
        let events = collect_sse(&[
            "data: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"max_tokens\"},\"usage\":{\"output_tokens\":5}}\n",
            "data: {\"type\":\"message_stop\"}\n",
        ]);
        assert!(events.iter().any(|e| matches!(
            e,
            Ok(ModelEvent::OutputLimit { message, .. })
                if message.contains("max_tokens")
        )));
    }

    #[test]
    fn max_tokens_truncated_tool_input_is_discarded_and_named() {
        // The model ran out of output budget partway through a write_file
        // payload: content_block_stop closes the block with unparseable JSON,
        // then message_delta carries the diagnosis. Mirrors the OpenAI
        // decoder's length-finish handling: no decode error, no malformed-
        // arguments error, no half-applied tool call — one OutputLimit that
        // names the tool and the size.
        let events = collect_sse(&[
            "data: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"text\",\"text\":\"\"}}\n",
            "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"Rewriting the module.\"}}\n",
            "data: {\"type\":\"content_block_stop\",\"index\":0}\n",
            "data: {\"type\":\"content_block_start\",\"index\":1,\"content_block\":{\"type\":\"tool_use\",\"id\":\"toolu_1\",\"name\":\"write_file\",\"input\":{}}}\n",
            "data: {\"type\":\"content_block_delta\",\"index\":1,\"delta\":{\"type\":\"input_json_delta\",\"partial_json\":\"{\\\"path\\\":\\\"a.rs\\\",\\\"content\\\":\\\"fn main() {\"}}\n",
            "data: {\"type\":\"content_block_stop\",\"index\":1}\n",
            "data: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"max_tokens\"},\"usage\":{\"output_tokens\":16384}}\n",
            "data: {\"type\":\"message_stop\"}\n",
        ]);
        let limit = events.iter().find_map(|e| match e {
            Ok(ModelEvent::OutputLimit {
                message,
                truncated_tools,
            }) => Some((message.clone(), truncated_tools.clone())),
            _ => None,
        });
        let (message, truncated_tools) = limit.expect("an output-limit event was emitted");
        assert!(message.contains("max_tokens"), "{message}");
        assert!(message.contains("`write_file`"), "{message}");
        assert!(message.contains("bytes"), "{message}");
        assert!(message.contains("smaller pieces"), "{message}");
        assert!(message.contains("tool call was discarded"), "{message}");
        assert!(
            !message.contains("  "),
            "no in-source padding leaks: {message}"
        );
        assert!(
            !message.contains("column"),
            "no bare serde offset: {message}"
        );
        assert_eq!(truncated_tools, vec!["write_file".to_string()]);
        assert!(!events
            .iter()
            .any(|e| matches!(e, Err(ProviderError::StreamDecode(_)))));
        assert!(!events
            .iter()
            .any(|e| matches!(e, Err(ProviderError::MalformedToolArguments { .. }))));
        assert!(!events
            .iter()
            .any(|e| matches!(e, Ok(ModelEvent::ToolCall { .. }))));
        assert!(matches!(events.last(), Some(Ok(ModelEvent::Done))));
    }

    #[test]
    fn complete_but_invalid_tool_input_is_malformed_with_tool_name() {
        // The model finished on its own terms (stop_reason tool_use) but the
        // payload is not JSON: a typed MalformedToolArguments carrying the tool
        // and byte count, so the harness can steer a chunked retry — never a
        // generic decode error.
        let events = collect_sse(&[
            "data: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"tool_use\",\"id\":\"toolu_1\",\"name\":\"write_file\",\"input\":{}}}\n",
            "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"input_json_delta\",\"partial_json\":\"{ not json\"}}\n",
            "data: {\"type\":\"content_block_stop\",\"index\":0}\n",
            "data: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"tool_use\"},\"usage\":{\"output_tokens\":9}}\n",
            "data: {\"type\":\"message_stop\"}\n",
        ]);
        assert!(events.iter().any(|e| matches!(
            e,
            Err(ProviderError::MalformedToolArguments { tool, bytes, .. })
                if tool == "write_file" && *bytes > 0
        )));
        assert!(!events
            .iter()
            .any(|e| matches!(e, Err(ProviderError::StreamDecode(_)))));
        assert!(!events
            .iter()
            .any(|e| matches!(e, Ok(ModelEvent::ToolCall { .. }))));
    }

    #[test]
    fn unparseable_tool_input_without_a_stop_reason_is_malformed() {
        // A server that never sends stop_reason cannot blame the output cap:
        // the payload is reported as malformed at message_stop.
        let events = collect_sse(&[
            "data: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"tool_use\",\"id\":\"toolu_1\",\"name\":\"edit_file\",\"input\":{}}}\n",
            "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"input_json_delta\",\"partial_json\":\"{\\\"path\\\":\"}}\n",
            "data: {\"type\":\"content_block_stop\",\"index\":0}\n",
            "data: {\"type\":\"message_stop\"}\n",
        ]);
        assert!(events.iter().any(|e| matches!(
            e,
            Err(ProviderError::MalformedToolArguments { tool, .. }) if tool == "edit_file"
        )));
        assert!(!events
            .iter()
            .any(|e| matches!(e, Err(ProviderError::StreamDecode(_)))));
    }

    #[test]
    fn multiple_tool_blocks_still_flush_in_index_order() {
        let events = collect_sse(&[
            "data: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"tool_use\",\"id\":\"toolu_1\",\"name\":\"read_file\",\"input\":{}}}\n",
            "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"input_json_delta\",\"partial_json\":\"{\\\"path\\\":\\\"a.rs\\\"}\"}}\n",
            "data: {\"type\":\"content_block_stop\",\"index\":0}\n",
            "data: {\"type\":\"content_block_start\",\"index\":1,\"content_block\":{\"type\":\"tool_use\",\"id\":\"toolu_2\",\"name\":\"list_files\",\"input\":{}}}\n",
            "data: {\"type\":\"content_block_delta\",\"index\":1,\"delta\":{\"type\":\"input_json_delta\",\"partial_json\":\"{}\"}}\n",
            "data: {\"type\":\"content_block_stop\",\"index\":1}\n",
            "data: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"tool_use\"}}\n",
            "data: {\"type\":\"message_stop\"}\n",
        ]);
        let names: Vec<String> = events
            .iter()
            .filter_map(|e| match e {
                Ok(ModelEvent::ToolCall { name, .. }) => Some(name.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(
            names,
            vec!["read_file".to_string(), "list_files".to_string()]
        );
        assert!(matches!(events.last(), Some(Ok(ModelEvent::Done))));
    }

    #[test]
    fn normal_tool_use_stop_reason_is_quiet() {
        let events = collect_sse(&[
            "data: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"tool_use\"}}\n",
            "data: {\"type\":\"message_stop\"}\n",
        ]);
        assert!(!events
            .iter()
            .any(|e| matches!(e, Ok(ModelEvent::ProviderWarning { .. }))));
    }

    #[test]
    fn rejects_text_when_transport_ends_before_a_completion_marker() {
        let events = collect_sse(&[
            "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"Let me start by understanding the p\"}}\n",
        ]);
        assert!(events.iter().any(|event| matches!(
            event,
            Err(ProviderError::StreamTruncated { detail })
                if detail.contains("completion marker")
        )));
        assert!(!events
            .iter()
            .any(|event| matches!(event, Ok(ModelEvent::Done))));
    }

    #[test]
    fn stop_reason_is_a_completion_marker_for_compatible_servers() {
        let events = collect_sse(&[
            "data: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"text\",\"text\":\"\"}}\n",
            "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"complete\"}}\n",
            "data: {\"type\":\"content_block_stop\",\"index\":0}\n",
            "data: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"end_turn\"}}\n",
        ]);
        assert!(matches!(events.last(), Some(Ok(ModelEvent::Done))));
    }

    #[test]
    fn stop_reason_does_not_complete_an_open_text_block() {
        let events = collect_sse(&[
            "data: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"text\",\"text\":\"\"}}\n",
            "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"cut off mid wor\"}}\n",
            "data: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"end_turn\"}}\n",
        ]);
        assert!(events.iter().any(|event| matches!(
            event,
            Err(ProviderError::StreamTruncated { detail })
                if detail.contains("completion marker")
        )));
        assert!(!events
            .iter()
            .any(|event| matches!(event, Ok(ModelEvent::Done))));
    }

    #[test]
    fn stop_reason_does_not_complete_unframed_text_deltas() {
        let events = collect_sse(&[
            "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"cut off mid wor\"}}\n",
            "data: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"end_turn\"}}\n",
        ]);
        assert!(events.iter().any(|event| matches!(
            event,
            Err(ProviderError::StreamTruncated { detail })
                if detail.contains("completion marker")
        )));
        assert!(!events
            .iter()
            .any(|event| matches!(event, Ok(ModelEvent::Done))));
    }

    #[test]
    fn message_stop_does_not_complete_unframed_text_deltas() {
        let events = collect_sse(&[
            "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"cut off mid wor\"}}\n",
            "data: {\"type\":\"message_stop\"}\n",
        ]);
        assert!(events
            .iter()
            .any(|event| matches!(event, Err(ProviderError::StreamTruncated { .. }))));
        assert!(!events
            .iter()
            .any(|event| matches!(event, Ok(ModelEvent::Done))));
    }

    #[test]
    fn endpoint_normalizes_to_v1_messages() {
        // Both the SDK convention (no `/v1`) and an explicit `/v1` base resolve
        // to the documented `/v1/messages` path.
        for base in [
            "https://api.anthropic.com",
            "https://api.anthropic.com/",
            "https://api.anthropic.com/v1",
            "http://127.0.0.1:11435",
        ] {
            let provider = AnthropicProvider::new("a", "A", base, None);
            assert!(
                provider.endpoint().ends_with("/v1/messages"),
                "base {base} -> {}",
                provider.endpoint()
            );
            assert!(!provider.endpoint().contains("/v1/v1/"));
        }
    }

    /// The declared replay rule is the rule `build_body` follows: an unsigned
    /// reasoning block is not in the request, a signed one is.
    #[test]
    fn the_declared_reasoning_replay_matches_the_request_body() {
        use localpilot_llm_core::provider::ReasoningReplay;
        let provider = AnthropicProvider::new("a", "A", "http://127.0.0.1:11435/v1", None);
        assert_eq!(provider.replays_reasoning(), ReasoningReplay::SignedOnly);
        let reasoning = |signature: Option<&str>, text: &str| {
            Message::new(
                Role::Assistant,
                vec![ContentBlock::Reasoning {
                    text: text.to_string(),
                    signature: signature.map(str::to_string),
                    provider_metadata: None,
                }],
            )
        };
        let unsigned = provider
            .build_body(&ModelRequest::new(
                "m",
                vec![reasoning(None, "unsent thought")],
            ))
            .to_string();
        assert!(!unsigned.contains("unsent thought"), "{unsigned}");
        let signed = provider
            .build_body(&ModelRequest::new(
                "m",
                vec![reasoning(Some("sig-1"), "sent thought")],
            ))
            .to_string();
        assert!(signed.contains("sent thought"), "{signed}");
    }

    #[test]
    fn build_body_hoists_system_and_sets_max_tokens() {
        let provider = AnthropicProvider::new(
            "anthropic",
            "Anthropic",
            "https://api.anthropic.com/v1",
            None,
        );
        let messages = vec![
            Message::text(Role::System, "be terse"),
            Message::text(Role::User, "hi"),
        ];
        let body = provider.build_body(&ModelRequest::new("claude", messages));
        assert_eq!(body["system"], "be terse");
        assert_eq!(body["max_tokens"], DEFAULT_MAX_TOKENS);
        // The system message is not duplicated into the messages array.
        assert_eq!(body["messages"].as_array().unwrap().len(), 1);
        assert_eq!(body["messages"][0]["role"], "user");
    }

    fn caching_provider() -> AnthropicProvider {
        AnthropicProvider::new(
            "anthropic",
            "Anthropic",
            "https://api.anthropic.com/v1",
            None,
        )
        .with_prompt_caching(true)
    }

    fn a_tool(name: &str) -> ToolSpec {
        ToolSpec {
            name: name.to_string(),
            description: format!("the {name} tool"),
            input_schema: json!({ "type": "object" }),
        }
    }

    #[test]
    fn prompt_caching_marks_the_stable_system_block_only() {
        // A stable system prompt followed by per-turn volatile context. The cache
        // breakpoint must sit on the stable block (index 0) and nowhere else, so
        // the volatile block is re-sent while tools + stable system are cached.
        let messages = vec![
            Message::text(Role::System, "STABLE system prompt"),
            Message::text(Role::System, "volatile per-turn memory"),
            Message::text(Role::User, "hi"),
        ];
        let request = ModelRequest::new("claude", messages).with_tools(vec![a_tool("read")]);
        let body = caching_provider().build_body(&request);

        let system = body["system"].as_array().expect("system is a block array");
        assert_eq!(system.len(), 2);
        assert_eq!(system[0]["text"], "STABLE system prompt");
        assert_eq!(system[0]["cache_control"]["type"], "ephemeral");
        assert_eq!(system[1]["text"], "volatile per-turn memory");
        assert!(system[1].get("cache_control").is_none());
    }

    #[test]
    fn prompt_caching_off_keeps_the_plain_string_system_and_no_breakpoints() {
        let provider = AnthropicProvider::new(
            "anthropic",
            "Anthropic",
            "https://api.anthropic.com/v1",
            None,
        );
        let messages = vec![
            Message::text(Role::System, "STABLE"),
            Message::text(Role::System, "volatile"),
            Message::text(Role::User, "hi"),
        ];
        let request = ModelRequest::new("claude", messages).with_tools(vec![a_tool("read")]);
        let body = provider.build_body(&request);
        // System stays a joined string and no cache_control appears anywhere.
        assert_eq!(body["system"], "STABLE\nvolatile");
        assert!(!body.to_string().contains("cache_control"));
    }

    #[test]
    fn prompt_caching_falls_back_to_the_last_tool_when_there_is_no_system() {
        let messages = vec![Message::text(Role::User, "hi")];
        let request =
            ModelRequest::new("claude", messages).with_tools(vec![a_tool("read"), a_tool("write")]);
        let body = caching_provider().build_body(&request);
        assert!(body.get("system").is_none());
        let tools = body["tools"].as_array().unwrap();
        assert!(tools[0].get("cache_control").is_none());
        assert_eq!(tools[1]["cache_control"]["type"], "ephemeral");
    }

    #[test]
    fn prompt_caching_prefix_is_stable_across_turns() {
        // The cacheable prefix (tools + the stable system block) must be
        // byte-identical across two turns that differ only in the volatile context
        // and the newest user message — otherwise the cache never hits.
        let tools = vec![a_tool("read"), a_tool("write")];
        let turn1 = ModelRequest::new(
            "claude",
            vec![
                Message::text(Role::System, "STABLE system prompt"),
                Message::text(Role::System, "memory: turn one"),
                Message::text(Role::User, "first question"),
            ],
        )
        .with_tools(tools.clone());
        let turn2 = ModelRequest::new(
            "claude",
            vec![
                Message::text(Role::System, "STABLE system prompt"),
                Message::text(Role::System, "memory: a totally different turn two"),
                Message::text(Role::User, "second question, unrelated"),
            ],
        )
        .with_tools(tools);
        let a = caching_provider().build_body(&turn1);
        let b = caching_provider().build_body(&turn2);
        // The cached prefix is identical...
        assert_eq!(a["system"][0], b["system"][0]);
        assert_eq!(a["tools"], b["tools"]);
        // ...while the volatile block genuinely differs (so the test is meaningful).
        assert_ne!(a["system"][1], b["system"][1]);
    }

    #[test]
    fn text_only_turns_use_string_content() {
        let provider = AnthropicProvider::new(
            "anthropic",
            "Anthropic",
            "https://api.anthropic.com/v1",
            None,
        );
        let messages = vec![
            Message::text(Role::User, "first"),
            Message::text(Role::User, "second"),
        ];
        let body = provider.build_body(&ModelRequest::new("claude", messages));
        assert_eq!(body["messages"][0]["role"], "user");
        assert_eq!(body["messages"][0]["content"], "first\nsecond");
    }

    #[test]
    fn default_options_are_applied_without_internal_switches() {
        let mut options = IndexMap::new();
        options.insert("max_tokens".to_string(), json!(123));
        options.insert("suppress_thinking".to_string(), json!(true));
        let provider = AnthropicProvider::new(
            "anthropic",
            "Anthropic",
            "https://api.anthropic.com/v1",
            None,
        )
        .with_default_options(options);
        let body = provider.build_body(&ModelRequest::new("claude", Vec::new()));
        assert_eq!(body["max_tokens"], 123);
        assert!(body.get("suppress_thinking").is_none());
    }

    #[test]
    fn declaration_publishes_the_output_cap_for_the_budget() {
        // No configured max_tokens: the request would use DEFAULT_MAX_TOKENS, so
        // that is exactly what the session budget must reserve.
        let default = AnthropicProvider::new("a", "A", "https://api.anthropic.com/v1", None);
        assert_eq!(
            default.declaration().max_output_tokens,
            Some(DEFAULT_MAX_TOKENS)
        );
        // A configured cap is published verbatim.
        let mut options = IndexMap::new();
        options.insert("max_tokens".to_string(), json!(16_384));
        let configured = AnthropicProvider::new("a", "A", "https://api.anthropic.com/v1", None)
            .with_default_options(options);
        assert_eq!(configured.declaration().max_output_tokens, Some(16_384));
    }

    #[test]
    fn tool_results_merge_into_one_user_turn() {
        use localpilot_core::{ToolCall, ToolResult, ToolUseId};
        let provider = AnthropicProvider::new(
            "anthropic",
            "Anthropic",
            "https://api.anthropic.com/v1",
            None,
        );
        let messages = vec![
            Message::text(Role::User, "go"),
            Message::new(
                Role::Assistant,
                vec![
                    ContentBlock::ToolUse(ToolCall::new(ToolUseId::from("t1"), "a", json!({}))),
                    ContentBlock::ToolUse(ToolCall::new(ToolUseId::from("t2"), "b", json!({}))),
                ],
            ),
            // The session emits one Tool message per result; they must coalesce
            // into a single user turn for the alternating-role requirement.
            Message::new(
                Role::Tool,
                vec![ContentBlock::ToolResult(ToolResult::success(
                    ToolUseId::from("t1"),
                    "one",
                ))],
            ),
            Message::new(
                Role::Tool,
                vec![ContentBlock::ToolResult(ToolResult::success(
                    ToolUseId::from("t2"),
                    "two",
                ))],
            ),
        ];
        let body = provider.build_body(&ModelRequest::new("claude", messages));
        let turns = body["messages"].as_array().unwrap();
        // user("go"), assistant(2 tool_use), then one merged user turn with two
        // tool_result blocks.
        assert_eq!(turns.len(), 3);
        assert_eq!(turns[2]["role"], "user");
        assert_eq!(turns[2]["content"].as_array().unwrap().len(), 2);
    }

    #[test]
    fn image_tool_result_keeps_the_image_inside_its_tool_reply() {
        use localpilot_core::{ToolImage, ToolResult, ToolUseId};
        let provider = AnthropicProvider::new(
            "anthropic",
            "Anthropic",
            "https://api.anthropic.com/v1",
            None,
        );
        let mut result = ToolResult::success(ToolUseId::from("t1"), "opened reference.png");
        result.image = Some(ToolImage {
            media_type: "image/png".to_string(),
            data: "aGVsbG8=".to_string(),
        });
        let body = provider.build_body(&ModelRequest::new(
            "claude",
            vec![Message::new(
                Role::Tool,
                vec![ContentBlock::ToolResult(result)],
            )],
        ));
        let content = &body["messages"][0]["content"][0]["content"];
        assert_eq!(content[0]["type"], "text");
        assert_eq!(content[1]["type"], "image");
        assert_eq!(content[1]["source"]["data"], "aGVsbG8=");
    }

    #[tokio::test]
    async fn a_silent_body_stalls_with_guidance_instead_of_hanging() {
        // A connection that stays open but never delivers a byte must trip the
        // stall window and end the stream — not hang the turn forever, and not
        // read as a server-side truncation.
        let body = futures::stream::pending::<reqwest::Result<Vec<u8>>>();
        let events: Vec<_> = into_event_stream(body, Duration::from_millis(50))
            .collect()
            .await;
        assert_eq!(events.len(), 1);
        assert!(matches!(
            events.first(),
            Some(Err(ProviderError::StreamStalled { .. }))
        ));
    }

    #[tokio::test]
    async fn into_event_stream_rejects_an_empty_body_without_a_completion_marker() {
        let body = futures::stream::iter(Vec::<reqwest::Result<Vec<u8>>>::new());
        let events: Vec<_> = into_event_stream(body, DEFAULT_STALL_TIMEOUT)
            .collect()
            .await;
        assert!(matches!(
            events.last(),
            Some(Err(ProviderError::StreamTruncated { detail }))
                if detail.contains("completion marker")
        ));
    }

    #[test]
    fn late_system_message_keeps_its_position_as_user_content() {
        let provider = AnthropicProvider::new(
            "anthropic",
            "Anthropic",
            "https://api.anthropic.com/v1",
            None,
        );
        let messages = vec![
            Message::text(Role::System, "be terse"),
            Message::text(Role::User, "hi"),
            Message::text(Role::Assistant, "hello"),
            // A host-injected late system message (e.g. retrieved context).
            Message::text(Role::System, "project context: uses tokio"),
            Message::text(Role::User, "continue"),
        ];
        let body = provider.build_body(&ModelRequest::new("claude", messages));
        // Only the leading system message is hoisted.
        assert_eq!(body["system"], "be terse");
        let turns = body["messages"].as_array().unwrap();
        // user, assistant, then the late system folded into the next user turn
        // at its original position.
        assert_eq!(turns.len(), 3);
        assert_eq!(turns[2]["role"], "user");
        let content = turns[2]["content"].as_str().unwrap();
        assert!(content.starts_with("project context: uses tokio"));
        assert!(content.contains("continue"));
    }

    #[test]
    fn multibyte_character_split_across_network_chunks_survives() {
        let line = "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"日本語\"}}\n".as_bytes();
        let mut decoder = SseDecoder::default();
        let mut out = EventQueue::new();
        // Find the first multi-byte character and split inside it.
        let split = line
            .iter()
            .position(|&b| b >= 0x80)
            .expect("line contains a multi-byte character")
            + 1;
        assert!(std::str::from_utf8(&line[..split]).is_err());
        decoder.push(&line[..split], &mut out);
        decoder.push(&line[split..], &mut out);
        decoder.push(
            "data: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"text\"}}\n".as_bytes(),
            &mut out,
        );
        decoder.push(
            b"data: {\"type\":\"content_block_stop\",\"index\":0}\n",
            &mut out,
        );
        decoder.push(b"data: {\"type\":\"message_stop\"}\n", &mut out);
        decoder.finish(&mut out);
        let text: String = out
            .iter()
            .filter_map(|e| match e {
                Ok(ModelEvent::TextDelta(t)) => Some(t.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(text, "\u{65e5}\u{672c}\u{8a9e}");
        assert!(!text.contains('\u{fffd}'));
    }

    #[test]
    fn think_tag_split_across_text_deltas_is_recognized() {
        let events = collect_sse(&[
            "data: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"text\"}}\n",
            "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"a<thi\"}}\n",
            "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"nk>hidden</think>b\"}}\n",
            "data: {\"type\":\"content_block_stop\",\"index\":0}\n",
            "data: {\"type\":\"message_stop\"}\n",
        ]);
        let text: String = events
            .iter()
            .filter_map(|e| match e {
                Ok(ModelEvent::TextDelta(t)) => Some(t.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(text, "ab");
        assert!(events
            .iter()
            .any(|e| matches!(e, Ok(ModelEvent::ReasoningDelta(r)) if r == "hidden")));
    }

    #[test]
    fn quota_headers_parse_rfc3339_reset_and_retry_after_seconds() {
        let mut headers = reqwest::header::HeaderMap::new();
        headers.insert("retry-after", "30".parse().unwrap());
        headers.insert(
            "anthropic-ratelimit-requests-reset",
            "1970-01-01T00:02:00Z".parse().unwrap(),
        );
        let quota = quota_from_headers(&headers);
        assert_eq!(quota.retry_after, Some(Duration::from_secs(30)));
        assert_eq!(quota.reset_at, Some(120));
        assert_eq!(quota.limit_kind.as_deref(), Some("requests"));
    }

    #[test]
    fn unparseable_quota_headers_degrade_to_absent_metadata() {
        let mut headers = reqwest::header::HeaderMap::new();
        headers.insert("retry-after", "soon".parse().unwrap());
        headers.insert(
            "anthropic-ratelimit-tokens-reset",
            "whenever".parse().unwrap(),
        );
        let quota = quota_from_headers(&headers);
        assert_eq!(quota.retry_after, None);
        assert_eq!(quota.reset_at, None);
    }

    #[test]
    fn image_block_serializes_as_base64_source() {
        let message = Message::new(
            Role::User,
            vec![
                ContentBlock::text("what is this?"),
                ContentBlock::image("image/png", "aGVsbG8="),
            ],
        );
        let blocks = translate_blocks(&message);
        assert_eq!(blocks[0]["type"], "text");
        assert_eq!(blocks[1]["type"], "image");
        assert_eq!(blocks[1]["source"]["type"], "base64");
        assert_eq!(blocks[1]["source"]["media_type"], "image/png");
        assert_eq!(blocks[1]["source"]["data"], "aGVsbG8=");
    }
}
