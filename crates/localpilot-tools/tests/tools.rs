//! Tool registry, permission, and builtin-tool behaviour tests.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use async_trait::async_trait;
use localpilot_core::{ToolCall, ToolResult, ToolUseId};
use localpilot_sandbox::{
    Effect, Interactivity, PermissionEngine, Profile, ScriptedApprover, Workspace,
};
use localpilot_tools::{
    Confirmation, Reversibility, Tool, ToolContext, ToolContract, ToolError, ToolOutput,
    ToolRegistry,
};
use serde_json::json;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn workspace_with(files: &[(&str, &str)]) -> (tempfile::TempDir, Workspace) {
    let dir = tempfile::tempdir().unwrap();
    for (rel, contents) in files {
        let path = dir.path().join(rel);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        std::fs::write(path, contents).unwrap();
    }
    let ws = Workspace::new(dir.path()).unwrap();
    (dir, ws)
}

fn ctx(ws: &Workspace, interactivity: Interactivity, trusted: bool) -> ToolContext<'_> {
    ToolContext {
        workspace: ws,
        interactivity,
        trusted,
        retention: None,
        processes: None,
        agents: None,
        prompter: None,
        peers: None,
        web: None,
    }
}

async fn dispatch(
    registry: &ToolRegistry,
    name: &str,
    input: serde_json::Value,
    ctx: &ToolContext<'_>,
    engine: &PermissionEngine,
    approver: &ScriptedApprover,
) -> ToolResult {
    let call = ToolCall::new(ToolUseId::from("c1"), name, input);
    registry.dispatch(&call, ctx, engine, approver).await
}

fn default_engine() -> PermissionEngine {
    PermissionEngine::new(Profile::Default, Vec::new())
}

fn bypass_engine() -> PermissionEngine {
    PermissionEngine::new(Profile::Bypass, Vec::new())
}

#[tokio::test]
async fn implicit_pages_preserve_complete_lines_and_actual_read_ranges() {
    let cases = [
        ("a\nb\nc\n", 2, 64, "a\nb", Some((1, 2)), Some((3, 4))),
        ("a\r\n💡\r\nb\r\n", 2, 6, "a", Some((1, 1)), Some((2, 3))),
        ("a\nb\n", 2, 4, "a\nb\n", None, None),
    ];
    for (content, lines, bytes, expected, range, next) in cases {
        let (_dir, ws) = workspace_with(&[("page.txt", content)]);
        let mut registry = ToolRegistry::with_builtins();
        registry.set_file_read_limits(lines, bytes);
        let call = ToolCall::new(
            ToolUseId::from("page"),
            "read_file",
            json!({"path":"page.txt"}),
        );
        let result = registry
            .dispatch_detailed(
                &call,
                &ctx(&ws, Interactivity::NonInteractive, true),
                &bypass_engine(),
                &ScriptedApprover::always(),
            )
            .await;
        assert!(!result.result.is_error(), "{}", result.result.output);
        assert_eq!(result.touches.len(), 1);
        assert_eq!(result.touches[0].lines.map(|r| (r.start, r.end)), range);
        let output = result.result.output.split_once("output:\n").unwrap().1;
        match next {
            Some((start, end)) => {
                assert_eq!(output.split_once("\n\n[bounded read]").unwrap().0, expected);
                let call: serde_json::Value = serde_json::from_str(
                    result.result.output.split_once("Retry with: ").unwrap().1,
                )
                .unwrap();
                assert_eq!(
                    call,
                    json!({"name":"read_file","arguments":{"path":"page.txt","start_line":start,"end_line":end}})
                );
            }
            None => assert_eq!(output, expected),
        }
    }
}

#[tokio::test]
async fn implicit_page_does_not_decode_unseen_trailing_bytes() {
    let (dir, ws) = workspace_with(&[]);
    let mut bytes = b"a\nb\n".to_vec();
    bytes.extend([0xff; 100]);
    std::fs::write(dir.path().join("page.txt"), bytes).unwrap();
    let mut registry = ToolRegistry::with_builtins();
    registry.set_file_read_limits(80, 4);
    let result = dispatch(
        &registry,
        "read_file",
        json!({"path":"page.txt"}),
        &ctx(&ws, Interactivity::NonInteractive, true),
        &bypass_engine(),
        &ScriptedApprover::always(),
    )
    .await;
    assert!(!result.is_error(), "{}", result.output);
    assert!(result
        .output
        .contains("output:\na\nb\n\n[bounded read] Returned lines 1–2"));
    assert!(result.output.contains("\"start_line\":3"));
}

#[tokio::test]
async fn implicit_page_past_eof_does_not_claim_an_unseen_range() {
    let (_dir, ws) = workspace_with(&[("page.txt", "a\nb\n")]);
    let mut registry = ToolRegistry::with_builtins();
    registry.set_file_read_limits(2, 64);
    let call = ToolCall::new(
        ToolUseId::from("page"),
        "read_file",
        json!({"path":"page.txt","start_line":3}),
    );
    let result = registry
        .dispatch_detailed(
            &call,
            &ctx(&ws, Interactivity::NonInteractive, true),
            &bypass_engine(),
            &ScriptedApprover::always(),
        )
        .await;
    assert!(!result.result.is_error());
    assert!(result
        .result
        .output
        .split_once("output:\n")
        .unwrap()
        .1
        .starts_with("[end of file] Line 3 is past the end: the file has 2 lines"));
    assert!(result.touches.is_empty());
}

/// A page deep in a file larger than the byte budget: the read starts at the
/// requested line, it does not page inside the first `max_bytes` of the file.
#[tokio::test]
async fn a_bounded_page_far_into_a_large_file_is_served_from_its_line() {
    let content: String = (1..=700)
        .map(|n| {
            format!(
                "line {n}
"
            )
        })
        .collect();
    assert!(
        content.len() > 4096,
        "the file is larger than the byte budget"
    );
    let (_dir, ws) = workspace_with(&[("big.txt", content.as_str())]);
    let mut registry = ToolRegistry::with_builtins();
    registry.set_work_limits(80, 4096);
    for input in [
        json!({"path":"big.txt","start_line":470}),
        json!({"path":"big.txt","start_line":470,"end_line":549}),
    ] {
        let result = dispatch(
            &registry,
            "read_file",
            input.clone(),
            &ctx(&ws, Interactivity::NonInteractive, true),
            &bypass_engine(),
            &ScriptedApprover::always(),
        )
        .await;
        assert!(!result.is_error(), "{input}: {}", result.output);
        assert!(
            result.output.contains("line 470"),
            "{input}: {}",
            result.output
        );
        assert!(
            result.output.contains("line 549"),
            "{input}: {}",
            result.output
        );
        assert!(
            !result.output.contains(
                "line 550
"
            ),
            "{input}: {}",
            result.output
        );
        assert!(!result.output.contains("line 469"), "{input}");
    }
    // The implicit page says where the next one starts.
    let implicit = dispatch(
        &registry,
        "read_file",
        json!({"path":"big.txt","start_line":470}),
        &ctx(&ws, Interactivity::NonInteractive, true),
        &bypass_engine(),
        &ScriptedApprover::always(),
    )
    .await;
    assert!(
        implicit
            .output
            .contains("[bounded read] Returned lines 470–549"),
        "{}",
        implicit.output
    );
    assert!(
        implicit.output.contains("\"start_line\":550"),
        "{}",
        implicit.output
    );
}

/// An explicit page wider than the read limit is served as far as the limit
/// reaches, with the continuation, instead of being refused.
#[tokio::test]
async fn an_explicit_page_wider_than_the_limit_is_clamped_not_refused() {
    let content: String = (1..=400)
        .map(|n| {
            format!(
                "line {n}
"
            )
        })
        .collect();
    let (_dir, ws) = workspace_with(&[("big.txt", content.as_str())]);
    let mut registry = ToolRegistry::with_builtins();
    registry.set_work_limits(80, 12 * 1024);
    let result = dispatch(
        &registry,
        "read_file",
        json!({"path":"big.txt","start_line":1,"end_line":400}),
        &ctx(&ws, Interactivity::NonInteractive, true),
        &bypass_engine(),
        &ScriptedApprover::always(),
    )
    .await;
    assert!(!result.is_error(), "{}", result.output);
    assert!(result.output.contains("line 80"), "{}", result.output);
    assert!(
        !result.output.contains(
            "line 81
"
        ),
        "{}",
        result.output
    );
    assert!(
        result.output.contains("[bounded read] Returned lines 1–80"),
        "{}",
        result.output
    );
    assert!(
        result.output.contains("\"start_line\":81"),
        "{}",
        result.output
    );
}

/// A single line longer than the byte budget is served cut, with a note, so
/// the read still makes progress.
#[tokio::test]
async fn a_line_longer_than_the_byte_budget_is_served_cut() {
    let long = "x".repeat(10_000);
    let content = format!(
        "first
{long}
last
"
    );
    let (_dir, ws) = workspace_with(&[("wide.txt", content.as_str())]);
    let mut registry = ToolRegistry::with_builtins();
    registry.set_work_limits(80, 1024);
    let result = dispatch(
        &registry,
        "read_file",
        json!({"path":"wide.txt","start_line":2}),
        &ctx(&ws, Interactivity::NonInteractive, true),
        &bypass_engine(),
        &ScriptedApprover::always(),
    )
    .await;
    assert!(!result.is_error(), "{}", result.output);
    assert!(result.output.contains("xxxx"), "{}", result.output);
    assert!(result.output.contains("line cut"), "{}", result.output);
    assert!(
        result.output.contains("\"start_line\":3"),
        "{}",
        result.output
    );
}

fn init_git_repo(dir: &std::path::Path) {
    std::process::Command::new("git")
        .args(["init"])
        .current_dir(dir)
        .output()
        .unwrap();
    std::process::Command::new("git")
        .args(["config", "user.email", "test@example.invalid"])
        .current_dir(dir)
        .output()
        .unwrap();
    std::process::Command::new("git")
        .args(["config", "user.name", "Test"])
        .current_dir(dir)
        .output()
        .unwrap();
}

#[tokio::test]
async fn directory_search_keeps_protected_descendants_behind_the_read_gate() {
    let (_dir, ws) = workspace_with(&[
        ("secrets.json", "private_probe_marker\n"),
        ("config/secrets.yaml", "nested_private_probe_marker\n"),
        ("public.txt", "public_probe_marker\n"),
    ]);
    let registry = ToolRegistry::with_builtins();
    let engine = PermissionEngine::new(Profile::ReadOnly, Vec::new());
    let context = ctx(&ws, Interactivity::NonInteractive, true);
    let direct = dispatch(
        &registry,
        "read_file",
        json!({"path":"secrets.json"}),
        &context,
        &engine,
        &ScriptedApprover::new(vec![false]),
    )
    .await;
    assert!(direct.is_error());
    let search = dispatch(
        &registry,
        "search_text",
        json!({"query":"probe_marker","path":"."}),
        &context,
        &engine,
        &ScriptedApprover::new(vec![false]),
    )
    .await;
    assert!(!search.is_error());
    assert!(search.output.contains("public_probe_marker"));
    assert!(!search.output.contains("private_probe_marker"));
    let explicit = dispatch(
        &registry,
        "search_text",
        json!({"query":"private_probe_marker","path":"secrets.json"}),
        &context,
        &bypass_engine(),
        &ScriptedApprover::always(),
    )
    .await;
    assert!(!explicit.is_error());
    assert!(explicit.output.contains("private_probe_marker"));
}

#[tokio::test]
async fn patch_rejects_duplicate_normalized_destinations_without_writing() {
    let original = "alpha=1\nbeta=1\n";
    let (dir, ws) = workspace_with(&[("data.txt", original)]);
    std::fs::create_dir(dir.path().join("sub")).unwrap();
    let registry = ToolRegistry::with_builtins();
    let result = dispatch(&registry, "apply_patch", json!({"operations":[
        {"action":"update","path":"data.txt","hunks":[{"old_text":"alpha=1","new_text":"alpha=2"}]},
        {"action":"update","path":"sub/../data.txt","hunks":[{"old_text":"beta=1","new_text":"beta=2"}]}
    ]}), &ctx(&ws, Interactivity::NonInteractive, true), &bypass_engine(), &ScriptedApprover::always()).await;
    assert!(result.is_error(), "{}", result.output);
    assert!(result.output.contains("duplicate"), "{}", result.output);
    assert_eq!(
        std::fs::read_to_string(dir.path().join("data.txt")).unwrap(),
        original
    );
}

#[cfg(any(windows, target_os = "macos"))]
#[tokio::test]
async fn patch_rejects_case_aliases_of_absent_destinations_before_creation() {
    let (dir, ws) = workspace_with(&[]);
    let registry = ToolRegistry::with_builtins();
    let result = dispatch(
        &registry,
        "apply_patch",
        json!({"operations":[
            {"action":"create","path":"New.txt","content":"first"},
            {"action":"create","path":"new.txt","content":"second"}
        ]}),
        &ctx(&ws, Interactivity::NonInteractive, true),
        &bypass_engine(),
        &ScriptedApprover::always(),
    )
    .await;
    assert!(result.is_error(), "{}", result.output);
    assert!(!dir.path().join("New.txt").exists());
    assert!(!dir.path().join("new.txt").exists());
}

#[cfg(windows)]
#[tokio::test]
async fn patch_reports_completed_touches_when_a_later_commit_fails() {
    use std::os::windows::fs::OpenOptionsExt;
    let (dir, ws) = workspace_with(&[("locked.txt", "keep\n")]);
    // Permit inspection, but keep deletion locked until the call returns.
    let _held = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(1)
        .open(dir.path().join("locked.txt"))
        .unwrap();
    let registry = ToolRegistry::with_builtins();
    let call = ToolCall::new(
        ToolUseId::from("patch"),
        "apply_patch",
        json!({"operations":[
            {"action":"create","path":"created.txt","content":"completed\n"},
            {"action":"delete","path":"locked.txt"}
        ]}),
    );
    let result = registry
        .dispatch_detailed(
            &call,
            &ctx(&ws, Interactivity::NonInteractive, true),
            &bypass_engine(),
            &ScriptedApprover::always(),
        )
        .await;
    assert!(result.result.is_error());
    assert!(result.mutation_may_have_run);
    assert_eq!(
        std::fs::read_to_string(dir.path().join("created.txt")).unwrap(),
        "completed\n"
    );
    assert_eq!(
        std::fs::read_to_string(dir.path().join("locked.txt")).unwrap(),
        "keep\n"
    );
    assert_eq!(result.touches.len(), 1);
    assert_eq!(
        result.result.outcome,
        localpilot_core::ToolOutcome::ReportedFailure
    );
    assert!(result.result.output.contains("create created.txt"));
    assert!(result.result.output.contains("locked.txt"));
}

