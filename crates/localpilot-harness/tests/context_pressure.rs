//! The work envelope narrows its ceilings when the context is nearly full. The
//! pressure it reads must be what the provider actually carries: reasoning that
//! is kept for the transcript but never sent back is not part of the prompt.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use localpilot_config::GranularityConfig;
use localpilot_core::{Role, TokenUsage};
use localpilot_harness::{RuntimeEvent, SessionConfig, SessionRuntime, StopReason};
use localpilot_llm::{FakeProvider, ModelEvent, ReasoningReplay};
use localpilot_recovery::{RecoveryBudget, RecoveryEngine};
use localpilot_sandbox::{Interactivity, PermissionEngine, Profile, ScriptedApprover, Workspace};
use localpilot_store::Store;
use localpilot_tools::ToolRegistry;
use std::{path::Path, sync::Arc};
use tokio::sync::broadcast;
use tokio_util::sync::CancellationToken;

/// The effective limit of a 262,144-token window with a 65,536-token reply cap.
const LIMIT: usize = 196_608;
/// 70% of the limit: the line past which the envelope uses its narrow tier.
const NARROW_FROM: usize = LIMIT * 7 / 10;

fn runtime(root: &Path, provider: Arc<FakeProvider>) -> SessionRuntime {
    SessionRuntime::new(
        provider,
        ToolRegistry::with_builtins(),
        PermissionEngine::new(Profile::ReadOnly, Vec::new()),
        Box::new(ScriptedApprover::always()),
        Store::open(root),
        Workspace::new(root).unwrap(),
        RecoveryEngine::new(RecoveryBudget::default()),
        SessionConfig {
            model: "local-model".to_string(),
            interactivity: Interactivity::NonInteractive,
            trusted: true,
            context_token_limit: LIMIT,
            granularity: Some(GranularityConfig::default()),
            ..SessionConfig::default()
        },
        Vec::new(),
    )
}

/// One reply that thinks for about `reasoning_tokens` (by the 4-chars-a-token
/// estimate), answers briefly, and reports `reported_input` prompt tokens.
fn reply(
    reasoning_tokens: usize,
    reported_input: u64,
) -> Vec<Result<ModelEvent, localpilot_llm::ProviderError>> {
    vec![
        Ok(ModelEvent::ReasoningDelta("r".repeat(reasoning_tokens * 4))),
        Ok(ModelEvent::TextDelta("done".to_string())),
        Ok(ModelEvent::Usage(TokenUsage {
            input_tokens: reported_input,
            output_tokens: 10,
            ..TokenUsage::default()
        })),
        Ok(ModelEvent::Done),
    ]
}

async fn one_turn(agent: &mut SessionRuntime) {
    let (tx, mut rx) = broadcast::channel(64);
    let stop = agent
        .run_turn("think, then answer", &tx, &CancellationToken::new())
        .await;
    assert_eq!(stop, StopReason::Done);
    while let Ok(event) = rx.try_recv() {
        if let RuntimeEvent::Warning(text) = event {
            panic!("unexpected warning: {text}");
        }
    }
}

#[tokio::test]
async fn reasoning_the_provider_never_receives_does_not_narrow_the_envelope() {
    // 150k tokens of reasoning, which this provider drops from the request, and
    // a report of 30k prompt tokens: the context is about 15% full.
    let dir = tempfile::tempdir().unwrap();
    let provider = Arc::new(
        FakeProvider::new()
            .replaying_reasoning(ReasoningReplay::SignedOnly)
            .script(reply(150_000, 30_000)),
    );
    let mut agent = runtime(dir.path(), provider);
    one_turn(&mut agent).await;
    let (used, limit) = agent.context_usage();
    assert_eq!(limit, LIMIT);
    assert!(
        used < 40_000,
        "used {used}: the dropped reasoning was counted"
    );
    let profile = agent.work_profile().unwrap();
    assert!(!profile.constrained_context, "{profile:?}");
    assert_eq!(profile.max_new_file_lines, 2_000, "{profile:?}");
    assert_eq!(profile.max_read_lines, 200, "{profile:?}");
}

#[tokio::test]
async fn reasoning_a_provider_does_send_still_counts() {
    // The same reply, but a provider that sends reasoning back: those 150k
    // tokens are part of the next prompt, so the context really is past 70%.
    let dir = tempfile::tempdir().unwrap();
    let provider = Arc::new(
        FakeProvider::new()
            .replaying_reasoning(ReasoningReplay::Always)
            .script(reply(150_000, 30_000)),
    );
    let mut agent = runtime(dir.path(), provider);
    one_turn(&mut agent).await;
    let (used, _) = agent.context_usage();
    assert!(used >= NARROW_FROM, "used {used}");
    assert!(agent.work_profile().unwrap().constrained_context);
}

#[tokio::test]
async fn a_context_the_provider_reports_nearly_full_still_narrows_the_envelope() {
    let dir = tempfile::tempdir().unwrap();
    let provider = Arc::new(
        FakeProvider::new()
            .replaying_reasoning(ReasoningReplay::SignedOnly)
            .script(reply(1_000, 150_000)),
    );
    let mut agent = runtime(dir.path(), provider);
    one_turn(&mut agent).await;
    let (used, _) = agent.context_usage();
    assert!(used >= NARROW_FROM, "used {used}");
    assert!(agent.work_profile().unwrap().constrained_context);
}

#[tokio::test]
async fn before_any_report_the_estimate_is_used() {
    let dir = tempfile::tempdir().unwrap();
    let provider = Arc::new(FakeProvider::new());
    let agent = runtime(dir.path(), provider);
    let (used, limit) = agent.context_usage();
    assert_eq!(limit, LIMIT);
    assert!(used < LIMIT / 10, "a new session is mostly empty: {used}");
    assert!(!agent.work_profile().unwrap().constrained_context);
}

/// Four exchanges whose weight is almost all reasoning, in a context that holds
/// the text many times over but not the reasoning.
async fn compacted_after_long_thinking(replay: ReasoningReplay) -> bool {
    let dir = tempfile::tempdir().unwrap();
    let provider = Arc::new(
        FakeProvider::new()
            .replaying_reasoning(replay)
            .script(reply(80_000, 5_000))
            .script(reply(80_000, 5_000))
            .script(reply(80_000, 5_000))
            .script(reply(80_000, 5_000)),
    );
    let mut agent = runtime(dir.path(), provider.clone());
    // The fourth request carries three earlier replies: 240k by full estimate.
    for _ in 0..4 {
        one_turn(&mut agent).await;
    }
    let last = provider.requests().pop().unwrap();
    // Whether an earlier exchange is gone from the request the model was handed.
    let replies = last
        .messages
        .iter()
        .filter(|message| message.role == Role::Assistant)
        .count();
    replies < 3
}

#[tokio::test]
async fn reasoning_the_provider_never_receives_does_not_compact_history_away() {
    assert!(!compacted_after_long_thinking(ReasoningReplay::SignedOnly).await);
}

#[tokio::test]
async fn reasoning_a_provider_does_send_still_forces_compaction() {
    assert!(compacted_after_long_thinking(ReasoningReplay::Always).await);
}
