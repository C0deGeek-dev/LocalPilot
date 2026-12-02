//! The provider trait, declaration, and capability descriptors.

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use crate::error::ProviderError;
use crate::event::ModelEventStream;
use crate::request::ModelRequest;

/// How a provider is reached.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceType {
    /// A provider's documented official public API.
    OfficialApi,
    /// An endpoint running on the user's own machine or infrastructure.
    LocalServer,
    /// A user-configured endpoint; the user owns authorization and compliance.
    CustomUserEndpoint,
}

/// What credential a provider needs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuthRequirement {
    None,
    ApiKey,
    BearerToken,
}

/// A content-block kind a provider accepts as input.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InputBlockKind {
    Text,
    Reasoning,
    ToolResult,
    /// An inline image attachment (multimodal input).
    Image,
}

/// The tool-call wire shape a provider uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolCallShape {
    /// No tool calling.
    None,
    /// OpenAI-style `tool_calls` with JSON arguments.
    OpenAiToolCalls,
    /// Anthropic-style `tool_use` content blocks with a streamed JSON input.
    AnthropicToolUse,
}

/// The reasoning/thinking shape a provider exposes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReasoningShape {
    /// No reasoning content.
    None,
    /// Reasoning content that must round-trip for tool-use continuity.
    Content,
}

/// Which of a conversation's reasoning blocks a provider sends back with the
/// next request. Reasoning that is kept for the transcript but never sent does
/// not take up the prompt, so a context estimate must not count it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReasoningReplay {
    /// No reasoning block is sent back.
    Never,
    /// Only a block that carries a signature is sent back; the rest is dropped
    /// from the request.
    SignedOnly,
    /// Every reasoning block is sent back.
    Always,
}

/// The capability flags the session runtime branches on. The runtime must select
/// behaviour from these, never from a provider's name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Capabilities {
    /// The provider can run multiple tool calls in one turn.
    pub parallel_tool_calls: bool,
    /// Tool-call JSON arguments stream incrementally.
    pub incremental_tool_json: bool,
    /// Reasoning/thinking content is available.
    pub reasoning: bool,
    /// Usage arrives during streaming (vs only at completion).
    pub usage_during_stream: bool,
    /// Tools can be disabled per request.
    pub per_request_tool_disable: bool,
    /// Quota/rate-limit reset metadata is surfaced.
    pub quota_reset_metadata: bool,
    /// No-tool models need a different prompt path.
    pub needs_no_tool_prompt_path: bool,
    /// The provider can constrain decoding to a JSON schema, so tool-call
    /// arguments are schema-valid by construction (e.g. a local `llama-server`
    /// `json_schema` constraint). Hosted providers leave this off and keep their
    /// native tool-calling.
    pub constrained_decoding: bool,
}

/// A provider's self-description.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderDeclaration {
    pub id: String,
    pub display_name: String,
    pub source_type: SourceType,
    pub supported_input_blocks: Vec<InputBlockKind>,
    pub tool_call_shape: ToolCallShape,
    pub reasoning_shape: ReasoningShape,
    pub capabilities: Capabilities,
    pub max_context_tokens: Option<u64>,
    /// The output-token cap this provider will place on the wire (the request's
    /// `max_tokens`, including an adapter's own default). The session budget
    /// reserves this from the context window so a full history plus the response
    /// still fits. `None` when the provider does not model an output cap.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_output_tokens: Option<u64>,
    pub auth: AuthRequirement,
    pub rate_limit_behavior: Option<String>,
}

/// A model provider. Object-safe: the streaming method returns a boxed stream so
/// providers can be held as `Box<dyn ModelProvider>`.
#[async_trait]
pub trait ModelProvider: Send + Sync {
    /// The provider's static declaration.
    fn declaration(&self) -> &ProviderDeclaration;

    /// Start a streaming completion.
    ///
    /// # Errors
    /// Returns a [`ProviderError`] if the request cannot be started; per-event
    /// failures surface as `Err` items within the returned stream.
    async fn stream(&self, request: ModelRequest) -> Result<ModelEventStream, ProviderError>;

    /// Whether this provider's server has refused an output constraint
    /// (`ModelRequest::tool_constraint`) and it now sends requests without one.
    ///
    /// A provider that falls back silently would otherwise hand a caller an
    /// unconstrained reply it believes was constrained. Read it before and after
    /// a constrained request: a change means the reply is definitely
    /// unconstrained. `false` for a provider that never drops a constraint —
    /// which says nothing about whether the server honoured one, so a caller
    /// validates every reply either way.
    fn constraint_refused(&self) -> bool {
        false
    }

    /// Which of the conversation's reasoning blocks the next request carries.
    /// The default, [`ReasoningReplay::Always`], counts them all: a provider
    /// that drops some must say so, or its context use is overestimated.
    fn replays_reasoning(&self) -> ReasoningReplay {
        ReasoningReplay::Always
    }
}