#[cfg(windows)]
#[tokio::test]
async fn canonical_secret_target_cannot_be_read_through_an_ordinary_junction() {
    let (dir, ws) = workspace_with(&[(".ssh/config", "private_alias_marker\n")]);
    let result = std::process::Command::new("cmd")
        .args(["/c", "mklink", "/J"])
        .arg(dir.path().join("ordinary"))
        .arg(dir.path().join(".ssh"))
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let registry = ToolRegistry::with_builtins();
    let result = dispatch(
        &registry,
        "read_file",
        json!({"path":"ordinary/config"}),
        &ctx(&ws, Interactivity::NonInteractive, true),
        &PermissionEngine::new(Profile::ReadOnly, Vec::new()),
        &ScriptedApprover::new(vec![false]),
    )
    .await;
    assert!(result.is_error());
    assert!(!result.output.contains("private_alias_marker"));
    let effects = localpilot_tools::WriteFile
        .effects(
            &json!({"path":"ordinary/config","content":"new"}),
            &ctx(&ws, Interactivity::NonInteractive, true),
        )
        .unwrap();
    assert!(matches!(
        effects.as_slice(),
        [Effect::WritePath {
            secret_like: true,
            ..
        }]
    ));
}

#[tokio::test]
async fn unknown_tool_returns_an_error_result_not_a_panic() {
    let (_dir, ws) = workspace_with(&[]);
    let registry = ToolRegistry::with_builtins();
    let result = dispatch(
        &registry,
        "no_such_tool",
        json!({}),
        &ctx(&ws, Interactivity::Interactive, true),
        &default_engine(),
        &ScriptedApprover::always(),
    )
    .await;
    assert!(result.is_error());
    assert!(result.output.contains("unknown tool"));
}

#[test]
fn every_builtin_generates_a_schema() {
    let registry = ToolRegistry::with_builtins();
    assert_eq!(registry.names().len(), 26);
    for (name, schema) in registry.schemas() {
        assert!(schema.is_object(), "{name} produced a non-object schema");
    }
}

#[test]
fn tool_schemas_are_stable() {
    let registry = ToolRegistry::with_builtins();
    let schemas = registry.schemas();
    insta::assert_snapshot!(serde_json::to_string_pretty(&schemas).unwrap());
}

#[tokio::test]
async fn read_file_inside_workspace_is_allowed_and_outside_is_denied() {
    let (_dir, ws) = workspace_with(&[("src/lib.rs", "fn main() {}\n")]);
    let registry = ToolRegistry::with_builtins();
    let c = ctx(&ws, Interactivity::NonInteractive, true);

    let inside = dispatch(
        &registry,
        "read_file",
        json!({ "path": "src/lib.rs" }),
        &c,
        &default_engine(),
        &ScriptedApprover::always(),
    )
    .await;
    assert!(!inside.is_error());
    assert!(inside.output.contains("status: success"));
    assert!(inside.output.contains("fn main"));

    let outside_dir = tempfile::tempdir().unwrap();
    let outside_file = outside_dir.path().join("secret.txt");
    std::fs::write(&outside_file, "x").unwrap();
    let outside = dispatch(
        &registry,
        "read_file",
        json!({ "path": outside_file.to_str().unwrap() }),
        &c,
        &default_engine(),
        &ScriptedApprover::always(),
    )
    .await;
    assert!(outside.is_error());
    assert!(outside.output.contains("status: error"));
    assert!(outside.output.contains("permission denied"));
}

#[tokio::test]
async fn read_image_delivers_pixels_without_putting_base64_in_text() {
    let (dir, ws) = workspace_with(&[]);
    let png = [0x89, b'P', b'N', b'G', 13, 10, 26, 10, 1, 2, 3];
    std::fs::write(dir.path().join("reference.png"), png).unwrap();
    let registry = ToolRegistry::with_builtins();
    let c = ctx(&ws, Interactivity::NonInteractive, true);
    let result = dispatch(
        &registry,
        "read_image",
        json!({"path": "reference.png"}),
        &c,
        &default_engine(),
        &ScriptedApprover::new(Vec::new()),
    )
    .await;
    assert!(!result.is_error(), "{}", result.output);
    let image = result.image.expect("image payload");
    assert_eq!(image.media_type, "image/png");
    assert!(!result.output.contains(&image.data));
    assert_eq!(
        base64::Engine::decode(&base64::engine::general_purpose::STANDARD, image.data).unwrap(),
        png
    );

    // A later call reads the current bytes, rather than caching the first view.
    let jpeg = [0xff, 0xd8, 0xff, 1, 2, 3];
    std::fs::write(dir.path().join("reference.png"), jpeg).unwrap();
    let updated = dispatch(
        &registry,
        "read_image",
        json!({"path": "reference.png"}),
        &c,
        &default_engine(),
        &ScriptedApprover::new(Vec::new()),
    )
    .await;
    assert_eq!(updated.image.unwrap().media_type, "image/jpeg");
}

#[tokio::test]
async fn read_image_respects_permissions_and_reports_invalid_input() {
    let (_dir, mut ws) = workspace_with(&[]);
    let outside = tempfile::tempdir().unwrap();
    let image = outside.path().join("reference.png");
    std::fs::write(&image, [0x89, b'P', b'N', b'G', 13, 10, 26, 10]).unwrap();
    let registry = ToolRegistry::with_builtins();
    let engine = default_engine();
    let denied = dispatch(
        &registry,
        "read_image",
        json!({"path": image}),
        &ctx(&ws, Interactivity::NonInteractive, true),
        &engine,
        &ScriptedApprover::new(Vec::new()),
    )
    .await;
    assert!(denied.is_error());
    assert!(denied.image.is_none());

    ws.add_read_root(outside.path()).unwrap();
    let granted = dispatch(
        &registry,
        "read_image",
        json!({"path": image}),
        &ctx(&ws, Interactivity::NonInteractive, true),
        &engine,
        &ScriptedApprover::new(Vec::new()),
    )
    .await;
    assert!(granted.image.is_some(), "{}", granted.output);

    let malformed = dispatch(
        &registry,
        "read_image",
        json!({"unexpected": "reference.png"}),
        &ctx(&ws, Interactivity::NonInteractive, true),
        &engine,
        &ScriptedApprover::new(Vec::new()),
    )
    .await;
    assert!(malformed.is_error());
    assert!(malformed.image.is_none());

    // A credential-shaped path keeps its separate read gate, even inside the
    // workspace and regardless of the bytes it contains.
    let secret = ws.root().join("private.pem");
    std::fs::write(&secret, [0x89, b'P', b'N', b'G', 13, 10, 26, 10]).unwrap();
    let protected = dispatch(
        &registry,
        "read_image",
        json!({"path": "private.pem"}),
        &ctx(&ws, Interactivity::NonInteractive, true),
        &engine,
        &ScriptedApprover::new(Vec::new()),
    )
    .await;
    assert!(protected.is_error(), "{}", protected.output);
    assert!(protected.image.is_none());
}

#[tokio::test]
async fn read_image_rejects_non_images_and_large_files() {
    let (dir, ws) = workspace_with(&[("fake.png", "this is text")]);
    std::fs::write(dir.path().join("large.png"), vec![0; 4 * 1024 * 1024]).unwrap();
    let registry = ToolRegistry::with_builtins();
    for (path, reason) in [
        ("fake.png", "unsupported image content"),
        ("large.png", "exceeds the 5 MiB encoded limit"),
        ("missing.png", "missing.png"),
    ] {
        let result = dispatch(
            &registry,
            "read_image",
            json!({"path": path}),
            &ctx(&ws, Interactivity::NonInteractive, true),
            &default_engine(),
            &ScriptedApprover::new(Vec::new()),
        )
        .await;
        assert!(result.is_error(), "{path}");
        assert!(result.output.contains(reason), "{}", result.output);
        assert!(result.image.is_none());
    }
}

#[tokio::test]
async fn out_of_workspace_read_is_grantable_interactively_and_denial_is_actionable() {
    let (_dir, ws) = workspace_with(&[]);
    let registry = ToolRegistry::with_builtins();
    let c = ctx(&ws, Interactivity::Interactive, true);

    let outside_dir = tempfile::tempdir().unwrap();
    std::fs::write(outside_dir.path().join("notes.md"), "outside note").unwrap();

    // An interactive approval grants the read: the sandbox resolves the path
    // without enforcing containment once the engine and user said yes.
    let approved = dispatch(
        &registry,
        "list_files",
        json!({ "path": outside_dir.path().to_str().unwrap() }),
        &c,
        &default_engine(),
        &ScriptedApprover::new(vec![true]),
    )
    .await;
    assert!(!approved.is_error(), "{}", approved.output);
    assert!(approved.output.contains("notes.md"));

    // Model guidance reports the boundary and a usable alternative; only the
    // host projection tells the user how to grant access.
    let refused = dispatch(
        &registry,
        "list_files",
        json!({ "path": outside_dir.path().to_str().unwrap() }),
        &c,
        &default_engine(),
        &ScriptedApprover::new(vec![false]),
    )
    .await;
    assert!(refused.is_error());
    assert!(refused.output.contains("permission denied"));
    assert!(refused.output.contains("outside the workspace"));
    assert!(refused.output.contains("This call was not executed"));
    assert!(!refused.output.contains("extra_read_roots"));
    assert!(!refused.output.contains("--permission unrestricted"));
}

#[tokio::test]
async fn opaque_denials_separate_model_alternatives_from_user_grant_guidance() {
    let (dir, ws) = workspace_with(&[]);
    let registry = ToolRegistry::with_builtins();
    let call = ToolCall::new(
        ToolUseId::from("denied"),
        "run_shell",
        json!({"command":"python -c \"open('should-not-exist', 'w').write('bad')\""}),
    );
    let context = ctx(&ws, Interactivity::NonInteractive, true);
    let engine = bypass_engine();
    let approver = ScriptedApprover::always();
    let dispatch = registry
        .dispatch_detailed(&call, &context, &engine, &approver)
        .await;
    assert!(dispatch.result.is_error());
    assert!(!dispatch.mutation_may_have_run);
    assert!(dispatch.touches.is_empty());
    assert!(!dir.path().join("should-not-exist").exists());
    assert!(dispatch
        .result
        .output
        .contains("file targets cannot be inspected"));
    assert!(dispatch.result.output.contains("Use permitted file tools"));
    assert!(dispatch.result.output.contains("report any verification"));
    assert!(!dispatch.result.output.contains("Approve it interactively"));
    let denial = dispatch.permission_denial.unwrap();
    assert!(denial.human_guidance.contains("Approve it interactively"));
    assert!(denial.human_guidance.contains("permissions.allow_commands"));
    let user = registry
        .dispatch_user_shell_detailed(&call, &context, &engine, &approver)
        .await;
    assert!(user.result.output.contains("Approve it interactively"));
}

#[tokio::test]
async fn extra_read_root_grants_headless_reads_but_never_writes() {
    let (_dir, mut ws) = workspace_with(&[]);
    let outside_dir = tempfile::tempdir().unwrap();
    let outside_file = outside_dir.path().join("granted.txt");
    std::fs::write(&outside_file, "granted contents").unwrap();
    ws.add_read_root(outside_dir.path()).unwrap();

    let registry = ToolRegistry::with_builtins();
    // Non-interactive: the standing grant must work with no prompt available.
    let c = ctx(&ws, Interactivity::NonInteractive, true);

    let read = dispatch(
        &registry,
        "read_file",
        json!({ "path": outside_file.to_str().unwrap() }),
        &c,
        &default_engine(),
        &ScriptedApprover::new(Vec::new()),
    )
    .await;
    assert!(!read.is_error(), "{}", read.output);
    assert!(read.output.contains("granted contents"));

    // The grant is read-only: a write under the same root keeps the boundary.
    let escape = outside_dir.path().join("escape.txt");
    let write = dispatch(
        &registry,
        "write_file",
        json!({ "path": escape.to_str().unwrap(), "content": "x" }),
        &c,
        &default_engine(),
        &ScriptedApprover::new(Vec::new()),
    )
    .await;
    assert!(write.is_error());
    assert!(!escape.exists());
}

#[tokio::test]
async fn bypass_asks_for_an_out_of_workspace_read_instead_of_hard_denying() {
    // Bypass keeps the workspace boundary, but as a prompt, never a dead end —
    // the most permissive prompting profile must not be weaker than `default`.
    let (_dir, ws) = workspace_with(&[]);
    let registry = ToolRegistry::with_builtins();
    let c = ctx(&ws, Interactivity::Interactive, true);

    let outside_dir = tempfile::tempdir().unwrap();
    std::fs::write(outside_dir.path().join("notes.md"), "x").unwrap();

    let approved = dispatch(
        &registry,
        "list_files",
        json!({ "path": outside_dir.path().to_str().unwrap() }),
        &c,
        &bypass_engine(),
        &ScriptedApprover::new(vec![true]),
    )
    .await;
    assert!(!approved.is_error(), "{}", approved.output);
    assert!(approved.output.contains("notes.md"));
}

#[tokio::test]
async fn unrestricted_allows_out_of_workspace_reads_and_writes_without_prompting() {
    let (_dir, ws) = workspace_with(&[]);
    let registry = ToolRegistry::with_builtins();
    // Headless and never consulted: the approver would deny if asked.
    let c = ctx(&ws, Interactivity::NonInteractive, true);
    let engine = PermissionEngine::new(Profile::Unrestricted, Vec::new());

    let outside_dir = tempfile::tempdir().unwrap();
    std::fs::write(outside_dir.path().join("notes.md"), "outside note").unwrap();

    let read = dispatch(
        &registry,
        "read_file",
        json!({ "path": outside_dir.path().join("notes.md").to_str().unwrap() }),
        &c,
        &engine,
        &ScriptedApprover::new(Vec::new()),
    )
    .await;
    assert!(!read.is_error(), "{}", read.output);
    assert!(read.output.contains("outside note"));

    let target = outside_dir.path().join("written.txt");
    let write = dispatch(
        &registry,
        "write_file",
        json!({ "path": target.to_str().unwrap(), "content": "x" }),
        &c,
        &engine,
        &ScriptedApprover::new(Vec::new()),
    )
    .await;
    assert!(!write.is_error(), "{}", write.output);
    assert!(target.exists());
}

#[tokio::test]
async fn read_file_returns_a_placeholder_for_binary_content() {
    let (_dir, ws) = workspace_with(&[]);
    // GLB-style header: ASCII magic followed by raw NUL/control bytes — the
    // shape that previously leaked control characters into the model context.
    std::fs::write(
        ws.root().join("race.glb"),
        b"glTF\x02\x00\x00\x00\x10\x00\x00\x00rest",
    )
    .unwrap();
    let registry = ToolRegistry::with_builtins();
    let c = ctx(&ws, Interactivity::NonInteractive, true);
    let result = dispatch(
        &registry,
        "read_file",
        json!({ "path": "race.glb" }),
        &c,
        &default_engine(),
        &ScriptedApprover::always(),
    )
    .await;
    assert!(!result.is_error());
    assert!(result.output.contains("binary data"));
    // Raw NUL must never reach the model-visible output.
    assert!(!result.output.contains('\u{00}'));
}

#[tokio::test]
async fn write_file_in_workspace_and_denied_outside() {
    let (dir, ws) = workspace_with(&[]);
    let registry = ToolRegistry::with_builtins();
    let c = ctx(&ws, Interactivity::NonInteractive, true);

    let ok = dispatch(
        &registry,
        "write_file",
        json!({ "path": "out.txt", "content": "hello" }),
        &c,
        &default_engine(),
        &ScriptedApprover::always(),
    )
    .await;
    assert!(!ok.is_error(), "{}", ok.output);
    assert_eq!(
        std::fs::read_to_string(dir.path().join("out.txt")).unwrap(),
        "hello"
    );

    let outside_dir = tempfile::tempdir().unwrap();
    let outside_path = outside_dir.path().join("escape.txt");
    let outside = dispatch(
        &registry,
        "write_file",
        json!({ "path": outside_path.to_str().unwrap(), "content": "x" }),
        &c,
        &default_engine(),
        &ScriptedApprover::always(),
    )
    .await;
    assert!(outside.is_error());
    assert!(!outside_path.exists());
}

#[tokio::test]
async fn writing_a_file_never_touches_a_neighbour_named_like_its_temp() {
    // The edit tools once staged every write in a fixed `<file>.tmp`, which
    // overwrote and then deleted a real file of that name.
    let (dir, ws) = workspace_with(&[("report.txt.tmp", "the user's own file")]);
    let registry = ToolRegistry::with_builtins();
    let c = ctx(&ws, Interactivity::NonInteractive, true);
    for body in ["first", "second"] {
        let out = dispatch(
            &registry,
            "write_file",
            json!({ "path": "report.txt", "content": body, "overwrite": true }),
            &c,
            &default_engine(),
            &ScriptedApprover::always(),
        )
        .await;
        assert!(!out.is_error(), "{}", out.output);
    }
    assert_eq!(
        std::fs::read_to_string(dir.path().join("report.txt.tmp")).unwrap(),
        "the user's own file"
    );
    assert_eq!(
        std::fs::read_to_string(dir.path().join("report.txt")).unwrap(),
        "second"
    );
}

#[tokio::test]
async fn write_file_refuses_an_oversized_payload_and_steers_to_split() {
    let (dir, ws) = workspace_with(&[]);
    let registry = ToolRegistry::with_builtins();
    let c = ctx(&ws, Interactivity::NonInteractive, true);

    let huge = "a".repeat(64 * 1024 + 1);
    let res = dispatch(
        &registry,
        "write_file",
        json!({ "path": "big.txt", "content": huge }),
        &c,
        &default_engine(),
        &ScriptedApprover::always(),
    )
    .await;
    assert!(res.is_error(), "an oversized write must be refused");
    assert!(
        res.output.contains("modular") && res.output.contains("append_file"),
        "the refusal steers to split: {}",
        res.output
    );
    assert!(
        !dir.path().join("big.txt").exists(),
        "nothing is written when the guard trips"
    );

    // A normal-sized write is unaffected.
    let ok = dispatch(
        &registry,
        "write_file",
        json!({ "path": "small.txt", "content": "hello" }),
        &c,
        &default_engine(),
        &ScriptedApprover::always(),
    )
    .await;
    assert!(!ok.is_error(), "{}", ok.output);
}

#[tokio::test]
async fn untrusted_overwrite_prompts_for_approval() {
    let (_dir, ws) = workspace_with(&[("f.txt", "old")]);
    let registry = ToolRegistry::with_builtins();
    // Untrusted workspace, interactive: a write asks; a denying approver blocks it.
    let denied = dispatch(
        &registry,
        "write_file",
        json!({ "path": "f.txt", "content": "new" }),
        &ctx(&ws, Interactivity::Interactive, false),
        &default_engine(),
        &ScriptedApprover::new(vec![false]),
    )
    .await;
    assert!(denied.is_error());
    assert!(denied.output.contains("permission denied"));
}

#[tokio::test]
async fn edit_file_exact_match_and_rejects_ambiguous() {
    let (dir, ws) = workspace_with(&[("u.txt", "alpha once"), ("d.txt", "dup dup")]);
    let registry = ToolRegistry::with_builtins();
    let c = ctx(&ws, Interactivity::NonInteractive, true);

    let ok = dispatch(
        &registry,
        "edit_file",
        json!({ "path": "u.txt", "old_text": "alpha", "new_text": "beta" }),
        &c,
        &default_engine(),
        &ScriptedApprover::always(),
    )
    .await;
    assert!(!ok.is_error(), "{}", ok.output);
    assert_eq!(
        std::fs::read_to_string(dir.path().join("u.txt")).unwrap(),
        "beta once"
    );

    let ambiguous = dispatch(
        &registry,
        "edit_file",
        json!({ "path": "d.txt", "old_text": "dup", "new_text": "x" }),
        &c,
        &default_engine(),
        &ScriptedApprover::always(),
    )
    .await;
    assert!(ambiguous.is_error());
    assert!(ambiguous.output.contains("ambiguous"));
}

#[tokio::test]
async fn edit_file_matches_lf_old_text_against_a_crlf_file() {
    // The model emits multi-line `old_text` with `\n`, but the file on disk is
    // CRLF. The edit must still land (not fail "old_text was not found" and push
    // the model to rewrite the whole file), and the CRLF style must be preserved.
    let (dir, ws) = workspace_with(&[("win.txt", "line one\r\nline two\r\nline three\r\n")]);
    let registry = ToolRegistry::with_builtins();
    let c = ctx(&ws, Interactivity::NonInteractive, true);

    let res = dispatch(
        &registry,
        "edit_file",
        json!({
            "path": "win.txt",
            "old_text": "line one\nline two\n",
            "new_text": "line one\nLINE TWO\n"
        }),
        &c,
        &default_engine(),
        &ScriptedApprover::always(),
    )
    .await;
    assert!(!res.is_error(), "{}", res.output);
    assert_eq!(
        std::fs::read_to_string(dir.path().join("win.txt")).unwrap(),
        "line one\r\nLINE TWO\r\nline three\r\n"
    );
}

#[tokio::test]
async fn edit_file_applies_an_indentation_drifted_unique_block() {
    // The model's `old_text` is the right block but uniformly under-indented (it
    // "eyeballed" the code). The exact substring fails, but the anchored
    // indent-tolerant rung finds the unique block and re-indents the replacement
    // to the file's own indentation — so the edit lands instead of the model
    // giving up and rewriting the whole file.
    let file = "fn f() {\n        if x {\n            go();\n        }\n}\n";
    let (dir, ws) = workspace_with(&[("lib.rs", file)]);
    let registry = ToolRegistry::with_builtins();
    let c = ctx(&ws, Interactivity::NonInteractive, true);

    let res = dispatch(
        &registry,
        "edit_file",
        json!({
            "path": "lib.rs",
            // No indentation, and a `}` on its own line — not an exact substring.
            "old_text": "if x {\n    go();\n}",
            "new_text": "if y {\n    stop();\n}"
        }),
        &c,
        &default_engine(),
        &ScriptedApprover::always(),
    )
    .await;
    assert!(!res.is_error(), "{}", res.output);
    // The file's 8-space block indentation is preserved on the replacement.
    assert_eq!(
        std::fs::read_to_string(dir.path().join("lib.rs")).unwrap(),
        "fn f() {\n        if y {\n            stop();\n        }\n}\n"
    );
}

#[tokio::test]
async fn edit_file_guiding_error_quotes_the_nearest_line_and_a_reread_hint() {
    // A near miss (the block's first line exists, a later line does not) must
    // guide the model: name the closest matching line and prompt a re-read,
    // rather than the old bare "old_text was not found".
    let (_dir, ws) = workspace_with(&[("a.rs", "fn a() {\n    compute();\n    finish();\n}\n")]);
    let registry = ToolRegistry::with_builtins();
    let c = ctx(&ws, Interactivity::NonInteractive, true);

    let res = dispatch(
        &registry,
        "edit_file",
        json!({
            "path": "a.rs",
            "old_text": "compute();\n    cleanup();",
            "new_text": "compute();\n    teardown();"
        }),
        &c,
        &default_engine(),
        &ScriptedApprover::always(),
    )
    .await;
    assert!(res.is_error());
    assert!(
        res.output.contains("was not found"),
        "error: {}",
        res.output
    );
    assert!(
        res.output.contains("line 2"),
        "the error should point at the nearest line: {}",
        res.output
    );
    assert!(
        res.output.to_lowercase().contains("re-read"),
        "the error should carry a re-read/stale hint: {}",
        res.output
    );
}

#[tokio::test]
async fn edit_file_ambiguous_error_reports_the_match_count() {
    let (_dir, ws) = workspace_with(&[("d.rs", "x = 1;\nx = 1;\n")]);
    let registry = ToolRegistry::with_builtins();
    let c = ctx(&ws, Interactivity::NonInteractive, true);

    let res = dispatch(
        &registry,
        "edit_file",
        json!({ "path": "d.rs", "old_text": "x = 1;", "new_text": "x = 2;" }),
        &c,
        &default_engine(),
        &ScriptedApprover::always(),
    )
    .await;
    assert!(res.is_error());
    assert!(
        res.output.contains("ambiguous") && res.output.contains("2 times"),
        "the error should report the match count: {}",
        res.output
    );
}

#[tokio::test]
async fn edit_file_rejects_a_no_op_edit() {
    let (dir, ws) = workspace_with(&[("f.txt", "same\n")]);
    let registry = ToolRegistry::with_builtins();
    let c = ctx(&ws, Interactivity::NonInteractive, true);

    let res = dispatch(
        &registry,
        "edit_file",
        json!({ "path": "f.txt", "old_text": "same", "new_text": "same" }),
        &c,
        &default_engine(),
        &ScriptedApprover::always(),
    )
    .await;
    assert!(res.is_error());
    assert!(res.output.contains("identical"), "{}", res.output);
    // The file is untouched.
    assert_eq!(
        std::fs::read_to_string(dir.path().join("f.txt")).unwrap(),
        "same\n"
    );
}

#[tokio::test]
async fn append_file_creates_then_concatenates() {
    let (dir, ws) = workspace_with(&[]);
    let registry = ToolRegistry::with_builtins();
    let c = ctx(&ws, Interactivity::NonInteractive, true);

    // The first append to a missing path creates the file.
    let first = dispatch(
        &registry,
        "append_file",
        json!({ "path": "doc.md", "content": "# Part 1\n" }),
        &c,
        &default_engine(),
        &ScriptedApprover::always(),
    )
    .await;
    assert!(!first.is_error(), "{}", first.output);
    assert_eq!(
        std::fs::read_to_string(dir.path().join("doc.md")).unwrap(),
        "# Part 1\n"
    );

    // A second append concatenates after the first — the chunked-write path.
    let second = dispatch(
        &registry,
        "append_file",
        json!({ "path": "doc.md", "content": "# Part 2\n" }),
        &c,
        &default_engine(),
        &ScriptedApprover::always(),
    )
    .await;
    assert!(!second.is_error(), "{}", second.output);
    assert_eq!(
        std::fs::read_to_string(dir.path().join("doc.md")).unwrap(),
        "# Part 1\n# Part 2\n"
    );
}

#[tokio::test]
async fn append_file_is_not_idempotent() {
    let (dir, ws) = workspace_with(&[("log.txt", "start\n")]);
    let registry = ToolRegistry::with_builtins();
    let c = ctx(&ws, Interactivity::NonInteractive, true);

    for _ in 0..2 {
        let r = dispatch(
            &registry,
            "append_file",
            json!({ "path": "log.txt", "content": "line\n" }),
            &c,
            &default_engine(),
            &ScriptedApprover::always(),
        )
        .await;
        assert!(!r.is_error(), "{}", r.output);
    }
    // Each append adds another copy: re-running is not a no-op.
    assert_eq!(
        std::fs::read_to_string(dir.path().join("log.txt")).unwrap(),
        "start\nline\nline\n"
    );
}

#[tokio::test]
async fn append_file_preserves_crlf_newline_style() {
    // A CRLF file stays CRLF when an LF-content append is normalized to match —
    // tier-1 parity (the same bytes on every platform).
    let (dir, ws) = workspace_with(&[("win.txt", "a\r\nb\r\n")]);
    let registry = ToolRegistry::with_builtins();
    let c = ctx(&ws, Interactivity::NonInteractive, true);

    let r = dispatch(
        &registry,
        "append_file",
        json!({ "path": "win.txt", "content": "c\nd\n" }),
        &c,
        &default_engine(),
        &ScriptedApprover::always(),
    )
    .await;
    assert!(!r.is_error(), "{}", r.output);
    assert_eq!(
        std::fs::read_to_string(dir.path().join("win.txt")).unwrap(),
        "a\r\nb\r\nc\r\nd\r\n"
    );
}

#[tokio::test]
async fn append_file_refuses_a_non_utf8_file() {
    let (dir, ws) = workspace_with(&[]);
    std::fs::write(dir.path().join("bin.dat"), [0xFF, 0xFE, 0x00, 0x01]).unwrap();
    let registry = ToolRegistry::with_builtins();
    let c = ctx(&ws, Interactivity::NonInteractive, true);

    let r = dispatch(
        &registry,
        "append_file",
        json!({ "path": "bin.dat", "content": "text" }),
        &c,
        &default_engine(),
        &ScriptedApprover::always(),
    )
    .await;
    assert!(r.is_error());
    assert!(r.output.contains("not a UTF-8 text file"));
    // The binary file is untouched.
    assert_eq!(
        std::fs::read(dir.path().join("bin.dat")).unwrap(),
        [0xFF, 0xFE, 0x00, 0x01]
    );
}

#[tokio::test]
async fn append_file_approval_prompt_shows_the_path() {
    let (_dir, ws) = workspace_with(&[("existing.txt", "old\n")]);
    let registry = ToolRegistry::with_builtins();
    // Untrusted workspace so the project write asks instead of auto-allowing.
    let c = ctx(&ws, Interactivity::Interactive, false);
    let approver = RecordingApprover::new();

    let call = ToolCall::new(
        ToolUseId::from("c1"),
        "append_file",
        json!({ "path": "existing.txt", "content": "more\n" }),
    );
    let _ = registry
        .dispatch(&call, &c, &default_engine(), &approver)
        .await;

    let seen = approver.seen();
    assert!(
        !seen.is_empty(),
        "a project write must prompt when untrusted"
    );
    assert_eq!(seen[0].detail, "existing.txt");
}

#[tokio::test]
async fn multi_edit_applies_all_edits_atomically() {
    let (dir, ws) = workspace_with(&[("u.txt", "alpha beta gamma")]);
    let registry = ToolRegistry::with_builtins();
    let c = ctx(&ws, Interactivity::NonInteractive, true);

    let ok = dispatch(
        &registry,
        "multi_edit",
        json!({
            "path": "u.txt",
            "edits": [
                { "old_text": "alpha", "new_text": "one" },
                { "old_text": "gamma", "new_text": "three" }
            ]
        }),
        &c,
        &default_engine(),
        &ScriptedApprover::always(),
    )
    .await;
    assert!(!ok.is_error(), "{}", ok.output);
    assert_eq!(
        std::fs::read_to_string(dir.path().join("u.txt")).unwrap(),
        "one beta three"
    );

    let failed = dispatch(
        &registry,
        "multi_edit",
        json!({
            "path": "u.txt",
            "edits": [
                { "old_text": "one", "new_text": "1" },
                { "old_text": "missing", "new_text": "x" }
            ]
        }),
        &c,
        &default_engine(),
        &ScriptedApprover::always(),
    )
    .await;
    assert!(failed.is_error());
    assert_eq!(
        std::fs::read_to_string(dir.path().join("u.txt")).unwrap(),
        "one beta three"
    );
}

#[tokio::test]
async fn list_files_respects_ignore_files() {
    let (_dir, ws) = workspace_with(&[
        ("keep.rs", ""),
        ("target/ignored.rs", ""),
        (".gitignore", "target/\n"),
    ]);
    let registry = ToolRegistry::with_builtins();
    let result = dispatch(
        &registry,
        "list_files",
        json!({}),
        &ctx(&ws, Interactivity::NonInteractive, true),
        &default_engine(),
        &ScriptedApprover::always(),
    )
    .await;
    assert!(!result.is_error());
    assert!(result.output.contains("keep.rs"));
    assert!(
        !result.output.contains("ignored.rs"),
        "ignore file not respected: {}",
        result.output
    );
}

#[tokio::test]
async fn find_files_matches_filename_patterns() {
    let (_dir, ws) = workspace_with(&[
        ("src/main.rs", ""),
        ("src/lib.rs", ""),
        ("README.md", ""),
        ("target/ignored.rs", ""),
        (".gitignore", "target/\n"),
    ]);
    let registry = ToolRegistry::with_builtins();
    let result = dispatch(
        &registry,
        "find_files",
        json!({ "pattern": "*.rs" }),
        &ctx(&ws, Interactivity::NonInteractive, true),
        &default_engine(),
        &ScriptedApprover::always(),
    )
    .await;
    assert!(!result.is_error());
    let output = result.output.replace('\\', "/");
    assert!(output.contains("src/main.rs"));
    assert!(output.contains("src/lib.rs"));
    assert!(!result.output.contains("README.md"));
    assert!(!result.output.contains("ignored.rs"));
}

#[tokio::test]
async fn search_text_finds_matches_within_the_workspace() {
    let (_dir, ws) = workspace_with(&[("a.rs", "fn alpha() {}\n"), ("b.rs", "fn beta() {}\n")]);
    let registry = ToolRegistry::with_builtins();
    let result = dispatch(
        &registry,
        "search_text",
        json!({ "query": "alpha" }),
        &ctx(&ws, Interactivity::NonInteractive, true),
        &default_engine(),
        &ScriptedApprover::always(),
    )
    .await;
    assert!(!result.is_error());
    assert!(result.output.contains("a.rs:1"));
    assert!(!result.output.contains("b.rs"));
}

#[tokio::test]
async fn run_shell_allows_read_only_and_denies_destructive_non_interactive() {
    let (_dir, ws) = workspace_with(&[]);
    let registry = ToolRegistry::with_builtins();
    let c = ctx(&ws, Interactivity::NonInteractive, true);

    // A metachar-free shell command classifies by its leading program (`echo` →
    // read-only); an inline `cmd /c …` is opaque and gated (Unknown → denied
    // non-interactively), so it is the destructive case here.
    #[cfg(windows)]
    let (read_only, destructive) = (
        json!({ "command": "echo hello" }),
        json!({ "program": "cmd", "args": ["/c", "del", "x"] }),
    );
    #[cfg(not(windows))]
    let (read_only, destructive) = (
        json!({ "program": "echo", "args": ["hello"] }),
        json!({ "program": "rm", "args": ["-rf", "x"] }),
    );

    let allowed = dispatch(
        &registry,
        "run_shell",
        read_only,
        &c,
        &default_engine(),
        &ScriptedApprover::always(),
    )
    .await;
    assert!(!allowed.is_error(), "{}", allowed.output);
    assert!(allowed.output.contains("hello"));

    let denied = dispatch(
        &registry,
        "run_shell",
        destructive,
        &c,
        &default_engine(),
        &ScriptedApprover::always(),
    )
    .await;
    assert!(denied.is_error());
    assert!(denied.output.contains("permission denied"));
}

#[tokio::test]
async fn run_shell_runs_relative_paths_against_the_workspace_not_a_fallback_dir() {
    // The de-verbatim cwd fix (01): a relative path in a model-issued shell
    // command must resolve against the workspace, never a fallback like
    // `C:\Windows` (the Windows verbatim-`\\?\`-cwd bug that ran every build/test
    // command outside the workspace). Prove it by reading a workspace marker file
    // by its *relative* name through the platform shell — which only succeeds when
    // the child's cwd is the workspace.
    let marker = "cwd-marker-7be3a1.txt";
    let body = "marker-body-in-workspace";
    let (_dir, ws) = workspace_with(&[(marker, body)]);
    let registry = ToolRegistry::with_builtins();
    let c = ctx(&ws, Interactivity::NonInteractive, true);

    #[cfg(windows)]
    let command = format!("Get-Content {marker}");
    #[cfg(not(windows))]
    let command = format!("cat {marker}");

    // Bypass the classifier (an unknown shell verb is otherwise gated), as the
    // sibling `$PWD` test does; the cwd is what is under test, not the gate.
    let result = dispatch(
        &registry,
        "run_shell",
        json!({ "command": command }),
        &c,
        &bypass_engine(),
        &ScriptedApprover::always(),
    )
    .await;
    assert!(
        !result.is_error(),
        "a relative read failed — the shell did not run in the workspace: {}",
        result.output
    );
    assert!(
        result.output.contains(body),
        "a relative path resolved outside the workspace cwd: {}",
        result.output
    );
}

#[tokio::test]
async fn run_shell_accepts_simple_command_strings_and_builtin_reads() {
    // Explicit authority for this shell/output fixture; opaque-target permission is tested separately.
    let (_dir, ws) = workspace_with(&[]);
    let registry = ToolRegistry::with_builtins();
    let c = ctx(&ws, Interactivity::NonInteractive, true);
    // The shell runs in the de-verbatim spawn cwd (`process_dir`), so `$PWD`/`pwd`
    // report that form — not the verbatim containment `root()`.
    let cwd = ws.process_dir().display().to_string();

    let pwd = dispatch(
        &registry,
        "run_shell",
        json!({ "program": "pwd" }),
        &c,
        &default_engine(),
        &ScriptedApprover::always(),
    )
    .await;
    assert!(!pwd.is_error(), "{}", pwd.output);
    assert!(pwd.output.contains(&cwd));

    let echo_pwd = dispatch(
        &registry,
        "run_shell",
        json!({ "command": "echo $PWD" }),
        &c,
        &PermissionEngine::new(Profile::Unrestricted, Vec::new()),
        &ScriptedApprover::always(),
    )
    .await;
    assert!(!echo_pwd.is_error(), "{}", echo_pwd.output);
    assert!(echo_pwd.output.contains(&cwd));

    let quoted = dispatch(
        &registry,
        "run_shell",
        json!({ "program": "echo \"hello world\"" }),
        &c,
        &default_engine(),
        &ScriptedApprover::always(),
    )
    .await;
    assert!(!quoted.is_error(), "{}", quoted.output);
    assert!(quoted.output.contains("hello world"));
}

#[tokio::test]
async fn run_shell_command_field_uses_the_platform_shell() {
    // Explicit authority for this shell/output fixture; opaque-target permission is tested separately.
    let (_dir, ws) = workspace_with(&[]);
    let registry = ToolRegistry::with_builtins();
    let c = ctx(&ws, Interactivity::NonInteractive, true);

    #[cfg(windows)]
    let command = "Write-Output hello | Select-String hello";
    #[cfg(not(windows))]
    let command = "printf hello | cat";

    let result = dispatch(
        &registry,
        "run_shell",
        json!({ "command": command }),
        &c,
        &PermissionEngine::new(Profile::Unrestricted, Vec::new()),
        &ScriptedApprover::always(),
    )
    .await;
    assert!(!result.is_error(), "{}", result.output);
    assert!(result.output.contains("hello"));
}

#[tokio::test]
async fn run_shell_runs_and_chained_commands_on_an_and_capable_shell() {
    // Explicit authority for this shell/output fixture; opaque-target permission is tested separately.
    // The `&&` chain (02): on a `&&`-capable shell both commands run. Unix
    // `sh -lc` always supports `&&`; on Windows it works only when PowerShell 7+
    // (`pwsh`) is the selected shell — Windows PowerShell 5.1 lacks the operator,
    // so the fallback path is exercised and the chain is reported as a failure
    // rather than silently dropping the second command.
    let (_dir, ws) = workspace_with(&[]);
    let registry = ToolRegistry::with_builtins();
    let c = ctx(&ws, Interactivity::NonInteractive, true);

    // `&&` is a shell metachar, so the command classifies Unknown and is gated;
    // explicit unrestricted authority lets this fixture test shell behavior.
    let result = dispatch(
        &registry,
        "run_shell",
        json!({ "command": "echo chain-a && echo chain-b" }),
        &c,
        &PermissionEngine::new(Profile::Unrestricted, Vec::new()),
        &ScriptedApprover::always(),
    )
    .await;

    #[cfg(windows)]
    let and_capable = std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).any(|d| d.join("pwsh.exe").is_file()))
        .unwrap_or(false);
    #[cfg(not(windows))]
    let and_capable = true;

    if and_capable {
        assert!(
            !result.is_error(),
            "an &&-capable shell must run a chained command: {}",
            result.output
        );
        assert!(
            result.output.contains("chain-a") && result.output.contains("chain-b"),
            "both halves of the `&&` chain must run: {}",
            result.output
        );
    } else {
        // No PS7 on this host: the 5.1 fallback rejects `&&`. The contract we pin
        // is that it does not *pretend* the chain succeeded — it surfaces an error
        // rather than running only the first half and reporting success.
        assert!(
            result.is_error(),
            "the PS5.1 fallback must report a `&&` chain as failed, not silently succeed: {}",
            result.output
        );
    }
}

#[tokio::test]
async fn run_shell_classifies_normalized_command_strings_before_running() {
    let (_dir, ws) = workspace_with(&[]);
    let registry = ToolRegistry::with_builtins();
    let c = ctx(&ws, Interactivity::NonInteractive, true);

    #[cfg(windows)]
    let command = "cmd /c del x";
    #[cfg(not(windows))]
    let command = "rm -rf x";

    let denied = dispatch(
        &registry,
        "run_shell",
        json!({ "program": command }),
        &c,
        &default_engine(),
        &ScriptedApprover::always(),
    )
    .await;
    assert!(denied.is_error());
    assert!(denied.output.contains("permission denied"));
}

#[tokio::test]
async fn git_commit_rejects_a_secret_bearing_message() {
    let (_dir, ws) = workspace_with(&[]);
    let registry = ToolRegistry::with_builtins();
    // Bypass clears the permission gate so the tool's own secret check is what fires.
    let result = dispatch(
        &registry,
        "git_commit",
        json!({ "message": "add key sk-abcdefghijklmnopqrstuvwxyz0123" }),
        &ctx(&ws, Interactivity::NonInteractive, true),
        &bypass_engine(),
        &ScriptedApprover::always(),
    )
    .await;
    assert!(result.is_error());
    assert!(result.output.contains("secret"));
}

#[tokio::test]
async fn git_diff_and_add_are_gated_by_command_class() {
    let (dir, ws) = workspace_with(&[("tracked.txt", "one\n")]);
    init_git_repo(dir.path());
    std::process::Command::new("git")
        .args(["add", "tracked.txt"])
        .current_dir(dir.path())
        .output()
        .unwrap();
    std::process::Command::new("git")
        .args(["commit", "-m", "initial"])
        .current_dir(dir.path())
        .output()
        .unwrap();
    std::fs::write(dir.path().join("tracked.txt"), "two\n").unwrap();

    let registry = ToolRegistry::with_builtins();
    let c = ctx(&ws, Interactivity::Interactive, true);
    let diff = dispatch(
        &registry,
        "git_diff",
        json!({ "paths": ["tracked.txt"] }),
        &c,
        &default_engine(),
        &ScriptedApprover::always(),
    )
    .await;
    assert!(!diff.is_error(), "{}", diff.output);
    assert!(diff.output.contains("-one"));
    assert!(diff.output.contains("+two"));

    let add = dispatch(
        &registry,
        "git_add",
        json!({ "paths": ["tracked.txt"] }),
        &c,
        &default_engine(),
        &ScriptedApprover::new(vec![true]),
    )
    .await;
    assert!(!add.is_error(), "{}", add.output);

    let restore = dispatch(
        &registry,
        "git_restore",
        json!({ "paths": ["tracked.txt"] }),
        &c,
        &default_engine(),
        &ScriptedApprover::new(vec![false]),
    )
    .await;
    assert!(restore.is_error());
    assert!(restore.output.contains("permission denied"));
}

#[tokio::test]
async fn bypass_still_redacts_output_and_keeps_the_workspace_boundary() {
    let secret = "sk-abcdefghijklmnopqrstuvwxyz0123";
    let (_dir, ws) = workspace_with(&[(".env", &format!("OPENAI_API_KEY={secret}"))]);
    let registry = ToolRegistry::with_builtins();
    let c = ctx(&ws, Interactivity::NonInteractive, true);

    // Bypass allows reading the secret-like file without prompting...
    let read = dispatch(
        &registry,
        "read_file",
        json!({ "path": ".env" }),
        &c,
        &bypass_engine(),
        &ScriptedApprover::always(),
    )
    .await;
    assert!(!read.is_error(), "{}", read.output);
    // ...but the output is still redacted.
    assert!(
        !read.output.contains(secret),
        "secret leaked: {}",
        read.output
    );
    assert!(read.output.contains("[REDACTED]"));

    // ...and the workspace boundary still holds under bypass.
    let outside_dir = tempfile::tempdir().unwrap();
    let outside_path = outside_dir.path().join("bypass-escape.txt");
    let escape = dispatch(
        &registry,
        "write_file",
        json!({ "path": outside_path.to_str().unwrap(), "content": "x" }),
        &c,
        &bypass_engine(),
        &ScriptedApprover::always(),
    )
    .await;
    assert!(escape.is_error());
    assert!(escape.output.contains("permission denied"));
    assert!(!outside_path.exists());
}

/// An approver that records each request it is consulted for, then approves.
struct RecordingApprover {
    requests: std::sync::Mutex<Vec<localpilot_sandbox::PermissionRequest>>,
}

impl RecordingApprover {
    fn new() -> Self {
        Self {
            requests: std::sync::Mutex::new(Vec::new()),
        }
    }
    fn seen(&self) -> Vec<localpilot_sandbox::PermissionRequest> {
        self.requests.lock().unwrap().clone()
    }
}

impl localpilot_sandbox::Approver for RecordingApprover {
    fn approve<'a>(
        &'a self,
        request: &'a localpilot_sandbox::PermissionRequest,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = bool> + Send + 'a>> {
        self.requests.lock().unwrap().push(request.clone());
        Box::pin(async { true })
    }
}

#[tokio::test]
async fn run_shell_approval_prompt_shows_the_full_command_line() {
    let (_dir, ws) = workspace_with(&[]);
    let registry = ToolRegistry::with_builtins();
    let c = ctx(&ws, Interactivity::Interactive, true);
    let approver = RecordingApprover::new();

    // A destructive command asks; the prompt must carry program + args.
    let call = ToolCall::new(
        ToolUseId::from("c1"),
        "run_shell",
        json!({ "program": "rm", "args": ["-rf", "build"] }),
    );
    let _ = registry
        .dispatch(&call, &c, &default_engine(), &approver)
        .await;

    let seen = approver.seen();
    assert!(!seen.is_empty(), "a destructive command must prompt");
    for request in &seen {
        assert_eq!(
            request.detail, "rm -rf build",
            "the user must see what they are approving"
        );
    }
}

#[tokio::test]
async fn explicit_user_shell_skips_only_redundant_contract_confirmation() {
    let (dir, ws) = workspace_with(&[]);
    let registry = ToolRegistry::with_builtins();
    let c = ctx(&ws, Interactivity::Interactive, true);

    let safe_approver = RecordingApprover::new();
    let safe = ToolCall::new(
        ToolUseId::from("safe"),
        "run_shell",
        json!({ "program": "git", "args": ["status"] }),
    );
    let _ = registry
        .dispatch_user_shell_detailed(&safe, &c, &default_engine(), &safe_approver)
        .await;
    assert!(
        safe_approver.seen().is_empty(),
        "an explicitly submitted safe command must not ask twice"
    );
    let sequenced = ToolCall::new(
        ToolUseId::from("sequenced"),
        "run_shell",
        json!({ "command": "echo first; echo second" }),
    );
    let _ = registry
        .dispatch_user_shell_detailed(&sequenced, &c, &default_engine(), &safe_approver)
        .await;
    assert!(
        safe_approver.seen().is_empty(),
        "a user-authored shell sequence must not raise a redundant command approval"
    );

    let wrong_tool = ToolCall::new(
        ToolUseId::from("wrong-tool"),
        "write_file",
        json!({ "path": "must-not-exist.txt", "content": "blocked" }),
    );
    let wrong_result = registry
        .dispatch_user_shell_detailed(&wrong_tool, &c, &default_engine(), &safe_approver)
        .await;
    assert!(wrong_result.result.is_error());
    assert!(!dir.path().join("must-not-exist.txt").exists());

    let dangerous_approver = RecordingApprover::new();
    let dangerous = ToolCall::new(
        ToolUseId::from("dangerous"),
        "run_shell",
        json!({ "program": "rm", "args": ["-rf", "build"] }),
    );
    let _ = registry
        .dispatch_user_shell_detailed(&dangerous, &c, &default_engine(), &dangerous_approver)
        .await;
    assert!(
        dangerous_approver.seen().is_empty(),
        "the exact user-authored command is already confirmed"
    );

    let outside = tempfile::tempdir().unwrap();
    let outside_file = outside.path().join("protected.txt");
    std::fs::write(&outside_file, "protected").unwrap();
    #[cfg(windows)]
    let read_program = "type";
    #[cfg(not(windows))]
    let read_program = "cat";
    let protected_approver = RecordingApprover::new();
    let protected = ToolCall::new(
        ToolUseId::from("protected"),
        "run_shell",
        json!({
            "program": read_program,
            "args": [outside_file.to_string_lossy().into_owned()]
        }),
    );
    let _ = registry
        .dispatch_user_shell_detailed(&protected, &c, &default_engine(), &protected_approver)
        .await;
    assert!(protected_approver.seen().iter().any(|request| matches!(
        request.effect,
        Effect::ReadPath {
            inside_workspace: false,
            ..
        }
    )));
}

#[tokio::test]
async fn write_file_approval_prompt_shows_the_path() {
    let (_dir, ws) = workspace_with(&[("existing.txt", "old")]);
    let registry = ToolRegistry::with_builtins();
    // Untrusted workspace so the write asks instead of auto-allowing.
    let c = ctx(&ws, Interactivity::Interactive, false);
    let approver = RecordingApprover::new();

    let call = ToolCall::new(
        ToolUseId::from("c1"),
        "write_file",
        json!({ "path": "existing.txt", "content": "new" }),
    );
    let _ = registry
        .dispatch(&call, &c, &default_engine(), &approver)
        .await;

    let seen = approver.seen();
    assert!(!seen.is_empty());
    assert_eq!(seen[0].detail, "existing.txt");
}

#[tokio::test]
async fn allowlisted_run_shell_still_prompts_for_destructive_commands() {
    let (_dir, ws) = workspace_with(&[]);
    let registry = ToolRegistry::with_builtins();
    let c = ctx(&ws, Interactivity::Interactive, true);
    let relaxed = PermissionEngine::new(Profile::Relaxed, vec!["run_shell".to_string()]);

    // Destructive: the allowlist must not lift the gate — the approver is
    // consulted.
    let approver = RecordingApprover::new();
    let call = ToolCall::new(
        ToolUseId::from("c1"),
        "run_shell",
        json!({ "program": "rm", "args": ["-rf", "build"] }),
    );
    let _ = registry.dispatch(&call, &c, &relaxed, &approver).await;
    assert!(
        !approver.seen().is_empty(),
        "allowlisting run_shell must not auto-approve destructive commands"
    );

    // A wrapped command never classifies below Unknown, so it prompts too.
    let approver = RecordingApprover::new();
    let call = ToolCall::new(
        ToolUseId::from("c2"),
        "run_shell",
        json!({ "program": "bash", "args": ["-c", "echo hi"] }),
    );
    let _ = registry.dispatch(&call, &c, &relaxed, &approver).await;
    assert!(
        !approver.seen().is_empty(),
        "shell wrappers are never auto-allowed"
    );
}

#[tokio::test]
async fn write_file_refuses_to_clobber_a_binary_file_when_overwrite_is_false() {
    let dir = tempfile::tempdir().unwrap();
    // A non-UTF-8 target: read_to_string fails on it, but it exists.
    std::fs::write(dir.path().join("blob.bin"), [0u8, 159, 146, 150]).unwrap();
    let ws = Workspace::new(dir.path()).unwrap();
    let registry = ToolRegistry::with_builtins();
    let c = ctx(&ws, Interactivity::Interactive, true);

    let result = dispatch(
        &registry,
        "write_file",
        json!({ "path": "blob.bin", "content": "text", "overwrite": false }),
        &c,
        &default_engine(),
        &ScriptedApprover::always(),
    )
    .await;

    assert!(result.is_error(), "{}", result.output);
    assert!(result.output.contains("exists and overwrite is false"));
    // The binary content is untouched.
    assert_eq!(
        std::fs::read(dir.path().join("blob.bin")).unwrap(),
        vec![0u8, 159, 146, 150]
    );
}

/// An in-memory retention sink for spill tests.
#[derive(Default)]
struct MemoryRetention {
    entries: std::sync::Mutex<std::collections::HashMap<String, String>>,
}

impl localpilot_tools::OutputRetention for MemoryRetention {
    fn retain(&self, id: &str, output: &str) -> Result<(), String> {
        self.entries
            .lock()
            .unwrap()
            .insert(id.to_string(), output.to_string());
        Ok(())
    }
    fn fetch(&self, id: &str) -> Result<Option<String>, String> {
        Ok(self.entries.lock().unwrap().get(id).cloned())
    }
}

#[tokio::test]
async fn apply_patch_applies_create_update_and_delete_atomically() {
    let (_dir, ws) = workspace_with(&[
        ("src/lib.rs", "fn old() {}\nfn keep() {}\n"),
        ("obsolete.txt", "bye"),
    ]);
    let registry = ToolRegistry::with_builtins();
    let c = ctx(&ws, Interactivity::Interactive, true);

    let result = dispatch(
        &registry,
        "apply_patch",
        json!({ "operations": [
            { "action": "update", "path": "src/lib.rs", "hunks": [
                { "old_text": "fn old() {}", "new_text": "fn renamed() {}" }
            ]},
            { "action": "create", "path": "src/new.rs", "content": "fn fresh() {}\n" },
            { "action": "delete", "path": "obsolete.txt" }
        ]}),
        &c,
        &default_engine(),
        &ScriptedApprover::always(),
    )
    .await;

    assert!(!result.is_error(), "{}", result.output);
    let lib = std::fs::read_to_string(ws.root().join("src/lib.rs")).unwrap();
    assert!(lib.contains("fn renamed()"));
    assert!(std::fs::read_to_string(ws.root().join("src/new.rs"))
        .unwrap()
        .contains("fn fresh()"));
    assert!(!ws.root().join("obsolete.txt").exists());
}

#[tokio::test]
async fn apply_patch_rejects_the_whole_patch_when_one_hunk_misses() {
    let (_dir, ws) = workspace_with(&[("a.txt", "alpha\n")]);
    let registry = ToolRegistry::with_builtins();
    let c = ctx(&ws, Interactivity::Interactive, true);

    let result = dispatch(
        &registry,
        "apply_patch",
        json!({ "operations": [
            { "action": "create", "path": "b.txt", "content": "beta\n" },
            { "action": "update", "path": "a.txt", "hunks": [
                { "old_text": "does not exist", "new_text": "x" }
            ]}
        ]}),
        &c,
        &default_engine(),
        &ScriptedApprover::always(),
    )
    .await;

    assert!(result.is_error());
    assert!(
        result.output.contains("operation 2") && result.output.contains("was not found"),
        "the error names the failing operation: {}",
        result.output
    );
    // Nothing was applied: the create did not happen either.
    assert!(!ws.root().join("b.txt").exists());
}

#[tokio::test]
async fn apply_patch_approval_detail_previews_the_operations() {
    let (_dir, ws) = workspace_with(&[("a.txt", "alpha\n")]);
    let registry = ToolRegistry::with_builtins();
    // Untrusted workspace: writes ask, so the approver sees the detail.
    let c = ctx(&ws, Interactivity::Interactive, false);
    let approver = RecordingApprover::new();

    let call = ToolCall::new(
        ToolUseId::from("c1"),
        "apply_patch",
        json!({ "operations": [
            { "action": "update", "path": "a.txt", "hunks": [
                { "old_text": "alpha", "new_text": "beta" }
            ]}
        ]}),
    );
    let _ = registry
        .dispatch(&call, &c, &default_engine(), &approver)
        .await;

    let seen = approver.seen();
    assert!(!seen.is_empty());
    assert!(
        seen[0].detail.contains("update a.txt (1 hunks)"),
        "detail: {}",
        seen[0].detail
    );
}

#[tokio::test]
async fn oversized_output_is_bounded_and_spilled_to_retention() {
    let big = "line of output\n".repeat(4000); // ~60 KB, beyond the context bound
    let (_dir, ws) = workspace_with(&[("big.txt", &big)]);
    let registry = ToolRegistry::with_builtins();
    let retention = MemoryRetention::default();
    let c = ToolContext {
        workspace: &ws,
        interactivity: Interactivity::Interactive,
        trusted: true,
        retention: Some(&retention),
        processes: None,
        agents: None,
        prompter: None,
        peers: None,
        web: None,
    };

    let result = dispatch(
        &registry,
        "read_file",
        json!({ "path": "big.txt" }),
        &c,
        &default_engine(),
        &ScriptedApprover::always(),
    )
    .await;

    assert!(!result.is_error(), "{}", result.output);
    assert!(
        result.output.len() < big.len() / 2,
        "context output is bounded"
    );
    assert!(result.output.contains("output truncated"));
    assert!(result.output.contains("read_tool_output"));
    // Head and tail both survive.
    assert!(result.output.starts_with("tool: read_file"));
    assert!(result.output.trim_end().ends_with("line of output"));

    // The full output is retained under the call id and fetchable.
    let fetched = dispatch(
        &registry,
        "read_tool_output",
        json!({ "id": "c1", "start_line": 1, "end_line": 2 }),
        &c,
        &default_engine(),
        &ScriptedApprover::always(),
    )
    .await;
    assert!(!fetched.is_error(), "{}", fetched.output);
    assert!(fetched.output.contains("line of output"));
}

/// A host gateway that answers from a fixed page and remembers what it was asked.
struct CannedWeb {
    page: Result<localpilot_tools::WebPage, localpilot_tools::WebRefusal>,
    search_ready: bool,
    seen: std::sync::Mutex<Vec<localpilot_tools::WebFetchRequest>>,
}

impl CannedWeb {
    fn page(status: u16, body: &str) -> Self {
        Self {
            page: Ok(localpilot_tools::WebPage {
                final_url: "https://example.test/page".to_string(),
                status,
                content_type: "text/plain".to_string(),
                body: body.to_string(),
                truncated: false,
            }),
            search_ready: false,
            seen: std::sync::Mutex::new(Vec::new()),
        }
    }
}

#[async_trait]
impl localpilot_tools::WebGateway for CannedWeb {
    async fn fetch(
        &self,
        request: localpilot_tools::WebFetchRequest,
        _context: localpilot_tools::WebContext<'_>,
    ) -> Result<localpilot_tools::WebPage, localpilot_tools::WebRefusal> {
        self.seen.lock().unwrap().push(request);
        self.page.clone()
    }
    async fn search(
        &self,
        _request: localpilot_tools::WebSearchRequest,
        _context: localpilot_tools::WebContext<'_>,
    ) -> Result<localpilot_tools::WebSearchResults, localpilot_tools::WebRefusal> {
        Err(localpilot_tools::WebRefusal::NoSearchBackend(
            "none".to_string(),
        ))
    }
    fn search_ready(&self, _incognito: bool) -> bool {
        self.search_ready
    }
    fn reset_consent(&self) {}
}

async fn fetch_through(web: &CannedWeb, input: serde_json::Value) -> ToolResult {
    let (_dir, ws) = workspace_with(&[]);
    let approver = ScriptedApprover::always();
    let mut c = ctx(&ws, Interactivity::Interactive, true);
    c.web = Some(localpilot_tools::WebContext {
        gateway: web,
        incognito: false,
    });
    dispatch(
        &ToolRegistry::with_builtins(),
        "fetch",
        input,
        &c,
        &default_engine(),
        &approver,
    )
    .await
}

#[tokio::test]
async fn fetch_returns_the_page_the_host_retrieved() {
    let web = CannedWeb::page(200, "hello from the web");
    let result = fetch_through(
        &web,
        json!({ "url": "https://example.test/page", "max_bytes": 100, "timeout_secs": 5 }),
    )
    .await;
    assert!(!result.is_error(), "{}", result.output);
    assert!(result.output.contains("hello from the web"));
    assert!(result.output.contains("HTTP 200"));
    let seen = web.seen.lock().unwrap();
    assert_eq!(seen[0].url, "https://example.test/page");
    assert_eq!(seen[0].max_bytes, Some(100));
    assert_eq!(seen[0].timeout, Some(std::time::Duration::from_secs(5)));
    assert_eq!(seen[0].tool, "fetch");
}

#[tokio::test]
async fn fetch_reports_an_unsuccessful_status_with_its_body() {
    let web = CannedWeb::page(404, "no such page");
    let result = fetch_through(&web, json!({ "url": "https://example.test/missing" })).await;
    assert!(result.is_error());
    assert!(result.output.contains("HTTP 404"));
    assert!(result.output.contains("no such page"));
}

#[tokio::test]
async fn fetch_passes_on_the_hosts_refusal() {
    let mut web = CannedWeb::page(200, "");
    web.page = Err(localpilot_tools::WebRefusal::Declined(
        "The user did not allow it.".to_string(),
    ));
    let result = fetch_through(&web, json!({ "url": "https://example.test/" })).await;
    assert!(result.is_error());
    assert!(result.output.contains("did not allow"), "{}", result.output);
}

#[tokio::test]
async fn fetch_without_web_access_explains_instead_of_reaching_out() {
    let (_dir, ws) = workspace_with(&[]);
    let result = dispatch(
        &ToolRegistry::with_builtins(),
        "fetch",
        // Unresolvable on purpose: a request that went out would fail differently.
        json!({ "url": "https://unreachable.invalid/page" }),
        &ctx(&ws, Interactivity::Interactive, true),
        &default_engine(),
        &ScriptedApprover::always(),
    )
    .await;
    assert!(result.is_error());
    assert!(
        result.output.contains("not available in this session"),
        "{}",
        result.output
    );
}

#[tokio::test]
async fn fetch_from_this_machine_needs_no_web_access() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/page"))
        .respond_with(ResponseTemplate::new(200).set_body_string("hello from a dev server"))
        .mount(&server)
        .await;
    let web = CannedWeb::page(200, "from the web");
    let result = fetch_through(&web, json!({ "url": format!("{}/page", server.uri()) })).await;
    assert!(!result.is_error(), "{}", result.output);
    assert!(result.output.contains("hello from a dev server"));
    assert!(
        web.seen.lock().unwrap().is_empty(),
        "this machine is not the web"
    );
}

#[tokio::test]
async fn fetch_reaches_localhost_by_name_without_a_dns_query() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/page"))
        .respond_with(ResponseTemplate::new(200).set_body_string("named local server"))
        .mount(&server)
        .await;
    let port = server.address().port();
    let web = CannedWeb::page(200, "from the web");
    let result = fetch_through(
        &web,
        json!({ "url": format!("http://localhost:{port}/page") }),
    )
    .await;
    assert!(!result.is_error(), "{}", result.output);
    assert!(result.output.contains("named local server"));
}

#[tokio::test]
async fn a_local_redirect_off_the_machine_is_not_followed() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(
            ResponseTemplate::new(302).insert_header("Location", "https://example.invalid/"),
        )
        .mount(&server)
        .await;
    let (_dir, ws) = workspace_with(&[]);
    let result = dispatch(
        &ToolRegistry::with_builtins(),
        "fetch",
        json!({ "url": format!("{}/", server.uri()) }),
        &ctx(&ws, Interactivity::Interactive, true),
        &default_engine(),
        &ScriptedApprover::always(),
    )
    .await;
    assert!(result.output.contains("HTTP 302"), "{}", result.output);
}

#[tokio::test]
async fn fetch_is_denied_non_interactive_without_hitting_the_network() {
    // No mock is mounted: a denied request must never reach a server.
    let server = MockServer::start().await;
    let (_dir, ws) = workspace_with(&[]);
    let registry = ToolRegistry::with_builtins();
    let result = dispatch(
        &registry,
        "fetch",
        json!({ "url": format!("{}/page", server.uri()) }),
        &ctx(&ws, Interactivity::NonInteractive, true),
        &default_engine(),
        &ScriptedApprover::always(),
    )
    .await;
    assert!(result.is_error());
    assert!(result.output.contains("permission denied"));
    assert_eq!(
        server.received_requests().await.unwrap().len(),
        0,
        "a denied fetch must not reach the network"
    );
}

#[tokio::test]
async fn fetch_approval_prompt_shows_the_url() {
    let (_dir, ws) = workspace_with(&[]);
    let registry = ToolRegistry::with_builtins();
    let c = ctx(&ws, Interactivity::Interactive, true);
    let approver = RecordingApprover::new();

    let url = "https://example.invalid/doc";
    let call = ToolCall::new(ToolUseId::from("c1"), "fetch", json!({ "url": url }));
    let _ = registry
        .dispatch(&call, &c, &default_engine(), &approver)
        .await;

    let seen = approver.seen();
    assert!(!seen.is_empty(), "a network fetch must prompt");
    assert_eq!(seen[0].detail, url);
}

#[tokio::test]
async fn fetch_approval_prompt_leaves_secrets_out_of_the_url() {
    let (_dir, ws) = workspace_with(&[]);
    let c = ctx(&ws, Interactivity::Interactive, true);
    let approver = RecordingApprover::new();
    let call = ToolCall::new(
        ToolUseId::from("c1"),
        "fetch",
        json!({ "url": "https://user:pw@example.invalid/doc?token=s3cr3t" }),
    );
    let _ = ToolRegistry::with_builtins()
        .dispatch(&call, &c, &default_engine(), &approver)
        .await;
    let seen = approver.seen();
    assert_eq!(seen[0].detail, "https://example.invalid/doc?token=redacted");
}

#[tokio::test]
async fn web_search_without_web_access_explains_with_no_permission_question() {
    let (_dir, ws) = workspace_with(&[]);
    let approver = RecordingApprover::new();
    let call = ToolCall::new(
        ToolUseId::from("c1"),
        "web_search",
        json!({ "query": "rust" }),
    );
    let result = ToolRegistry::with_builtins()
        .dispatch(
            &call,
            &ctx(&ws, Interactivity::Interactive, true),
            &default_engine(),
            &approver,
        )
        .await;
    assert!(result.is_error());
    assert!(
        result.output.contains("No web search index"),
        "{}",
        result.output
    );
    assert!(result.output.contains("fetch"), "{}", result.output);
    assert!(result.output.contains("/research"), "{}", result.output);
    assert!(
        approver.seen().is_empty(),
        "nothing could leave, so nothing is asked"
    );
}

#[tokio::test]
async fn web_search_progress_text_leaves_the_query_out() {
    let mut web = CannedWeb::page(200, "");
    web.search_ready = true;
    let (_dir, ws) = workspace_with(&[]);
    let mut c = ctx(&ws, Interactivity::Interactive, true);
    c.web = Some(localpilot_tools::WebContext {
        gateway: &web,
        incognito: false,
    });
    let approver = RecordingApprover::new();
    let call = ToolCall::new(
        ToolUseId::from("c1"),
        "web_search",
        json!({ "query": "private project codename" }),
    );
    let _ = ToolRegistry::with_builtins()
        .dispatch(&call, &c, &default_engine(), &approver)
        .await;
    let seen = approver.seen();
    assert_eq!(seen[0].detail, "a web search (24 characters)");
}

#[tokio::test]
async fn fetch_rejects_non_http_schemes_without_a_network_call() {
    let (_dir, ws) = workspace_with(&[]);
    let registry = ToolRegistry::with_builtins();
    let result = dispatch(
        &registry,
        "fetch",
        json!({ "url": "file:///etc/passwd" }),
        // Bypass would allow the network effect; the scheme check must still fire.
        &ctx(&ws, Interactivity::Interactive, true),
        &bypass_engine(),
        &ScriptedApprover::always(),
    )
    .await;
    assert!(result.is_error());
    assert!(result.output.contains("invalid input"));
    assert!(result.output.contains("http or https"));
}

#[tokio::test]
async fn replace_in_file_literal_changes_only_the_target() {
    let (dir, ws) = workspace_with(&[("f.txt", "alpha\nbeta\nalpha gamma\n")]);
    let registry = ToolRegistry::with_builtins();
    let result = dispatch(
        &registry,
        "replace_in_file",
        json!({ "path": "f.txt", "find": "alpha", "replace": "ALPHA" }),
        &ctx(&ws, Interactivity::NonInteractive, true),
        &default_engine(),
        &ScriptedApprover::always(),
    )
    .await;
    assert!(!result.is_error(), "{}", result.output);
    let content = std::fs::read_to_string(dir.path().join("f.txt")).unwrap();
    assert_eq!(content, "ALPHA\nbeta\nALPHA gamma\n");
}

#[tokio::test]
async fn replace_in_file_regex_mode_matches_a_pattern() {
    let (dir, ws) = workspace_with(&[("f.txt", "alpha\nbeta\n")]);
    let registry = ToolRegistry::with_builtins();
    let result = dispatch(
        &registry,
        "replace_in_file",
        json!({ "path": "f.txt", "find": "al.ha", "replace": "X", "regex": true }),
        &ctx(&ws, Interactivity::NonInteractive, true),
        &default_engine(),
        &ScriptedApprover::always(),
    )
    .await;
    assert!(!result.is_error(), "{}", result.output);
    assert_eq!(
        std::fs::read_to_string(dir.path().join("f.txt")).unwrap(),
        "X\nbeta\n"
    );
}

#[tokio::test]
async fn replace_in_file_no_match_leaves_the_file_unchanged() {
    let (dir, ws) = workspace_with(&[("f.txt", "alpha\nbeta\n")]);
    let registry = ToolRegistry::with_builtins();
    let result = dispatch(
        &registry,
        "replace_in_file",
        json!({ "path": "f.txt", "find": "zzz", "replace": "Y" }),
        &ctx(&ws, Interactivity::NonInteractive, true),
        &default_engine(),
        &ScriptedApprover::always(),
    )
    .await;
    assert!(!result.is_error(), "{}", result.output);
    assert!(result.output.contains("no match"));
    assert_eq!(
        std::fs::read_to_string(dir.path().join("f.txt")).unwrap(),
        "alpha\nbeta\n"
    );
}

#[tokio::test]
async fn replace_in_file_denied_outside_the_workspace() {
    let (_dir, ws) = workspace_with(&[]);
    let registry = ToolRegistry::with_builtins();
    let outside_dir = tempfile::tempdir().unwrap();
    let outside = outside_dir.path().join("escape.txt");
    std::fs::write(&outside, "alpha\n").unwrap();
    let result = dispatch(
        &registry,
        "replace_in_file",
        json!({ "path": outside.to_str().unwrap(), "find": "alpha", "replace": "X" }),
        &ctx(&ws, Interactivity::NonInteractive, true),
        &default_engine(),
        &ScriptedApprover::always(),
    )
    .await;
    assert!(result.is_error());
    assert!(result.output.contains("permission denied"));
    // The file outside the workspace is untouched.
    assert_eq!(std::fs::read_to_string(&outside).unwrap(), "alpha\n");
}

#[tokio::test]
async fn replace_in_file_treats_shell_metacharacters_as_literal_data() {
    // A replacement full of shell metacharacters must be inserted verbatim and
    // must not run as a command: the sibling file survives.
    let (dir, ws) = workspace_with(&[("f.txt", "beta\n"), ("keep.txt", "keep")]);
    let registry = ToolRegistry::with_builtins();
    // A multi-line payload full of shell metacharacters: must be inert data.
    let payload = "\"; rm -rf .\n$(echo hi)\ndel *; `whoami` #";
    let result = dispatch(
        &registry,
        "replace_in_file",
        json!({ "path": "f.txt", "find": "beta", "replace": payload }),
        &ctx(&ws, Interactivity::NonInteractive, true),
        &default_engine(),
        &ScriptedApprover::always(),
    )
    .await;
    assert!(!result.is_error(), "{}", result.output);
    assert_eq!(
        std::fs::read_to_string(dir.path().join("f.txt")).unwrap(),
        format!("{payload}\n")
    );
    // No command ran: the sibling file is still there.
    assert_eq!(
        std::fs::read_to_string(dir.path().join("keep.txt")).unwrap(),
        "keep"
    );
}

#[tokio::test]
async fn replace_in_file_replaces_a_multiline_block() {
    let (dir, ws) = workspace_with(&[("lib.rs", "fn old() {\n    work();\n}\n\nfn keep() {}\n")]);
    let registry = ToolRegistry::with_builtins();
    let result = dispatch(
        &registry,
        "replace_in_file",
        json!({
            "path": "lib.rs",
            "find": "fn old() {\n    work();\n}",
            "replace": "fn renamed() {\n    work();\n    extra();\n}",
        }),
        &ctx(&ws, Interactivity::NonInteractive, true),
        &default_engine(),
        &ScriptedApprover::always(),
    )
    .await;
    assert!(!result.is_error(), "{}", result.output);
    assert_eq!(
        std::fs::read_to_string(dir.path().join("lib.rs")).unwrap(),
        "fn renamed() {\n    work();\n    extra();\n}\n\nfn keep() {}\n"
    );
}

/// Every builtin whose contract declares a side effect must also declare how its
/// result is verified — a postcondition, or an explicit `Unverifiable` admission.
/// A side effect with no declared verification could be claimed as success
/// without evidence, which the discipline track forbids.
#[test]
fn every_side_effecting_builtin_declares_verification() {
    let registry = ToolRegistry::with_builtins();
    for name in registry.names() {
        let tool = registry.get(name).expect("registered tool is retrievable");
        let contract = tool.contract();
        if contract.has_side_effect() {
            assert!(
                contract.is_verification_declared(),
                "{name} declares a side effect but no postcondition or Unverifiable admission"
            );
        }
    }
}

/// A tool with a benign in-workspace read effect (which the relaxed profile
/// auto-allows) and a configurable reversibility, to exercise reversibility-
/// aware confirmation.
struct TaggedTool {
    reversibility: Reversibility,
    confirmation: Confirmation,
}

#[async_trait]
impl Tool for TaggedTool {
    fn name(&self) -> &str {
        "tagged"
    }
    fn description(&self) -> &str {
        "a tagged test tool"
    }
    fn schema(&self) -> serde_json::Value {
        serde_json::Value::Null
    }
    fn effects(
        &self,
        _input: &serde_json::Value,
        _ctx: &ToolContext<'_>,
    ) -> Result<Vec<Effect>, ToolError> {
        Ok(vec![Effect::ReadPath {
            inside_workspace: true,
            secret_like: false,
        }])
    }
    async fn invoke(
        &self,
        _input: serde_json::Value,
        _ctx: &ToolContext<'_>,
    ) -> Result<ToolOutput, ToolError> {
        Ok(ToolOutput::ok("done"))
    }
    fn contract(&self) -> ToolContract {
        ToolContract {
            reversibility: self.reversibility,
            confirmation: self.confirmation,
            ..ToolContract::default()
        }
    }
}

fn registry_with_tagged(reversibility: Reversibility, confirmation: Confirmation) -> ToolRegistry {
    let mut registry = ToolRegistry::with_builtins();
    registry.register(Box::new(TaggedTool {
        reversibility,
        confirmation,
    }));
    registry
}

#[tokio::test]
async fn irreversible_tool_prompts_under_relaxed_where_reversible_auto_approves() {
    let (_dir, ws) = workspace_with(&[]);
    let context = ctx(&ws, Interactivity::Interactive, true);
    let relaxed = PermissionEngine::new(Profile::Relaxed, Vec::new());

    // Irreversible: the auto-allow is raised to a prompt. The approver denies,
    // so the call is refused — proving it was asked.
    let registry = registry_with_tagged(Reversibility::Irreversible, Confirmation::None);
    let denied = dispatch(
        &registry,
        "tagged",
        json!({}),
        &context,
        &relaxed,
        &ScriptedApprover::new(vec![false]),
    )
    .await;
    assert!(
        denied.is_error(),
        "an irreversible tool must prompt under relaxed"
    );
    assert!(denied.output.contains("permission denied"));

    // Reversible: the relaxed profile auto-allows without a prompt, so the same
    // denying approver is never consulted and the call succeeds.
    let registry = registry_with_tagged(Reversibility::Reversible, Confirmation::None);
    let allowed = dispatch(
        &registry,
        "tagged",
        json!({}),
        &context,
        &relaxed,
        &ScriptedApprover::new(vec![false]),
    )
    .await;
    assert!(
        !allowed.is_error(),
        "a reversible tool auto-approves under relaxed"
    );
}

#[tokio::test]
async fn always_confirmation_prompts_under_relaxed() {
    let (_dir, ws) = workspace_with(&[]);
    let context = ctx(&ws, Interactivity::Interactive, true);
    let relaxed = PermissionEngine::new(Profile::Relaxed, Vec::new());
    let registry = registry_with_tagged(Reversibility::Reversible, Confirmation::Always);

    let denied = dispatch(
        &registry,
        "tagged",
        json!({}),
        &context,
        &relaxed,
        &ScriptedApprover::new(vec![false]),
    )
    .await;
    assert!(
        denied.is_error(),
        "Confirmation::Always must raise a relaxed auto-allow to a prompt"
    );
    assert_eq!(
        registry.get("git_commit").unwrap().contract().confirmation,
        Confirmation::Always,
        "git_commit is the consequential reversible builtin that uses the opt-in"
    );
}

#[tokio::test]
async fn bypass_and_unrestricted_scope_are_unchanged_by_confirmation() {
    let (_dir, ws) = workspace_with(&[]);
    let context = ctx(&ws, Interactivity::Interactive, true);

    for profile in [Profile::Bypass, Profile::Unrestricted] {
        // These profiles explicitly promise no prompts. The denying approver
        // must therefore remain untouched even for an Always-confirm tool.
        let registry = registry_with_tagged(Reversibility::Reversible, Confirmation::Always);
        let result = dispatch(
            &registry,
            "tagged",
            json!({}),
            &context,
            &PermissionEngine::new(profile, Vec::new()),
            &ScriptedApprover::new(vec![false]),
        )
        .await;
        assert!(
            !result.is_error(),
            "{profile:?} must not prompt for Confirmation::Always"
        );
    }
}

// --- tool outcome classification (#46, #48, #52) ----------------------------

/// The platform's guaranteed shell, per ADR-0007: no dependence on `$SHELL`
/// or on pwsh being installed.
fn exit_command(code: u32) -> serde_json::Value {
    #[cfg(windows)]
    return json!({ "program": "cmd", "args": ["/c", format!("exit {code}")] });
    #[cfg(not(windows))]
    return json!({ "program": "sh", "args": ["-c", format!("exit {code}")] });
}

#[tokio::test]
async fn a_non_zero_exit_is_a_reported_failure_with_full_capture() {
    // Explicit authority for this shell/output fixture; opaque-target permission is tested separately.
    let (_dir, ws) = workspace_with(&[]);
    let registry = ToolRegistry::with_builtins();
    let c = ctx(&ws, Interactivity::NonInteractive, true);
    let result = dispatch(
        &registry,
        "run_shell",
        exit_command(3),
        &c,
        &PermissionEngine::new(Profile::Unrestricted, Vec::new()),
        &ScriptedApprover::always(),
    )
    .await;
    // The tool worked; the command said no. That is a reported failure — an
    // error to the model, never a malfunction.
    assert_eq!(
        result.outcome,
        localpilot_core::ToolOutcome::ReportedFailure
    );
    assert!(result.is_error());
    assert!(result.output.contains("exit: 3"), "{}", result.output);
    assert!(
        result.output.contains("--- stdout ---"),
        "{}",
        result.output
    );
    assert!(
        result.output.contains("--- stderr ---"),
        "{}",
        result.output
    );
}

#[tokio::test]
async fn a_zero_exit_is_ok_and_still_reports_the_exit_line() {
    // Explicit authority for this shell/output fixture; opaque-target permission is tested separately.
    let (_dir, ws) = workspace_with(&[]);
    let registry = ToolRegistry::with_builtins();
    let c = ctx(&ws, Interactivity::NonInteractive, true);
    let result = dispatch(
        &registry,
        "run_shell",
        exit_command(0),
        &c,
        &PermissionEngine::new(Profile::Unrestricted, Vec::new()),
        &ScriptedApprover::always(),
    )
    .await;
    assert_eq!(result.outcome, localpilot_core::ToolOutcome::Ok);
    assert!(result.output.contains("exit: 0"), "{}", result.output);
}

#[tokio::test]
async fn a_genuine_spawn_failure_is_a_malfunction() {
    // Explicit authority for this shell/output fixture; opaque-target permission is tested separately.
    let (_dir, ws) = workspace_with(&[]);
    let registry = ToolRegistry::with_builtins();
    let c = ctx(&ws, Interactivity::NonInteractive, true);
    // `program` plus at least one arg: a bare `program` with no args is
    // normalized through the shell and comes back as a reported exit instead.
    let result = dispatch(
        &registry,
        "run_shell",
        json!({ "program": "definitely-not-a-real-binary-xyz", "args": ["--version"] }),
        &c,
        &PermissionEngine::new(Profile::Unrestricted, Vec::new()),
        &ScriptedApprover::always(),
    )
    .await;
    assert_eq!(result.outcome, localpilot_core::ToolOutcome::Unusable);
    assert!(
        result.output.contains("failed to start"),
        "{}",
        result.output
    );
}

#[tokio::test]
async fn a_missing_binary_as_a_command_string_is_a_reported_failure() {
    // Explicit authority for this shell/output fixture; opaque-target permission is tested separately.
    let (_dir, ws) = workspace_with(&[]);
    let registry = ToolRegistry::with_builtins();
    let c = ctx(&ws, Interactivity::NonInteractive, true);
    // Routed through the platform shell, the shell runs and reports the
    // missing binary as a non-zero exit. This asymmetry is why reported
    // failures still count toward the unproductive-streak guard.
    let result = dispatch(
        &registry,
        "run_shell",
        json!({ "command": "definitely-not-a-real-binary-xyz" }),
        &c,
        &PermissionEngine::new(Profile::Unrestricted, Vec::new()),
        &ScriptedApprover::always(),
    )
    .await;
    assert_eq!(
        result.outcome,
        localpilot_core::ToolOutcome::ReportedFailure
    );
}

#[tokio::test]
async fn a_denied_call_is_a_malfunction_not_a_reported_failure() {
    let (_dir, ws) = workspace_with(&[]);
    let registry = ToolRegistry::with_builtins();
    let c = ctx(&ws, Interactivity::NonInteractive, false);
    let result = dispatch(
        &registry,
        "run_shell",
        json!({ "command": "echo hello" }),
        &c,
        &default_engine(),
        &ScriptedApprover::new(vec![false]),
    )
    .await;
    assert_eq!(result.outcome, localpilot_core::ToolOutcome::Unusable);
}

#[tokio::test]
async fn a_failing_command_reaches_the_model_as_status_error() {
    let (_dir, ws) = workspace_with(&[]);
    let registry = ToolRegistry::with_builtins();
    let c = ctx(&ws, Interactivity::NonInteractive, true);
    let result = dispatch(
        &registry,
        "run_shell",
        exit_command(1),
        &c,
        &bypass_engine(),
        &ScriptedApprover::always(),
    )
    .await;
    assert!(result
        .output
        .starts_with("tool: run_shell\nstatus: error\n"));
}

struct ErroringTool(String);

#[async_trait]
impl Tool for ErroringTool {
    fn name(&self) -> &str {
        "erroring"
    }
    fn description(&self) -> &str {
        "always fails"
    }
    fn schema(&self) -> serde_json::Value {
        json!({ "type": "object" })
    }
    fn effects(
        &self,
        _input: &serde_json::Value,
        _ctx: &ToolContext<'_>,
    ) -> Result<Vec<Effect>, ToolError> {
        Ok(Vec::new())
    }
    async fn invoke(
        &self,
        _input: serde_json::Value,
        _ctx: &ToolContext<'_>,
    ) -> Result<ToolOutput, ToolError> {
        Err(ToolError::Failed(self.0.clone()))
    }
}

#[tokio::test]
async fn a_tool_error_is_redacted_before_the_model_sees_it() {
    let secret = "sk-abcdefghijklmnopqrstuvwxyz0123";
    let (_dir, ws) = workspace_with(&[]);
    let mut registry = ToolRegistry::new();
    registry.register(Box::new(ErroringTool(format!(
        "request rejected for key {secret}"
    ))));
    let c = ctx(&ws, Interactivity::NonInteractive, true);
    let result = dispatch(
        &registry,
        "erroring",
        json!({}),
        &c,
        &bypass_engine(),
        &ScriptedApprover::always(),
    )
    .await;
    assert!(result.is_error());
    assert!(
        !result.output.contains(secret),
        "secret leaked: {}",
        result.output
    );
    assert!(result.output.contains("[REDACTED]"));
}

#[tokio::test]
async fn an_oversized_tool_error_is_bounded_with_the_truncation_note() {
    let (_dir, ws) = workspace_with(&[]);
    let mut registry = ToolRegistry::new();
    registry.register(Box::new(ErroringTool("x".repeat(64 * 1024))));
    let c = ctx(&ws, Interactivity::NonInteractive, true);
    let result = dispatch(
        &registry,
        "erroring",
        json!({}),
        &c,
        &bypass_engine(),
        &ScriptedApprover::always(),
    )
    .await;
    assert!(result.is_error());
    assert!(
        result.output.len() < 32 * 1024,
        "error output not bounded: {} bytes",
        result.output.len()
    );
    assert!(
        result.output.contains("output truncated"),
        "no truncation note"
    );
}

struct RefusingHost;

impl localpilot_tools::AgentHost for RefusingHost {
    fn available(&self) -> Vec<(String, String)> {
        vec![("researcher".to_string(), "reads things".to_string())]
    }
    fn run<'a>(
        &'a self,
        _agent: &'a str,
        _task: &'a str,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<String, String>> + Send + 'a>>
    {
        Box::pin(async { Err("the agent refused the task".to_string()) })
    }
}

#[tokio::test]
async fn a_refused_delegation_is_a_reported_failure_not_a_success() {
    let (_dir, ws) = workspace_with(&[]);
    let registry = ToolRegistry::with_builtins();
    let host = RefusingHost;
    let mut c = ctx(&ws, Interactivity::NonInteractive, true);
    c.agents = Some(&host);
    let result = dispatch(
        &registry,
        "delegate",
        json!({ "agent": "researcher", "task": "look something up" }),
        &c,
        &bypass_engine(),
        &ScriptedApprover::always(),
    )
    .await;
    // The status word must not contradict the text: nothing ran.
    assert_eq!(
        result.outcome,
        localpilot_core::ToolOutcome::ReportedFailure
    );
    assert!(
        result.output.contains("delegation did not run"),
        "{}",
        result.output
    );
}

#[tokio::test]
async fn delegation_without_a_host_is_a_success_with_direct_guidance() {
    let (_dir, ws) = workspace_with(&[]);
    let registry = ToolRegistry::with_builtins();
    let c = ctx(&ws, Interactivity::NonInteractive, true);
    let result = dispatch(
        &registry,
        "delegate",
        json!({ "agent": "researcher", "task": "look something up" }),
        &c,
        &bypass_engine(),
        &ScriptedApprover::always(),
    )
    .await;
    // No delegation surface configured is a fact about the session, not a
    // failure; the guidance is to do the work directly.
    assert_eq!(result.outcome, localpilot_core::ToolOutcome::Ok);
    assert!(
        result.output.contains("Do the work directly"),
        "{}",
        result.output
    );
}

fn readonly_engine(allowed: Vec<localpilot_sandbox::AllowedCommand>) -> PermissionEngine {
    PermissionEngine::new(Profile::ReadOnly, Vec::new()).with_allowed_commands(allowed)
}

/// `cargo --version`: a real program every test machine has, harmless to run,
/// and classified above read-only, so only the exact list can admit it.
fn cargo_version() -> (serde_json::Value, localpilot_sandbox::AllowedCommand) {
    let args = vec!["--version".to_string()];
    assert_ne!(
        localpilot_sandbox::classify("cargo", &args),
        localpilot_sandbox::CommandClass::ReadOnly,
        "the fixture must need the exact list to run"
    );
    (
        json!({ "program": "cargo", "args": args }),
        localpilot_sandbox::AllowedCommand {
            program: "cargo".to_string(),
            args_prefix: args,
        },
    )
}

#[tokio::test]
async fn readonly_denies_every_measured_write_path_even_when_the_user_would_approve() {
    // Bug it prevents: a pair navigator writing into a tree it does not own.
    // These are the write paths measured against every profile in LocalHub#190.
    let (dir, ws) = workspace_with(&[("f.txt", "alpha\n"), ("obsolete.txt", "x\n")]);
    let registry = ToolRegistry::with_builtins();
    let (_, cargo_entry) = cargo_version();
    let calls = [
        ("write_file", json!({ "path": "new.txt", "content": "x" })),
        ("write_file", json!({ "path": "f.txt", "content": "x" })),
        (
            "edit_file",
            json!({ "path": "f.txt", "old_text": "alpha", "new_text": "beta" }),
        ),
        (
            "replace_in_file",
            json!({ "path": "f.txt", "find": "alpha", "replace": "ALPHA" }),
        ),
        (
            "apply_patch",
            json!({ "operations": [{ "action": "delete", "path": "obsolete.txt" }] }),
        ),
        ("run_shell", json!({ "command": "echo x > out.txt" })),
        (
            "run_shell",
            json!({ "program": "git", "args": ["commit", "-am", "x"] }),
        ),
        (
            "run_shell",
            json!({ "program": "python", "args": ["-c", "open('out.txt','w')"] }),
        ),
        // The vetted program, but as free text or with a chained command: a
        // free-text `command` never matches the list.
        ("run_shell", json!({ "command": "cargo --version" })),
        (
            "run_shell",
            json!({ "command": "cargo --version && echo x > out.txt" }),
        ),
    ];
    for interactivity in [Interactivity::Interactive, Interactivity::NonInteractive] {
        let c = ctx(&ws, interactivity, true);
        for (tool, input) in &calls {
            let result = dispatch(
                &registry,
                tool,
                input.clone(),
                &c,
                &readonly_engine(vec![cargo_entry.clone()]),
                &ScriptedApprover::always(),
            )
            .await;
            assert!(result.is_error(), "{tool} {input} ran: {}", result.output);
            assert!(
                result.output.contains("permission denied"),
                "{}",
                result.output
            );
        }
    }
    assert_eq!(
        std::fs::read_to_string(dir.path().join("f.txt")).unwrap(),
        "alpha\n"
    );
    assert!(dir.path().join("obsolete.txt").exists());
    assert!(!dir.path().join("new.txt").exists());
    assert!(!dir.path().join("out.txt").exists());
}

#[tokio::test]
async fn readonly_names_the_command_list_when_it_denies_a_direct_command() {
    let (_dir, ws) = workspace_with(&[]);
    let registry = ToolRegistry::with_builtins();
    let (input, _) = cargo_version();
    let result = dispatch(
        &registry,
        "run_shell",
        input,
        &ctx(&ws, Interactivity::NonInteractive, true),
        &readonly_engine(Vec::new()),
        &ScriptedApprover::always(),
    )
    .await;
    assert!(result.is_error());
    assert!(
        result
            .output
            .contains("`cargo` is not in permissions.allow_commands, and the readonly profile denies every command above read-only."),
        "{}",
        result.output
    );
}

#[tokio::test]
async fn a_vetted_command_runs_headless_under_readonly_with_no_approver() {
    // The entry is the user's advance confirmation: the irreversible-tool
    // confirmation must not turn it back into a headless denial.
    let (_dir, ws) = workspace_with(&[]);
    let registry = ToolRegistry::with_builtins();
    let (input, entry) = cargo_version();
    let result = dispatch(
        &registry,
        "run_shell",
        input,
        &ctx(&ws, Interactivity::NonInteractive, true),
        &readonly_engine(vec![entry]),
        &ScriptedApprover::new(Vec::new()),
    )
    .await;
    assert!(!result.is_error(), "{}", result.output);
    assert!(result.output.contains("cargo"), "{}", result.output);
}

#[tokio::test]
async fn a_vetted_command_keeps_the_untrusted_and_incognito_floors() {
    let (_dir, ws) = workspace_with(&[]);
    let registry = ToolRegistry::with_builtins();
    let (input, entry) = cargo_version();

    // Untrusted and interactive: the user is asked, and a refusal stands.
    let asked = dispatch(
        &registry,
        "run_shell",
        input.clone(),
        &ctx(&ws, Interactivity::Interactive, false),
        &readonly_engine(vec![entry.clone()]),
        &ScriptedApprover::new(vec![false]),
    )
    .await;
    assert!(asked.is_error(), "{}", asked.output);
    // The grant exists, so the message names what stopped it instead of
    // steering the user to add the grant again.
    assert!(
        asked
            .output
            .contains("`cargo` is in permissions.allow_commands, but the workspace is not trusted"),
        "{}",
        asked.output
    );

    // Untrusted and headless: nobody can be asked, so it is denied.
    let headless = dispatch(
        &registry,
        "run_shell",
        input.clone(),
        &ctx(&ws, Interactivity::NonInteractive, false),
        &readonly_engine(vec![entry.clone()]),
        &ScriptedApprover::always(),
    )
    .await;
    assert!(headless.is_error(), "{}", headless.output);
    assert!(
        headless
            .output
            .contains("is in permissions.allow_commands, but the workspace is not trusted"),
        "{}",
        headless.output
    );

    // Incognito and headless: denied even in a trusted workspace.
    let incognito = dispatch(
        &registry,
        "run_shell",
        input,
        &ctx(&ws, Interactivity::NonInteractive, true),
        &readonly_engine(vec![entry]).with_incognito(true),
        &ScriptedApprover::always(),
    )
    .await;
    assert!(incognito.is_error(), "{}", incognito.output);
    assert!(
        incognito
            .output
            .contains("is in permissions.allow_commands, but an incognito session"),
        "{}",
        incognito.output
    );
    assert!(
        !incognito.output.contains("is not in"),
        "{}",
        incognito.output
    );
}

#[tokio::test]
async fn an_unvetted_irreversible_call_still_goes_to_the_approver() {
    // `echo` is read-only, so the engine allows it; `run_shell` is
    // irreversible, so the registry still asks, and the refusal stands.
    let (_dir, ws) = workspace_with(&[]);
    let registry = ToolRegistry::with_builtins();
    let (_, entry) = cargo_version();
    let engine =
        PermissionEngine::new(Profile::Default, Vec::new()).with_allowed_commands(vec![entry]);
    let result = dispatch(
        &registry,
        "run_shell",
        json!({ "command": "echo hello" }),
        &ctx(&ws, Interactivity::Interactive, true),
        &engine,
        &ScriptedApprover::new(vec![false]),
    )
    .await;
    assert!(result.is_error(), "{}", result.output);
    assert!(
        result.output.contains("permission denied"),
        "{}",
        result.output
    );
}

#[derive(Debug)]
struct FixedLease(localpilot_sandbox::LeaseState);

impl localpilot_sandbox::Lease for FixedLease {
    fn current(&self) -> localpilot_sandbox::LeaseState {
        self.0.clone()
    }
}

fn leased(profile: Profile, state: localpilot_sandbox::LeaseState) -> PermissionEngine {
    let (_, entry) = cargo_version();
    PermissionEngine::new(profile, Vec::new())
        .with_allowed_commands(vec![entry])
        .with_lease(std::sync::Arc::new(FixedLease(state)))
}

fn not_owner() -> localpilot_sandbox::LeaseState {
    localpilot_sandbox::LeaseState::Denied("owner=claude".to_string())
}

#[tokio::test]
async fn a_denied_lease_runs_only_the_listed_command_whatever_the_launch_profile() {
    // Bug it prevents: a navigator launched with bypass or unrestricted
    // either writing (the profile decided) or losing its vetted mailbox
    // command (the list was never consulted under those profiles).
    let (dir, ws) = workspace_with(&[("f.txt", "alpha\n")]);
    let registry = ToolRegistry::with_builtins();
    let (listed, _) = cargo_version();
    for profile in [
        Profile::Default,
        Profile::Relaxed,
        Profile::Bypass,
        Profile::Unrestricted,
    ] {
        let engine = leased(profile, not_owner());
        let ran = dispatch(
            &registry,
            "run_shell",
            listed.clone(),
            &ctx(&ws, Interactivity::NonInteractive, true),
            &engine,
            &ScriptedApprover::new(Vec::new()),
        )
        .await;
        assert!(!ran.is_error(), "{profile:?}: {}", ran.output);

        let untrusted = dispatch(
            &registry,
            "run_shell",
            listed.clone(),
            &ctx(&ws, Interactivity::NonInteractive, false),
            &engine,
            &ScriptedApprover::always(),
        )
        .await;
        assert!(untrusted.is_error(), "{profile:?}: {}", untrusted.output);

        for (tool, input) in [
            ("write_file", json!({ "path": "f.txt", "content": "x" })),
            (
                "apply_patch",
                json!({ "operations": [{ "action": "create", "path": "n.txt", "content": "x" }] }),
            ),
            ("run_shell", json!({ "command": "echo x > out.txt" })),
            (
                "run_shell",
                json!({ "program": "git", "args": ["commit", "-am", "x"] }),
            ),
        ] {
            let result = dispatch(
                &registry,
                tool,
                input.clone(),
                &ctx(&ws, Interactivity::Interactive, true),
                &engine,
                &ScriptedApprover::always(),
            )
            .await;
            assert!(
                result.is_error(),
                "{profile:?} {tool} {input}: {}",
                result.output
            );
            assert!(
                result
                    .output
                    .contains("does not let this participant write (owner=claude)"),
                "{}",
                result.output
            );
        }
    }
    assert_eq!(
        std::fs::read_to_string(dir.path().join("f.txt")).unwrap(),
        "alpha\n"
    );
    assert!(!dir.path().join("n.txt").exists());
    assert!(!dir.path().join("out.txt").exists());
}

#[tokio::test]
async fn an_owner_lease_leaves_where_a_write_may_land_to_the_profile() {
    // The lease is authority, not containment: an out-of-workspace write is
    // decided exactly as it is without a lease, in every profile.
    let outside = tempfile::tempdir().unwrap();
    let (_dir, ws) = workspace_with(&[]);
    let registry = ToolRegistry::with_builtins();
    let owner = localpilot_sandbox::LeaseState::Owner;
    for profile in [
        Profile::Default,
        Profile::Relaxed,
        Profile::ReadOnly,
        Profile::Bypass,
        Profile::Unrestricted,
    ] {
        for interactivity in [Interactivity::Interactive, Interactivity::NonInteractive] {
            let mut outcomes = Vec::new();
            for engine in [
                leased(profile, owner.clone()),
                PermissionEngine::new(profile, Vec::new()),
            ] {
                let target = outside.path().join(format!(
                    "{profile:?}-{interactivity:?}-{}.txt",
                    outcomes.len()
                ));
                let result = dispatch(
                    &registry,
                    "write_file",
                    json!({ "path": target.to_string_lossy(), "content": "x" }),
                    &ctx(&ws, interactivity, true),
                    &engine,
                    &ScriptedApprover::new(vec![false]),
                )
                .await;
                outcomes.push((result.is_error(), target.exists()));
            }
            assert_eq!(outcomes[0], outcomes[1], "{profile:?} {interactivity:?}");
        }
    }
}
