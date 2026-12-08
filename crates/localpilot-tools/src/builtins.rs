//! The builtin tools.

use std::io::{BufRead as _, Read};
use std::path::{Path, PathBuf};
use std::time::Duration;

use async_trait::async_trait;
use localpilot_config::redact::contains_secret;
use localpilot_sandbox::{is_secret_like, CommandClass, Effect};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::Value;

use crate::contract::{
    Confirmation, ContentExpectation, Idempotency, PathEffectKind, Postcondition, Precondition,
    Reversibility, SideEffectClass, StatePredicate, ToolContract, VerificationMethod,
};
use crate::error::ToolError;
use crate::tool::{
    detail_preview, parse_input, schema_for, FileReadLimits, Tool, ToolContext, ToolOutput,
};
use crate::touch::{changed_range, FileTouch, LineRange, TouchOp};
use crate::web::{WebFetchRequest, WebSearchRequest};
use localpilot_core::{ToolImage, ToolOutcome};

/// Approval detail from a single string field of the input. Tools know their
/// own schema; this is a typed read, not cross-tool key-guessing.
fn string_field_detail(input: &Value, key: &str) -> String {
    input
        .get(key)
        .and_then(Value::as_str)
        .map(detail_preview)
        .unwrap_or_default()
}

// --- builtin contract fragments ---------------------------------------------

/// `write_file`/`edit_file`-style preconditions: the target must have been read
/// this session before it is overwritten (enforced only when it already exists).
const PRIOR_READ_PATH: &[Precondition] = &[Precondition::RequiresPriorRead { path_arg: "path" }];
/// `edit_file` can only operate on an existing target. Keep the optional
/// prior-read discipline alongside the always-on state requirement.
const EXISTING_PRIOR_READ_PATH: &[Precondition] = &[
    Precondition::State(StatePredicate::FileExists { path_arg: "path" }),
    Precondition::RequiresPriorRead { path_arg: "path" },
];
const PATH_EXISTS_AND_NON_EMPTY: &[Postcondition] = &[
    Postcondition::PathEffect {
        path_arg: "path",
        kind: PathEffectKind::Exists,
    },
    Postcondition::ConfirmRead {
        path_arg: "path",
        expect: ContentExpectation::NonEmpty,
    },
];
const PATH_MODIFIED_AND_NON_EMPTY: &[Postcondition] = &[
    Postcondition::PathEffect {
        path_arg: "path",
        kind: PathEffectKind::Modified,
    },
    Postcondition::ConfirmRead {
        path_arg: "path",
        expect: ContentExpectation::NonEmpty,
    },
];
const RESULT_STATUS: &[Postcondition] = &[Postcondition::ResultStatus];

/// A read-only tool's contract: no side effect, idempotent, its own status is
/// the postcondition.
fn read_only_contract(model_description: &'static str) -> ToolContract {
    ToolContract {
        model_description,
        side_effect: SideEffectClass::ReadOnly,
        reversibility: Reversibility::Reversible,
        idempotency: Idempotency::Idempotent,
        postconditions: RESULT_STATUS,
        verification: VerificationMethod::Postconditions,
        ..ToolContract::default()
    }
}

/// Approval detail for a `paths` array field, joined for display.
fn paths_detail(input: &Value, prefix: &str) -> String {
    let joined = input
        .get("paths")
        .and_then(Value::as_array)
        .map(|paths| {
            paths
                .iter()
                .filter_map(Value::as_str)
                .take(6)
                .collect::<Vec<_>>()
                .join(" ")
        })
        .unwrap_or_default();
    detail_preview(&format!("{prefix} {joined}"))
}

/// Cap on a typed host presentation before truncation. Model-facing text is
/// retained and bounded only at the registry seam.
pub(crate) const MAX_OUTPUT_BYTES: usize = 64 * 1024;

/// Soft cap on a single `write_file` payload. A write larger than this risks
/// being truncated in transit (an oversized tool call can arrive as malformed
/// JSON), so the tool refuses it and steers the model to split the work into
/// smaller files rather than emitting one giant file. Well above any normal
/// source file, so it only trips on the pathological single-huge-file path.
const MAX_WRITE_BYTES: usize = 64 * 1024;

/// Wrap a tool's full textual output. Bounding the model-visible view *and*
/// spilling the complete text to the retention store both happen once, at the
/// registry seam (`bound_output`) — so tools return their whole output here and
/// never lose data to a per-tool pre-truncation. A large result is retained in
/// full and paged back with `read_tool_output`; the model still only sees the
/// bounded view in context.
/// The touch for an in-place edit: the changed span where there is one, and the
/// whole file when the change cannot be localised.
fn edit_touch(path: &std::path::Path, before: &str, after: &str) -> FileTouch {
    match changed_range(before, after) {
        Some(lines) => FileTouch::ranged(path, TouchOp::Modified, lines),
        None => FileTouch::whole(path, TouchOp::Modified),
    }
}

pub(crate) fn cap(text: String) -> ToolOutput {
    ToolOutput::ok(text)
}

/// Read-back bound for a direct call outside the registry, which otherwise
/// passes its own context bound.
const READBACK_FALLBACK_BYTES: usize = 16 * 1024;

/// Says plainly that a requested start line lies past the end, so a model
/// asking for more gets a fact instead of an empty result it may retry.
fn past_end_note(start: usize, total: usize, what: &str) -> String {
    format!("[end of {what}] Line {start} is past the end: the {what} has {total} lines, so there is nothing more to read.")
}

/// One page of a retained output, bounded to `max_bytes` including its
/// continuation note. The full output stays retained, so the page loses
/// nothing: the note names the next `start_line`. The registry never bounds a
/// read-back again, so paging can never spill it under a new id.
fn bound_readback(
    id: &str,
    full: &str,
    start_line: Option<usize>,
    end_line: Option<usize>,
    max_bytes: usize,
) -> ToolOutput {
    if start_line.is_none() && end_line.is_none() && full.len() <= max_bytes {
        return ToolOutput::ok(full.to_string());
    }
    let total = full.lines().count();
    let first = start_line.unwrap_or(1).max(1);
    if first > total {
        return ToolOutput::ok(past_end_note(first, total, "output"));
    }
    let last = end_line.unwrap_or(total).min(total);
    let note = |shown_end: usize, cut: bool| {
        let mut arguments =
            serde_json::json!({ "id": id, "start_line": shown_end.saturating_add(1) });
        if let Some(end) = end_line {
            arguments["end_line"] = serde_json::json!(end);
        }
        let what = if cut {
            format!("Line {first} is longer than the {max_bytes}-byte bound; its start is shown (line cut)")
        } else {
            format!("Returned lines {first}–{shown_end} of {total}; the rest is still retained")
        };
        format!(
            "\n\n[bounded read-back] {what}. Retry with: {}",
            serde_json::json!({ "name": "read_tool_output", "arguments": arguments })
        )
    };
    let budget = max_bytes
        .saturating_sub(note(last, false).len().max(note(first, true).len()))
        .max(1);
    let mut page = String::new();
    let mut shown_end = first - 1;
    for line in full.lines().skip(first - 1).take(last + 1 - first) {
        let needed = line.len() + usize::from(!page.is_empty());
        if page.len() + needed > budget {
            break;
        }
        if !page.is_empty() {
            page.push('\n');
        }
        page.push_str(line);
        shown_end += 1;
    }
    let cut = shown_end < first;
    if cut {
        let line = full.lines().nth(first - 1).unwrap_or_default();
        let mut end = budget.min(line.len());
        while !line.is_char_boundary(end) {
            end -= 1;
        }
        page.push_str(&line[..end]);
        shown_end = first;
    }
    if shown_end < last || cut {
        page.push_str(&note(shown_end, cut));
    }
    ToolOutput::ok(page)
}

/// Heuristic: does this byte slice look like binary (non-text) data?
///
/// Inlining binary into a tool result is never useful to the model and can
/// poison the context — `String::from_utf8_lossy` keeps raw control bytes
/// verbatim, and a `.glb`/image/executable dumped as text has derailed local
/// models into degenerate loops. A single NUL byte is the strongest signal
/// (text never contains them); otherwise a high share of non-text control
/// bytes marks it binary. Only the head is sampled, and bytes `>= 0x80` are
/// never counted so valid UTF-8 text is not misclassified.
pub(crate) fn looks_binary(bytes: &[u8]) -> bool {
    if bytes.is_empty() {
        return false;
    }
    let sample = &bytes[..bytes.len().min(8192)];
    if sample.contains(&0) {
        return true;
    }
    let suspect = sample
        .iter()
        .filter(|&&b| matches!(b, 0x00..=0x08 | 0x0b | 0x0c | 0x0e..=0x1f))
        .count();
    suspect * 100 / sample.len() > 30
}

/// Stand-in shown to the model in place of binary content.
pub(crate) fn binary_placeholder(len: usize) -> String {
    format!("<binary data: {len} bytes, not shown>")
}

/// Windows `CREATE_NO_WINDOW`: the child gets its own console (with no
/// window) instead of attaching to the interactive TUI's console. A shared
/// console would let any child or grandchild read the console input buffer
/// via `CONIN$` — stealing keystrokes even with a null stdin — or re-cook the
/// shared console mode with `SetConsoleMode`, breaking raw mode and the
/// keyboard protocol out from under the TUI. Applied to every child spawned
/// while a session may own the terminal.
#[cfg(windows)]
pub(crate) const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub(crate) fn read_path_effect(ctx: &ToolContext<'_>, path: &Path) -> Effect {
    let secret_like = protected_path(ctx, path);
    if ctx.workspace.scratch_contains(path) {
        return Effect::ScratchPath {
            write: false,
            overwrite: false,
            secret_like,
        };
    }
    Effect::ReadPath {
        // Reads use the wider read scope (workspace + granted extra read
        // roots); writes below stay on the hard workspace boundary.
        inside_workspace: ctx.workspace.read_scoped(path),
        secret_like,
    }
}

pub(crate) fn write_path_effect(ctx: &ToolContext<'_>, path: &Path, overwrite: bool) -> Effect {
    let secret_like = protected_path(ctx, path);
    if ctx.workspace.scratch_contains(path) {
        return Effect::ScratchPath {
            write: true,
            overwrite,
            secret_like,
        };
    }
    Effect::WritePath {
        inside_workspace: ctx.workspace.contains(path),
        overwrite,
        secret_like,
    }
}

fn protected_path(ctx: &ToolContext<'_>, path: &Path) -> bool {
    is_secret_like(path)
        || ctx
            .workspace
            .normalize(path)
            .map_or(true, |target| is_secret_like(&target))
}

fn detect_newline(existing: &str) -> &'static str {
    if existing.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    }
}

fn apply_newline(content: &str, newline: &str) -> String {
    let normalized = content.replace("\r\n", "\n");
    if newline == "\n" {
        normalized
    } else {
        normalized.replace('\n', newline)
    }
}

/// Line-ending-insensitive matching base: CRLF→LF. The model emits an edit's
/// `old_text` with `\n`, but a file may be stored with `\r\n`; matching on the
/// normalized form lets an edit land on a CRLF file instead of failing "old_text
/// was not found" (which is what pushed the model to give up and rewrite whole
/// files). The file's original newline style is restored on write via
/// [`apply_newline`].
fn lf(s: &str) -> String {
    s.replace("\r\n", "\n")
}

/// Write a workspace file through the store's atomic primitive: an exclusively
/// created temporary name, flushed before the rename. The tool's own fixed
/// `<file>.tmp` used to overwrite and then delete a real file of that name.
fn atomic_write(path: &Path, bytes: &[u8]) -> Result<(), ToolError> {
    localpilot_store::atomic_write(path, bytes).map_err(|e| ToolError::Failed(e.to_string()))
}

// --- edit matching (shared by edit_file / multi_edit / apply_patch) ----------
//
// All three edit tools locate an exact, unique `old_text` and replace it once.
// They share one anchored matcher so a near-miss yields the same guiding error
// everywhere instead of three copy-pasted count-and-replace loops. The matcher
// is **anchored, never fuzzy**: an exact unique match first, then a single
// leading-indentation-tolerant rung that must *also* be unique, else it changes
// nothing and guides the model. There is no Levenshtein/best-guess rung — a
// wrong-location edit is far worse than a failed one.

/// A located, anchored replacement: the byte span of the LF-normalized haystack
/// to replace and the text to write there (re-indented to the file when the
/// match needed indentation tolerance).
#[derive(Debug)]
struct EditPlan {
    start: usize,
    end: usize,
    replacement: String,
}

/// Why an `old_text` could not be applied — carries what a guiding error needs.
#[derive(Debug)]
enum EditMiss {
    /// No exact match and no unique leading-indent-tolerant match.
    NotFound,
    /// The match (exact or tolerant) was not unique.
    Ambiguous { count: usize },
}

/// Locate `needle` in `haystack` (both already LF-normalized) for an anchored
/// replacement with `replacement`. Exact unique substring match first; on a
/// zero-count miss, one leading-indentation-tolerant rung that must be unique;
/// otherwise an [`EditMiss`]. Anchored, never a best-guess edit.
fn locate_edit(haystack: &str, needle: &str, replacement: &str) -> Result<EditPlan, EditMiss> {
    let exact: Vec<usize> = haystack.match_indices(needle).map(|(i, _)| i).collect();
    match exact.len() {
        1 => Ok(EditPlan {
            start: exact[0],
            end: exact[0] + needle.len(),
            replacement: replacement.to_string(),
        }),
        0 => tolerant_locate(haystack, needle, replacement),
        n => Err(EditMiss::Ambiguous { count: n }),
    }
}

/// Byte spans of each line in `text` (content only, excluding the `\n`); the span
/// end is the newline index, or the text length for the final line.
fn line_spans(text: &str) -> Vec<(usize, usize)> {
    let mut spans = Vec::new();
    let mut start = 0;
    for (i, b) in text.bytes().enumerate() {
        if b == b'\n' {
            spans.push((start, i));
            start = i + 1;
        }
    }
    spans.push((start, text.len()));
    spans
}

/// The content lines of `text`: split on `\n`, dropping the empty element a
/// trailing newline produces so `"a\nb\n"` is two lines, not three.
fn content_lines(text: &str) -> Vec<&str> {
    let mut lines: Vec<&str> = text.split('\n').collect();
    if text.ends_with('\n') {
        lines.pop();
    }
    lines
}

/// A leading-indentation-tolerant, anchored block match. The needle's content
/// lines, left-trimmed, must equal a *unique* contiguous run of the haystack's
/// content lines, and the indentation must differ by **one consistent whitespace
/// prefix across the whole block** (the file is the block uniformly re-indented,
/// or the needle is) — never a per-line guess. `replacement` is re-indented by
/// that prefix so the file's own indentation is preserved. Only the matched
/// content lines are replaced; the surrounding newlines are left intact.
fn tolerant_locate(haystack: &str, needle: &str, replacement: &str) -> Result<EditPlan, EditMiss> {
    let h_spans = line_spans(haystack);
    let n_lines = content_lines(needle);
    let k = n_lines.len();
    if k == 0 || k > h_spans.len() {
        return Err(EditMiss::NotFound);
    }
    let mut hit: Option<(usize, String)> = None;
    let mut count = 0usize;
    for i in 0..=(h_spans.len() - k) {
        let h_block: Vec<&str> = (0..k)
            .map(|j| &haystack[h_spans[i + j].0..h_spans[i + j].1])
            .collect();
        if let Some(reindented) = block_matches(&h_block, &n_lines, replacement) {
            count += 1;
            if hit.is_none() {
                hit = Some((i, reindented));
            }
        }
    }
    match (count, hit) {
        (1, Some((i, replacement))) => Ok(EditPlan {
            start: h_spans[i].0,
            end: h_spans[i + k - 1].1,
            replacement,
        }),
        (0, _) => Err(EditMiss::NotFound),
        (n, _) => Err(EditMiss::Ambiguous { count: n }),
    }
}

/// Whether a haystack block matches the needle lines under the uniform-indent
/// rule; on a match, the re-indented replacement. Blank lines match any blank
/// line. Returns `None` (no match) when content differs or the indentation
/// difference is not one consistent whitespace prefix across the block.
fn block_matches(h_block: &[&str], n_lines: &[&str], replacement: &str) -> Option<String> {
    let mut delta: Option<(String, bool)> = None;
    for (h, n) in h_block.iter().zip(n_lines.iter()) {
        let hb = h.trim_start();
        let nb = n.trim_start();
        if hb.is_empty() && nb.is_empty() {
            continue; // both blank — matches, contributes no indentation constraint
        }
        if hb.is_empty() != nb.is_empty() || hb != nb {
            return None; // content differs beyond leading indentation
        }
        let h_indent = &h[..h.len() - hb.len()];
        let n_indent = &n[..n.len() - nb.len()];
        let rel = indent_delta(h_indent, n_indent)?;
        match &delta {
            None => delta = Some(rel),
            Some(prev) if *prev != rel => return None, // not a uniform shift
            Some(_) => {}
        }
    }
    let (pad, add) = delta.unwrap_or_else(|| (String::new(), true));
    Some(reindent(replacement, &pad, add))
}

/// The uniform whitespace shift between a file line's indent and a needle line's
/// indent: `(pad, add)` where `add` means "prepend `pad` to the replacement"
/// (the file is more indented) and `!add` means "strip `pad`" (the needle is more
/// indented). `None` when neither indent is a prefix of the other (e.g. tabs vs
/// spaces) — an incompatible difference the tolerant rung must not guess through.
fn indent_delta(h_indent: &str, n_indent: &str) -> Option<(String, bool)> {
    if let Some(extra) = h_indent.strip_prefix(n_indent) {
        return Some((extra.to_string(), true));
    }
    n_indent
        .strip_prefix(h_indent)
        .map(|extra| (extra.to_string(), false))
}

/// Re-indent each content line of `replacement` by `pad`: prepend it when `add`,
/// strip it otherwise. Blank lines are left untouched (never padded into trailing
/// whitespace). An empty `pad` returns the text unchanged.
fn reindent(replacement: &str, pad: &str, add: bool) -> String {
    if pad.is_empty() {
        return replacement.to_string();
    }
    let mut out = String::new();
    for (idx, line) in content_lines(replacement).iter().enumerate() {
        if idx > 0 {
            out.push('\n');
        }
        if line.trim().is_empty() {
            out.push_str(line);
        } else if add {
            out.push_str(pad);
            out.push_str(line);
        } else {
            out.push_str(line.strip_prefix(pad).unwrap_or(line));
        }
    }
    out
}

/// Build a guiding error for an edit that did not apply: the match count plus
/// "add surrounding context" for an ambiguous match, or the nearest existing
/// block + a re-read/stale hint for a not-found one. `location` names the failing
/// edit (a path, or `edit N (path)`, or `operation N … hunk M`).
fn edit_miss_error(location: &str, haystack: &str, needle: &str, miss: &EditMiss) -> ToolError {
    match miss {
        EditMiss::Ambiguous { count } => ToolError::Failed(format!(
            "{location}: ambiguous edit — old_text matches {count} times; include more \
             surrounding context so it matches exactly once (or use replace_in_file to \
             change every occurrence)."
        )),
        EditMiss::NotFound => ToolError::Failed(format!(
            "{location}: old_text was not found. {} Re-read the file before editing — its \
             contents may have changed since your last read; the text must match the file \
             (whitespace/indentation aside).",
            nearest_block_hint(haystack, needle)
        )),
    }
}

/// A pointer to the closest existing line for a not-found edit: the line number
/// of the first haystack line whose trimmed content equals the needle's first
/// non-blank trimmed line, or a note that none was close.
fn nearest_block_hint(haystack: &str, needle: &str) -> String {
    let Some(first) = content_lines(needle)
        .into_iter()
        .find(|l| !l.trim().is_empty())
    else {
        return "The old_text has no content.".to_string();
    };
    let target = first.trim();
    for (idx, line) in haystack.split('\n').enumerate() {
        if line.trim() == target {
            return format!(
                "The closest matching line is line {} (`{}`).",
                idx + 1,
                cap_line(line.trim())
            );
        }
    }
    "No closely matching line was found.".to_string()
}

/// Truncate a single line to a readable length on a char boundary for an error.
fn cap_line(line: &str) -> String {
    const MAX: usize = 80;
    if line.len() <= MAX {
        return line.to_string();
    }
    let mut end = MAX;
    while !line.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…", &line[..end])
}

/// Reject a degenerate edit before matching: an empty `old_text` (which would
/// match everywhere) or an `old_text` identical to `new_text` (a no-op write).
/// `location` names the failing edit for a multi-edit/patch batch.
fn validate_edit(location: &str, needle: &str, replacement: &str) -> Result<(), ToolError> {
    if needle.is_empty() {
        return Err(ToolError::InvalidInput(format!(
            "{location}: old_text must not be empty"
        )));
    }
    if needle == replacement {
        return Err(ToolError::InvalidInput(format!(
            "{location}: old_text and new_text are identical; the edit would change nothing"
        )));
    }
    Ok(())
}

/// Apply an [`EditPlan`] to `haystack`, returning the new (still LF-normalized)
/// content. Splices the replacement into the matched span without disturbing the
/// rest of the file.
fn apply_plan(haystack: &str, plan: &EditPlan) -> String {
    format!(
        "{}{}{}",
        &haystack[..plan.start],
        plan.replacement,
        &haystack[plan.end..]
    )
}

// --- read_file --------------------------------------------------------------

#[derive(Debug, Deserialize, JsonSchema)]
struct ReadImageInput {
    /// Workspace-relative or absolute path to an image.
    #[schemars(schema_with = "crate::schema_intent::path_string")]
    path: String,
}

/// Read a local image for a vision-capable model.
pub struct ReadImage;

#[async_trait]
impl Tool for ReadImage {
    fn name(&self) -> &'static str {
        "read_image"
    }
    fn contract(&self) -> ToolContract {
        read_only_contract("Inspect an image file from the workspace.")
    }
    fn approval_detail(&self, input: &Value) -> String {
        string_field_detail(input, "path")
    }
    fn description(&self) -> &'static str {
        "Inspect a PNG, JPEG, WebP or GIF image by path with a vision-capable model."
    }
    fn schema(&self) -> Value {
        schema_for::<ReadImageInput>()
    }
    fn effects(&self, input: &Value, ctx: &ToolContext<'_>) -> Result<Vec<Effect>, ToolError> {
        let input: ReadImageInput = parse_input(input)?;
        Ok(vec![read_path_effect(ctx, Path::new(&input.path))])
    }
    async fn invoke(&self, input: Value, ctx: &ToolContext<'_>) -> Result<ToolOutput, ToolError> {
        let input: ReadImageInput = parse_input(&input)?;
        let path = ctx.workspace.normalize(Path::new(&input.path))?;
        let loaded = crate::image::load_image_file(&path).map_err(|error| match error {
            crate::image::ImageLoadError::TooLarge => ToolError::Failed(format!(
                "{}: image exceeds the 5 MiB encoded limit",
                path.display()
            )),
            crate::image::ImageLoadError::Unsupported => ToolError::Failed(format!(
                "{}: unsupported image content (expected PNG, JPEG, WebP or GIF)",
                path.display()
            )),
            crate::image::ImageLoadError::Unreadable(reason) => {
                ToolError::Failed(format!("{}: {reason}", path.display()))
            }
        })?;
        Ok(ToolOutput::ok(format!(
            "opened image {} ({} bytes, {})",
            path.display(),
            loaded.byte_len,
            loaded.media_type
        ))
        .with_image(ToolImage {
            media_type: loaded.media_type.to_string(),
            data: loaded.data,
        })
        .touching(FileTouch::whole(&path, TouchOp::Read)))
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
struct ReadFileInput {
    /// Workspace-relative or absolute path to read.
    #[schemars(schema_with = "crate::schema_intent::path_string")]
    path: String,
    /// First line to include (1-based, inclusive).
    #[serde(default)]
    #[schemars(schema_with = "crate::schema_intent::line_range")]
    start_line: Option<usize>,
    /// Last line to include (1-based, inclusive).
    #[serde(default)]
    #[schemars(schema_with = "crate::schema_intent::line_range")]
    end_line: Option<usize>,
}

pub struct ReadFile;

#[async_trait]
impl Tool for ReadFile {
    fn name(&self) -> &'static str {
        "read_file"
    }
    fn contract(&self) -> ToolContract {
        read_only_contract("Read a file's contents from the workspace.")
    }
    fn approval_detail(&self, input: &Value) -> String {
        string_field_detail(input, "path")
    }
    fn description(&self) -> &'static str {
        "Read UTF-8 text from a file in the workspace, optionally a line range."
    }
    fn schema(&self) -> Value {
        schema_for::<ReadFileInput>()
    }
    fn effects(&self, input: &Value, ctx: &ToolContext<'_>) -> Result<Vec<Effect>, ToolError> {
        let input: ReadFileInput = parse_input(input)?;
        Ok(vec![read_path_effect(ctx, Path::new(&input.path))])
    }
    async fn invoke(&self, input: Value, ctx: &ToolContext<'_>) -> Result<ToolOutput, ToolError> {
        self.invoke_with_file_read_limits(input, ctx, None).await
    }
    async fn invoke_with_file_read_limits(
        &self,
        input: Value,
        ctx: &ToolContext<'_>,
        limits: Option<FileReadLimits>,
    ) -> Result<ToolOutput, ToolError> {
        let hint =
            limits.map(|limits| crate::bounded_read_hint("read_file", &input, limits.max_lines));
        let original_input = input;
        let mut input: ReadFileInput = parse_input(&original_input)?;
        let path = ctx.workspace.normalize(Path::new(&input.path))?;
        // A read without an end line, or with one wider than the read limit, is
        // served as one bounded page that starts at the requested line.
        let page_limits = limits.filter(|limits| {
            input.end_line.is_none_or(|end| {
                end.saturating_sub(input.start_line.unwrap_or(1).max(1) - 1) > limits.max_lines
            })
        });
        if let Some(limits) = page_limits {
            return bounded_page(&path, &input, &original_input, limits);
        }
        let limits = limits.filter(|_| input.end_line.is_none());
        let refusal = || {
            ToolError::WorkEnvelope(
                format!("work envelope: request an explicit start_line/end_line page within the read limit. {}", hint.as_deref().unwrap_or_default()),
            )
        };
        let mut byte_limited = false;
        let mut bytes = if let Some(limits) = limits {
            let file = std::fs::File::open(&path)
                .map_err(|e| ToolError::Failed(format!("{}: {e}", path.display())))?;
            let mut bytes = Vec::new();
            file.take((limits.max_bytes as u64).saturating_add(1))
                .read_to_end(&mut bytes)
                .map_err(|e| ToolError::Failed(format!("{}: {e}", path.display())))?;
            if bytes.len() > limits.max_bytes {
                byte_limited = true;
                bytes.truncate(limits.max_bytes);
            }
            bytes
        } else {
            std::fs::read(&path)
                .map_err(|e| ToolError::Failed(format!("{}: {e}", path.display())))?
        };
        // Refuse to inline binary: emit a short placeholder instead of dumping
        // lossy bytes that waste context and can derail the model.
        if looks_binary(&bytes) {
            let placeholder = if byte_limited {
                format!(
                    "<binary data: bounded {}-byte prefix, not shown>",
                    bytes.len()
                )
            } else {
                binary_placeholder(bytes.len())
            };
            return Ok(cap(placeholder));
        }
        // A byte-bounded prefix may end inside a line or UTF-8 code point.
        // Only complete lines belong to a page; the next call retries the rest.
        if byte_limited {
            let Some(last_newline) = bytes.iter().rposition(|&byte| byte == b'\n') else {
                return Err(refusal());
            };
            bytes.truncate(last_newline + 1);
        }
        let text = String::from_utf8(bytes)
            .map_err(|e| ToolError::Failed(format!("{}: {e}", path.display())))?;
        let total = text.lines().count();
        if let Some(start) = input
            .start_line
            .map(|start| start.max(1))
            .filter(|start| *start > total && !byte_limited)
        {
            return Ok(cap(past_end_note(start, total, "file")));
        }
        let mut continuation = None;
        if let Some(limits) = limits {
            let start = input.start_line.unwrap_or(1).max(1);
            let available = total.saturating_sub(start - 1);
            let returned = available.min(limits.max_lines);
            if byte_limited || available > returned {
                if returned == 0 {
                    return Err(refusal());
                }
                let end = start.saturating_add(returned - 1);
                input.start_line = Some(start);
                input.end_line = Some(end);
                let mut next = original_input;
                next["start_line"] = serde_json::json!(end.saturating_add(1));
                continuation = Some(format!(
                    "\n\n[bounded read] Returned lines {start}–{end}; more content remains. {}",
                    crate::bounded_read_hint("read_file", &next, limits.max_lines)
                ));
            }
        }
        let selected = match (input.start_line, input.end_line) {
            (None, None) => text,
            (start, end) => {
                let start = start.unwrap_or(1).max(1);
                let end = end.unwrap_or(usize::MAX);
                text.lines()
                    .enumerate()
                    .filter(|(i, _)| {
                        let line = i + 1;
                        line >= start && line <= end
                    })
                    .map(|(_, l)| l)
                    .collect::<Vec<_>>()
                    .join("\n")
            }
        };
        if limits.is_some_and(|limits| selected.lines().count() > limits.max_lines) {
            return Err(refusal());
        }
        // The read side is recorded too, with the range that was actually read.
        // Whether a prior *reader* is told its ground moved is a policy decision
        // taken where the index lives — not one settled here by staying silent.
        let touch = match (input.start_line, input.end_line) {
            (None, None) => FileTouch::whole(&path, TouchOp::Read),
            (start, end) => FileTouch::ranged(
                &path,
                TouchOp::Read,
                LineRange::new(
                    u32::try_from(start.unwrap_or(1).max(1)).unwrap_or(u32::MAX),
                    u32::try_from(end.unwrap_or(total.max(1))).unwrap_or(u32::MAX),
                ),
            ),
        };
        let output = match continuation {
            Some(next) => selected + &next,
            None => selected,
        };
        Ok(cap(output).touching(touch))
    }
}

/// One bounded page of a file, read from the requested line on.
///
/// The page ends at the read limit's line count, at the end of the requested
/// range, or when the next line would pass the byte budget, whichever comes
/// first; it always makes progress, so a line longer than the budget is
/// served cut. When more remains the output names the next page. Reading
/// starts at the requested line (earlier lines are skipped, not returned), so
/// a page deep in a file larger than the byte budget is as readable as the
/// first one.
fn bounded_page(
    path: &Path,
    input: &ReadFileInput,
    original_input: &Value,
    limits: FileReadLimits,
) -> Result<ToolOutput, ToolError> {
    let failed = |e: std::io::Error| ToolError::Failed(format!("{}: {e}", path.display()));
    let max_lines = limits.max_lines.max(1);
    let start = input.start_line.unwrap_or(1).max(1);
    let page_end = start.saturating_add(max_lines - 1);
    let last_wanted = input.end_line.map_or(page_end, |end| end.min(page_end));
    let continuation_note = |end: usize, cut: bool| {
        let mut next = original_input.clone();
        next["start_line"] = serde_json::json!(end.saturating_add(1));
        if next.get("end_line").is_some() {
            next.as_object_mut().map(|object| object.remove("end_line"));
        }
        let hint = crate::bounded_read_hint("read_file", &next, max_lines);
        if cut {
            format!(
                "\n\n[bounded read] Line {start} is longer than the {}-byte read limit; its start is shown (line cut). {hint}",
                limits.max_bytes
            )
        } else {
            format!("\n\n[bounded read] Returned lines {start}–{end}; more content remains. {hint}")
        }
    };
    // The page and its continuation note fit the context bound together, so a
    // full page is never cut and spilled after the fact.
    let reserve = continuation_note(last_wanted, false)
        .len()
        .max(continuation_note(start, true).len());
    let max_bytes = limits
        .max_bytes
        .min(limits.output_bytes.saturating_sub(reserve))
        .max(1);
    let mut sample = Vec::new();
    std::fs::File::open(path)
        .map_err(failed)?
        .take(8192)
        .read_to_end(&mut sample)
        .map_err(failed)?;
    if looks_binary(&sample) {
        return Ok(cap(binary_placeholder(
            std::fs::metadata(path).map_or(sample.len(), |m| {
                usize::try_from(m.len()).unwrap_or(usize::MAX)
            }),
        )));
    }
    let mut reader = std::io::BufReader::new(std::fs::File::open(path).map_err(failed)?);
    let mut line = Vec::new();
    for skipped in 1..start {
        line.clear();
        if reader.read_until(b'\n', &mut line).map_err(failed)? == 0 {
            return Ok(cap(past_end_note(start, skipped - 1, "file")));
        }
    }
    let mut page: Vec<u8> = Vec::new();
    let mut returned = 0usize;
    let mut cut = false;
    let mut more = false;
    loop {
        line.clear();
        let read = reader.read_until(b'\n', &mut line).map_err(failed)?;
        if read == 0 {
            break;
        }
        let number = start + returned;
        if number > last_wanted {
            more = true;
            break;
        }
        if page.len() + line.len() > max_bytes {
            if returned == 0 {
                // One line passes the whole budget: serve its head so the
                // read still moves on, at a character boundary.
                let mut end = max_bytes.min(line.len());
                while end > 0 && std::str::from_utf8(&line[..end]).is_err() && line.len() > end {
                    end -= 1;
                }
                page.extend_from_slice(&line[..end]);
                returned = 1;
                cut = true;
                more = true;
            } else {
                more = true;
            }
            break;
        }
        page.extend_from_slice(&line);
        returned += 1;
    }
    if returned == 0 {
        return Ok(cap(if input.start_line.is_some() {
            past_end_note(start, start - 1, "file")
        } else {
            String::new()
        }));
    }
    let end = start + returned - 1;
    let text = String::from_utf8(page)
        .map_err(|e| ToolError::Failed(format!("{}: {e}", path.display())))?;
    let selected = if input.start_line.is_none() && input.end_line.is_none() && !more {
        text
    } else {
        text.lines().collect::<Vec<_>>().join("\n")
    };
    let continuation = more.then(|| continuation_note(end, cut));
    let touch = if input.start_line.is_none() && input.end_line.is_none() && !more {
        FileTouch::whole(path, TouchOp::Read)
    } else {
        FileTouch::ranged(
            path,
            TouchOp::Read,
            LineRange::new(
                u32::try_from(start).unwrap_or(u32::MAX),
                u32::try_from(end).unwrap_or(u32::MAX),
            ),
        )
    };
    let output = match continuation {
        Some(note) => selected + &note,
        None => selected,
    };
    Ok(cap(output).touching(touch))
}

// --- write_file -------------------------------------------------------------

#[derive(Debug, Deserialize, JsonSchema)]
struct WriteFileInput {
    /// Path to write within the workspace.
    #[schemars(schema_with = "crate::schema_intent::path_string")]
    path: String,
    /// File contents.
    #[schemars(schema_with = "crate::schema_intent::file_content_string")]
    content: String,
    /// Allow replacing an existing file. Defaults to true (overwrite is gated by
    /// the permission engine).
    #[serde(default)]
    overwrite: Option<bool>,
}

pub struct WriteFile;

#[async_trait]
impl Tool for WriteFile {
    fn name(&self) -> &'static str {
        "write_file"
    }
    fn contract(&self) -> ToolContract {
        ToolContract {
            model_description: "Create or overwrite a workspace file with exact content.",
            side_effect: SideEffectClass::ProjectWrite,
            reversibility: Reversibility::ReversibleWithArtifact,
            idempotency: Idempotency::Idempotent,
            preconditions: PRIOR_READ_PATH,
            postconditions: PATH_EXISTS_AND_NON_EMPTY,
            verification: VerificationMethod::ReadBack { tool: "read_file" },
            ..ToolContract::default()
        }
    }
    fn approval_detail(&self, input: &Value) -> String {
        string_field_detail(input, "path")
    }
    fn description(&self) -> &'static str {
        "Create or replace a file in the workspace, preserving newline style."
    }
    fn schema(&self) -> Value {
        schema_for::<WriteFileInput>()
    }
    fn effects(&self, input: &Value, ctx: &ToolContext<'_>) -> Result<Vec<Effect>, ToolError> {
        let input: WriteFileInput = parse_input(input)?;
        let path = Path::new(&input.path);
        let overwrite = ctx
            .workspace
            .normalize(path)
            .map(|p| p.exists())
            .unwrap_or(false);
        Ok(vec![write_path_effect(ctx, path, overwrite)])
    }
    async fn invoke(&self, input: Value, ctx: &ToolContext<'_>) -> Result<ToolOutput, ToolError> {
        let input: WriteFileInput = parse_input(&input)?;
        if input.content.len() > MAX_WRITE_BYTES {
            return Err(ToolError::InvalidInput(format!(
                "content is {} bytes, over the {MAX_WRITE_BYTES}-byte single-write limit — a write \
                 this large risks being truncated in transit. Split the work into several smaller, \
                 modular files instead of one huge file, or create the file with `write_file` and \
                 add the rest with `append_file`.",
                input.content.len()
            )));
        }
        let path = ctx.workspace.normalize(Path::new(&input.path))?;
        // Existence is checked on the path itself: a non-UTF-8 (binary) file
        // fails `read_to_string` but must still refuse an overwrite=false
        // write. The lossy read is used only for newline detection.
        if path.exists() && input.overwrite == Some(false) {
            return Err(ToolError::Failed(format!(
                "{} exists and overwrite is false",
                path.display()
            )));
        }
        let existing = std::fs::read_to_string(&path).ok();
        let newline = existing.as_deref().map_or("\n", detect_newline);
        let body = apply_newline(&input.content, newline);
        atomic_write(&path, body.as_bytes())?;
        // A whole-file write is reported without a range on purpose: it is in
        // the way of every other edit to that file, and pretending otherwise
        // would hide exactly the collision worth catching.
        Ok(
            ToolOutput::ok(format!("wrote {} bytes to {}", body.len(), path.display()))
                .touching(FileTouch::whole(&path, TouchOp::Wrote)),
        )
    }
}

// --- append_file ------------------------------------------------------------

#[derive(Debug, Deserialize, JsonSchema)]
struct AppendFileInput {
    /// Path to append to within the workspace.
    #[schemars(schema_with = "crate::schema_intent::path_string")]
    path: String,
    /// Content to append to the end of the file.
    #[schemars(schema_with = "crate::schema_intent::file_content_string")]
    content: String,
}

pub struct AppendFile;

#[async_trait]
impl Tool for AppendFile {
    fn name(&self) -> &'static str {
        "append_file"
    }
    fn contract(&self) -> ToolContract {
        ToolContract {
            model_description:
                "Append content to the end of a workspace file, creating it if absent.",
            side_effect: SideEffectClass::ProjectWrite,
            reversibility: Reversibility::ReversibleWithArtifact,
            // Re-running an append adds the content again, so it is not idempotent
            // (unlike write_file, which overwrites).
            idempotency: Idempotency::NonIdempotent,
            preconditions: PRIOR_READ_PATH,
            postconditions: PATH_EXISTS_AND_NON_EMPTY,
            verification: VerificationMethod::ReadBack { tool: "read_file" },
            ..ToolContract::default()
        }
    }
    fn approval_detail(&self, input: &Value) -> String {
        string_field_detail(input, "path")
    }
    fn description(&self) -> &'static str {
        "Append to the end of a workspace file (creating it if needed), preserving newline style. Use to write a large file in pieces."
    }
    fn schema(&self) -> Value {
        schema_for::<AppendFileInput>()
    }
    fn effects(&self, input: &Value, ctx: &ToolContext<'_>) -> Result<Vec<Effect>, ToolError> {
        let input: AppendFileInput = parse_input(input)?;
        let path = Path::new(&input.path);
        let overwrite = ctx
            .workspace
            .normalize(path)
            .map(|p| p.exists())
            .unwrap_or(false);
        Ok(vec![write_path_effect(ctx, path, overwrite)])
    }
    async fn invoke(&self, input: Value, ctx: &ToolContext<'_>) -> Result<ToolOutput, ToolError> {
        let input: AppendFileInput = parse_input(&input)?;
        let path = ctx.workspace.normalize(Path::new(&input.path))?;
        let existing = std::fs::read_to_string(&path).ok();
        // A file that exists but is not valid UTF-8 (binary) reads as `None`;
        // appending text would clobber it, so refuse rather than overwrite.
        if existing.is_none() && path.exists() {
            return Err(ToolError::Failed(format!(
                "{} is not a UTF-8 text file; cannot append",
                path.display()
            )));
        }
        // Match the file's newline style (default LF for a new file) so a
        // chunked write stays consistent across appends and platforms.
        let newline = existing.as_deref().map_or("\n", detect_newline);
        let addition = apply_newline(&input.content, newline);
        // Kept for the touch range: the append consumes `existing`, and the
        // changed span is the difference between what was there and what is now.
        let before = existing.clone().unwrap_or_default();
        let body = match existing {
            Some(mut current) => {
                current.push_str(&addition);
                current
            }
            None => addition.clone(),
        };
        atomic_write(&path, body.as_bytes())?;
        let touch = edit_touch(&path, &before, &body);
        Ok(ToolOutput::ok(format!(
            "appended {} bytes to {}",
            addition.len(),
            path.display()
        ))
        .touching(touch))
    }
}

// --- edit_file --------------------------------------------------------------

#[derive(Debug, Deserialize, JsonSchema)]
struct EditFileInput {
    /// Path to edit within the workspace.
    #[schemars(schema_with = "crate::schema_intent::path_string")]
    path: String,
    /// Exact text to replace; must match exactly once.
    #[schemars(schema_with = "crate::schema_intent::file_content_string")]
    old_text: String,
    /// Replacement text.
    #[schemars(schema_with = "crate::schema_intent::file_content_string")]
    new_text: String,
}

pub struct EditFile;

#[async_trait]
impl Tool for EditFile {
    fn name(&self) -> &'static str {
        "edit_file"
    }
    fn contract(&self) -> ToolContract {
        ToolContract {
            model_description: "Replace an exact span of text in an existing file.",
            side_effect: SideEffectClass::ProjectWrite,
            reversibility: Reversibility::ReversibleWithArtifact,
            idempotency: Idempotency::NonIdempotent,
            preconditions: EXISTING_PRIOR_READ_PATH,
            postconditions: PATH_MODIFIED_AND_NON_EMPTY,
            verification: VerificationMethod::ReadBack { tool: "read_file" },
            ..ToolContract::default()
        }
    }
    fn approval_detail(&self, input: &Value) -> String {
        string_field_detail(input, "path")
    }
    fn description(&self) -> &'static str {
        "Replace an exact, unique snippet in a workspace file; rejects ambiguous edits."
    }
    fn schema(&self) -> Value {
        schema_for::<EditFileInput>()
    }
    fn effects(&self, input: &Value, ctx: &ToolContext<'_>) -> Result<Vec<Effect>, ToolError> {
        let input: EditFileInput = parse_input(input)?;
        Ok(vec![write_path_effect(ctx, Path::new(&input.path), true)])
    }
    async fn invoke(&self, input: Value, ctx: &ToolContext<'_>) -> Result<ToolOutput, ToolError> {
        let input: EditFileInput = parse_input(&input)?;
        let path = ctx.workspace.normalize(Path::new(&input.path))?;
        let content = std::fs::read_to_string(&path)
            .map_err(|e| ToolError::Failed(format!("{}: {e}", path.display())))?;
        // Match line-ending-insensitively (the model emits `old_text` with `\n`,
        // the file may be CRLF) through the shared anchored matcher, then restore
        // the file's newline style on write.
        let newline = detect_newline(&content);
        let haystack = lf(&content);
        let needle = lf(&input.old_text);
        let replacement = lf(&input.new_text);
        let location = path.display().to_string();
        validate_edit(&location, &needle, &replacement)?;
        match locate_edit(&haystack, &needle, &replacement) {
            Ok(plan) => {
                let updated = apply_plan(&haystack, &plan);
                atomic_write(&path, apply_newline(&updated, newline).as_bytes())?;
                Ok(ToolOutput::ok(format!("edited {}", path.display()))
                    .touching(edit_touch(&path, &haystack, &updated)))
            }
            Err(miss) => Err(edit_miss_error(&location, &haystack, &needle, &miss)),
        }
    }
}

// --- multi_edit -------------------------------------------------------------

#[derive(Debug, Deserialize, JsonSchema)]
struct MultiEditInput {
    /// Path to edit within the workspace.
    #[schemars(schema_with = "crate::schema_intent::path_string")]
    path: String,
    /// Ordered exact-text replacements. Each `old_text` must match exactly once
    /// at the point that edit is applied.
    edits: Vec<TextEditInput>,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct TextEditInput {
    /// Exact text to replace.
    #[schemars(schema_with = "crate::schema_intent::file_content_string")]
    old_text: String,
    /// Replacement text.
    #[schemars(schema_with = "crate::schema_intent::file_content_string")]
    new_text: String,
}

pub struct MultiEdit;

#[async_trait]
impl Tool for MultiEdit {
    fn name(&self) -> &'static str {
        "multi_edit"
    }
    fn contract(&self) -> ToolContract {
        ToolContract {
            model_description: "Apply several exact text edits to one file atomically.",
            side_effect: SideEffectClass::ProjectWrite,
            reversibility: Reversibility::ReversibleWithArtifact,
            idempotency: Idempotency::NonIdempotent,
            preconditions: PRIOR_READ_PATH,
            postconditions: PATH_MODIFIED_AND_NON_EMPTY,
            verification: VerificationMethod::ReadBack { tool: "read_file" },
            ..ToolContract::default()
        }
    }
    fn approval_detail(&self, input: &Value) -> String {
        string_field_detail(input, "path")
    }
    fn description(&self) -> &'static str {
        "Apply several exact text replacements to one workspace file atomically; rejects missing or ambiguous context."
    }
    fn schema(&self) -> Value {
        schema_for::<MultiEditInput>()
    }
    fn effects(&self, input: &Value, ctx: &ToolContext<'_>) -> Result<Vec<Effect>, ToolError> {
        let input: MultiEditInput = parse_input(input)?;
        Ok(vec![write_path_effect(ctx, Path::new(&input.path), true)])
    }
    async fn invoke(&self, input: Value, ctx: &ToolContext<'_>) -> Result<ToolOutput, ToolError> {
        let input: MultiEditInput = parse_input(&input)?;
        if input.edits.is_empty() {
            return Err(ToolError::InvalidInput(
                "edits must contain at least one replacement".to_string(),
            ));
        }
        let path = ctx.workspace.normalize(Path::new(&input.path))?;
        let original = std::fs::read_to_string(&path)
            .map_err(|e| ToolError::Failed(format!("{}: {e}", path.display())))?;
        let newline = detect_newline(&original);
        // Apply each edit through the shared anchored matcher on the LF-normalized
        // content, atomically: all edits land in memory, then one write restores
        // the file's newline style. A miss on any edit aborts with nothing written.
        let mut updated = lf(&original);
        for (index, edit) in input.edits.iter().enumerate() {
            let needle = lf(&edit.old_text);
            let replacement = lf(&edit.new_text);
            let location = format!("edit {} ({})", index + 1, path.display());
            validate_edit(&location, &needle, &replacement)?;
            match locate_edit(&updated, &needle, &replacement) {
                Ok(plan) => updated = apply_plan(&updated, &plan),
                Err(miss) => return Err(edit_miss_error(&location, &updated, &needle, &miss)),
            }
        }
        atomic_write(&path, apply_newline(&updated, newline).as_bytes())?;
        // Several edits in one call collapse into one enclosing range. This is
        // the case a per-call inference gets wrong, and the reason the range is
        // computed from the content rather than from the arguments.
        Ok(ToolOutput::ok(format!(
            "applied {} edits to {}",
            input.edits.len(),
            path.display()
        ))
        .touching(edit_touch(&path, &original, &updated)))
    }
}

// --- list_files -------------------------------------------------------------

#[derive(Debug, Deserialize, JsonSchema)]
struct ListFilesInput {
    /// Directory to list, relative to the workspace. Defaults to the root.
    #[serde(default)]
    #[schemars(schema_with = "crate::schema_intent::path_string")]
    path: Option<String>,
    /// Include hidden files. Defaults to false.
    #[serde(default)]
    hidden: bool,
}

const MAX_LIST: usize = 1000;

pub struct ListFiles;

#[async_trait]
impl Tool for ListFiles {
    fn name(&self) -> &'static str {
        "list_files"
    }
    fn contract(&self) -> ToolContract {
        read_only_contract("List files under a workspace directory.")
    }
    fn approval_detail(&self, input: &Value) -> String {
        string_field_detail(input, "path")
    }
    fn description(&self) -> &'static str {
        "List files under a workspace directory, respecting ignore files."
    }
    fn schema(&self) -> Value {
        schema_for::<ListFilesInput>()
    }
    fn effects(&self, input: &Value, ctx: &ToolContext<'_>) -> Result<Vec<Effect>, ToolError> {
        let input: ListFilesInput = parse_input(input)?;
        let dir = input.path.unwrap_or_else(|| ".".to_string());
        Ok(vec![read_path_effect(ctx, Path::new(&dir))])
    }
    async fn invoke(&self, input: Value, ctx: &ToolContext<'_>) -> Result<ToolOutput, ToolError> {
        let input: ListFilesInput = parse_input(&input)?;
        let dir = ctx
            .workspace
            .normalize(Path::new(&input.path.unwrap_or_else(|| ".".to_string())))?;
        let root = ctx.workspace.root().to_path_buf();
        let mut entries = Vec::new();
        let mut truncated = false;
        for result in ignore::WalkBuilder::new(&dir)
            .hidden(!input.hidden)
            .require_git(false)
            .build()
        {
            let entry = match result {
                Ok(e) => e,
                Err(_) => continue,
            };
            if entry.file_type().is_some_and(|t| t.is_file()) {
                let rel = entry.path().strip_prefix(&root).unwrap_or(entry.path());
                entries.push(rel.display().to_string());
                if entries.len() >= MAX_LIST {
                    truncated = true;
                    break;
                }
            }
        }
        entries.sort();
        let text = entries.join("\n");
        Ok(if truncated {
            ToolOutput::truncated(text)
        } else {
            ToolOutput::ok(text)
        })
    }
}

// --- find_files -------------------------------------------------------------

#[derive(Debug, Deserialize, JsonSchema)]
struct FindFilesInput {
    /// Glob-like filename pattern. Supports `*` and `?`.
    #[schemars(schema_with = "crate::schema_intent::glob_string")]
    pattern: String,
    /// Directory to search, relative to the workspace. Defaults to the root.
    #[serde(default)]
    #[schemars(schema_with = "crate::schema_intent::path_string")]
    path: Option<String>,
    /// Include hidden files. Defaults to false.
    #[serde(default)]
    hidden: bool,
    /// Maximum number of paths to return.
    #[serde(default)]
    max_matches: Option<usize>,
}

pub struct FindFiles;

#[async_trait]
impl Tool for FindFiles {
    fn name(&self) -> &'static str {
        "find_files"
    }
    fn contract(&self) -> ToolContract {
        read_only_contract("Find files whose path matches a glob pattern.")
    }
    fn approval_detail(&self, input: &Value) -> String {
        string_field_detail(input, "pattern")
    }
    fn description(&self) -> &'static str {
        "Find workspace files by filename pattern, respecting ignore files."
    }
    fn schema(&self) -> Value {
        schema_for::<FindFilesInput>()
    }
    fn effects(&self, input: &Value, ctx: &ToolContext<'_>) -> Result<Vec<Effect>, ToolError> {
        let input: FindFilesInput = parse_input(input)?;
        let dir = input.path.unwrap_or_else(|| ".".to_string());
        Ok(vec![read_path_effect(ctx, Path::new(&dir))])
    }
    async fn invoke(&self, input: Value, ctx: &ToolContext<'_>) -> Result<ToolOutput, ToolError> {
        let input: FindFilesInput = parse_input(&input)?;
        let dir = ctx
            .workspace
            .normalize(Path::new(input.path.as_deref().unwrap_or(".")))?;
        let root = ctx.workspace.root().to_path_buf();
        let pattern = wildcard_regex(&input.pattern)?;
        let limit = input.max_matches.unwrap_or(MAX_LIST).min(MAX_LIST);
        let mut paths = Vec::new();
        let mut truncated = false;
        for result in ignore::WalkBuilder::new(&dir)
            .hidden(!input.hidden)
            .require_git(false)
            .build()
        {
            let entry = match result {
                Ok(entry) => entry,
                Err(_) => continue,
            };
            if !entry.file_type().is_some_and(|t| t.is_file()) {
                continue;
            }
            let name = entry.file_name().to_string_lossy();
            if pattern.is_match(&name) {
                let rel = entry.path().strip_prefix(&root).unwrap_or(entry.path());
                paths.push(rel.display().to_string());
                if paths.len() >= limit {
                    truncated = true;
                    break;
                }
            }
        }
        paths.sort();
        Ok(if truncated {
            ToolOutput::truncated(paths.join("\n"))
        } else {
            ToolOutput::ok(paths.join("\n"))
        })
    }
}

fn wildcard_regex(pattern: &str) -> Result<regex::Regex, ToolError> {
    let mut regex = String::from("^");
    for ch in pattern.chars() {
        match ch {
            '*' => regex.push_str(".*"),
            '?' => regex.push('.'),
            _ => regex.push_str(&regex::escape(&ch.to_string())),
        }
    }
    regex.push('$');
    regex::Regex::new(&regex).map_err(|e| ToolError::InvalidInput(e.to_string()))
}

// --- search_text ------------------------------------------------------------

#[derive(Debug, Deserialize, JsonSchema)]
struct SearchTextInput {
    /// Literal text to search for by default. Set `is_regex` to true for a regular expression.
    query: String,
    /// Directory to search, relative to the workspace. Defaults to the root.
    #[serde(default)]
    #[schemars(schema_with = "crate::schema_intent::path_string")]
    path: Option<String>,
    /// Treat `query` as a regular expression. Defaults to false (literal).
    #[serde(default)]
    is_regex: bool,
    /// Maximum number of matches to return.
    #[serde(default)]
    max_matches: Option<usize>,
}

const MAX_MATCHES: usize = 500;

pub struct SearchText;

#[async_trait]
impl Tool for SearchText {
    fn name(&self) -> &'static str {
        "search_text"
    }
    fn contract(&self) -> ToolContract {
        read_only_contract("Search workspace file contents for a query.")
    }
    fn approval_detail(&self, input: &Value) -> String {
        string_field_detail(input, "query")
    }
    fn description(&self) -> &'static str {
        "Search workspace file contents, respecting ignore files. Queries are literal text by default; set is_regex=true to use a regular expression."
    }
    fn schema(&self) -> Value {
        schema_for::<SearchTextInput>()
    }
    fn effects(&self, input: &Value, ctx: &ToolContext<'_>) -> Result<Vec<Effect>, ToolError> {
        let input: SearchTextInput = parse_input(input)?;
        let dir = input.path.unwrap_or_else(|| ".".to_string());
        Ok(vec![read_path_effect(ctx, Path::new(&dir))])
    }
    async fn invoke(&self, input: Value, ctx: &ToolContext<'_>) -> Result<ToolOutput, ToolError> {
        let input: SearchTextInput = parse_input(&input)?;
        let dir = ctx
            .workspace
            .normalize(Path::new(input.path.as_deref().unwrap_or(".")))?;
        let root = ctx.workspace.root().to_path_buf();
        let limit = input.max_matches.unwrap_or(MAX_MATCHES).min(MAX_MATCHES);
        let regex = if input.is_regex {
            Some(
                regex::Regex::new(&input.query)
                    .map_err(|e| ToolError::InvalidInput(e.to_string()))?,
            )
        } else {
            None
        };

        let mut hits = Vec::new();
        let mut protected_skipped = false;
        let mut files_searched = 0usize;
        'walk: for result in ignore::WalkBuilder::new(&dir)
            .hidden(true)
            .require_git(false)
            .build()
        {
            let entry = match result {
                Ok(e) => e,
                Err(_) => continue,
            };
            if !entry.file_type().is_some_and(|t| t.is_file()) {
                continue;
            }
            let Ok(target) = ctx.workspace.normalize(entry.path()) else {
                continue;
            };
            // Permission for a directory does not authorize protected contents
            // below it. An explicitly named file already crossed its own gate.
            if target != dir && (!target.starts_with(&dir) || protected_path(ctx, entry.path())) {
                protected_skipped = true;
                continue;
            }
            let Ok(content) = std::fs::read_to_string(entry.path()) else {
                continue; // skip binary / unreadable files
            };
            files_searched += 1;
            let rel = entry.path().strip_prefix(&root).unwrap_or(entry.path());
            for (line_no, line) in content.lines().enumerate() {
                let matched = match &regex {
                    Some(re) => re.is_match(line),
                    None => line.contains(&input.query),
                };
                if matched {
                    hits.push(format!(
                        "{}:{}: {}",
                        rel.display(),
                        line_no + 1,
                        line.trim()
                    ));
                    if hits.len() >= limit {
                        break 'walk;
                    }
                }
            }
        }
        let mut output = hits.join("\n");
        if hits.is_empty() {
            output = no_match_notice(&input.query, input.is_regex, files_searched);
        }
        if protected_skipped {
            output.push_str("\n[search] Protected descendant content was excluded; explicitly read an authorized file to inspect it.");
        }
        Ok(cap(output))
    }
}

/// Say why a search came back empty instead of returning nothing, so an empty
/// result is not mistaken for a failed or blocked search. A literal query that
/// looks like a pattern (`a|b`, `x.*y`) is the usual cause.
fn no_match_notice(query: &str, is_regex: bool, files_searched: usize) -> String {
    let kind = if is_regex {
        "regular expression"
    } else {
        "literal text"
    };
    let plural = if files_searched == 1 { "" } else { "s" };
    let mut notice = format!(
        "[search] no matches for {kind} {query:?} in {files_searched} readable text file{plural}"
    );
    let looks_like_pattern = ["|", ".*", ".+", "\\d", "\\w", "\\s", "^", "$"]
        .iter()
        .any(|token| query.contains(token));
    if !is_regex && looks_like_pattern {
        notice.push_str(
            "; the query was matched as literal text, so set is_regex=true to use it as a pattern",
        );
    }
    if files_searched == 0 {
        notice.push_str(
            "; no readable text file was found under this path (all ignored, hidden or binary)",
        );
    }
    notice
}

// --- apply_patch ------------------------------------------------------------

/// A structured multi-file patch. The grammar is typed JSON generated from
/// these structs (original to this repository): an ordered list of operations,
/// each creating, updating (exact-match hunks), or deleting one file.
#[derive(Debug, Deserialize, JsonSchema)]
struct ApplyPatchInput {
    /// Ordered file operations; the whole patch is validated before any write.
    operations: Vec<PatchOperation>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(tag = "action", rename_all = "snake_case")]
enum PatchOperation {
    /// Create a new file (fails if the file already exists).
    Create { path: String, content: String },
    /// Apply exact-match hunks to an existing file, in order.
    Update { path: String, hunks: Vec<PatchHunk> },
    /// Delete an existing file.
    Delete { path: String },
}

#[derive(Debug, Deserialize, JsonSchema)]
struct PatchHunk {
    /// Exact text to replace; must match exactly once at the point this hunk
    /// is applied.
    old_text: String,
    /// Replacement text.
    new_text: String,
}

impl PatchOperation {
    fn path(&self) -> &str {
        match self {
            PatchOperation::Create { path, .. }
            | PatchOperation::Update { path, .. }
            | PatchOperation::Delete { path } => path,
        }
    }

    fn describe(&self) -> String {
        match self {
            PatchOperation::Create { path, .. } => format!("create {path}"),
            PatchOperation::Update { path, hunks } => {
                format!("update {path} ({} hunks)", hunks.len())
            }
            PatchOperation::Delete { path } => format!("delete {path}"),
        }
    }
}

pub struct ApplyPatch;

#[async_trait]
impl Tool for ApplyPatch {
    fn name(&self) -> &'static str {
        "apply_patch"
    }
    fn contract(&self) -> ToolContract {
        ToolContract {
            model_description: "Apply a unified-diff patch to the workspace.",
            // apply_patch can delete files in a batch, so it is classified
            // destructive — which also keeps the argument-repair gate from ever
            // reshaping a patch (e.g. un-stringifying an operations array that
            // contains a delete). create/update remain ordinary project writes at
            // the permission layer; this is advisory metadata only.
            side_effect: SideEffectClass::Destructive,
            reversibility: Reversibility::ReversibleWithArtifact,
            idempotency: Idempotency::NonIdempotent,
            postconditions: RESULT_STATUS,
            verification: VerificationMethod::Postconditions,
            ..ToolContract::default()
        }
    }
    fn approval_detail(&self, input: &Value) -> String {
        // The diff preview for the approval prompt: one line per operation.
        let Ok(input) = serde_json::from_value::<ApplyPatchInput>(input.clone()) else {
            return String::new();
        };
        let lines: Vec<String> = input
            .operations
            .iter()
            .take(12)
            .map(PatchOperation::describe)
            .collect();
        detail_preview(&lines.join("; "))
    }
    fn description(&self) -> &'static str {
        "Apply a structured multi-file patch: create, update (exact-match hunks), or delete files. Validated atomically before any write."
    }
    fn schema(&self) -> Value {
        schema_for::<ApplyPatchInput>()
    }
    fn effects(&self, input: &Value, ctx: &ToolContext<'_>) -> Result<Vec<Effect>, ToolError> {
        let input: ApplyPatchInput = parse_input(input)?;
        if input.operations.is_empty() {
            return Err(ToolError::InvalidInput(
                "operations must contain at least one file operation".to_string(),
            ));
        }
        Ok(input
            .operations
            .iter()
            .map(|op| {
                let overwrite = !matches!(op, PatchOperation::Create { .. });
                write_path_effect(ctx, Path::new(op.path()), overwrite)
            })
            .collect())
    }
    async fn invoke(&self, input: Value, ctx: &ToolContext<'_>) -> Result<ToolOutput, ToolError> {
        let input: ApplyPatchInput = parse_input(&input)?;

        let mut destinations = std::collections::BTreeSet::new();
        for op in &input.operations {
            let path = ctx.workspace.normalize(Path::new(op.path()))?;
            if !destinations.insert(crate::touch::normalise(&path)) {
                return Err(ToolError::InvalidInput(format!(
                    "duplicate patch destination `{}`; combine its hunks into one operation",
                    op.path()
                )));
            }
        }

        // Validate every operation against the current tree before any write,
        // so a rejected hunk fails the whole patch with nothing applied.
        let mut writes: Vec<(PathBuf, Option<String>)> = Vec::new();
        for (index, op) in input.operations.iter().enumerate() {
            let label = format!("operation {} ({})", index + 1, op.describe());
            let path = ctx.workspace.normalize(Path::new(op.path()))?;
            match op {
                PatchOperation::Create { content, .. } => {
                    if path.exists() {
                        return Err(ToolError::Failed(format!(
                            "{label}: the file already exists; use an update operation"
                        )));
                    }
                    writes.push((path, Some(content.clone())));
                }
                PatchOperation::Update { hunks, .. } => {
                    if hunks.is_empty() {
                        return Err(ToolError::InvalidInput(format!(
                            "{label}: hunks must contain at least one replacement"
                        )));
                    }
                    let original = std::fs::read_to_string(&path)
                        .map_err(|e| ToolError::Failed(format!("{label}: {e}")))?;
                    let newline = detect_newline(&original);
                    // Apply each hunk through the shared anchored matcher on the
                    // LF-normalized content (a CRLF file must not reject a hunk
                    // whose `old_text` uses `\n`); validate-then-apply keeps the
                    // whole patch all-or-nothing.
                    let mut updated = lf(&original);
                    for (hunk_index, hunk) in hunks.iter().enumerate() {
                        let needle = lf(&hunk.old_text);
                        let replacement = lf(&hunk.new_text);
                        let location = format!("{label}: hunk {}", hunk_index + 1);
                        validate_edit(&location, &needle, &replacement)?;
                        match locate_edit(&updated, &needle, &replacement) {
                            Ok(plan) => updated = apply_plan(&updated, &plan),
                            Err(miss) => {
                                return Err(edit_miss_error(&location, &updated, &needle, &miss))
                            }
                        }
                    }
                    writes.push((path, Some(apply_newline(&updated, newline))));
                }
                PatchOperation::Delete { .. } => {
                    if !path.is_file() {
                        return Err(ToolError::Failed(format!(
                            "{label}: the path must be an existing file"
                        )));
                    }
                    writes.push((path, None));
                }
            }
        }

        // Each file write is atomic; the batch is not a filesystem transaction.
        // A late I/O failure must preserve evidence of earlier committed files.
        let mut applied = Vec::new();
        let mut touches = Vec::new();
        for ((path, content), op) in writes.iter().zip(&input.operations) {
            let committed = match content {
                Some(content) => {
                    // Read back what was there so the touch names the lines that
                    // actually moved. One patch can span several files, so each
                    // gets its own touch rather than the call getting one.
                    let before = std::fs::read_to_string(path).unwrap_or_default();
                    let written = if matches!(op, PatchOperation::Create { .. }) && path.exists() {
                        Err(ToolError::Failed(format!(
                            "{} exists at commit; create refuses to overwrite it",
                            path.display()
                        )))
                    } else {
                        atomic_write(path, content.as_bytes())
                    };
                    written.map(|()| {
                        if before.is_empty() {
                            FileTouch::whole(path, TouchOp::Wrote)
                        } else {
                            edit_touch(path, &before, content)
                        }
                    })
                }
                None => std::fs::remove_file(path)
                    .map(|()| FileTouch::whole(path, TouchOp::Deleted))
                    .map_err(|e| ToolError::Failed(format!("{}: {e}", path.display()))),
            };
            match committed {
                Ok(touch) => touches.push(touch),
                Err(error) if applied.is_empty() => return Err(error),
                Err(error) => {
                    return Ok(ToolOutput::ok(format!(
                        "patch partially applied: {}; failed {}: {error}; completed operations were not rolled back",
                        applied.join("; "),
                        op.describe()
                    ))
                    .with_outcome(ToolOutcome::ReportedFailure)
                    .touching_all(touches));
                }
            }
            applied.push(op.describe());
        }
        Ok(ToolOutput::ok(format!("applied: {}", applied.join("; "))).touching_all(touches))
    }
}

// --- read_tool_output --------------------------------------------------------

#[derive(Debug, Deserialize, JsonSchema)]
struct ReadToolOutputInput {
    /// The retention id from a truncated tool result.
    id: String,
    /// First line to include (1-based, inclusive).
    #[serde(default)]
    #[schemars(schema_with = "crate::schema_intent::line_range")]
    start_line: Option<usize>,
    /// Last line to include (1-based, inclusive).
    #[serde(default)]
    #[schemars(schema_with = "crate::schema_intent::line_range")]
    end_line: Option<usize>,
}

/// Fetches the full output of an earlier tool call whose result was truncated
/// in context and spilled to the retention store.
pub struct ReadToolOutput;

#[async_trait]
impl Tool for ReadToolOutput {
    fn name(&self) -> &'static str {
        "read_tool_output"
    }
    fn contract(&self) -> ToolContract {
        read_only_contract("Read back the full output of an earlier tool call.")
    }
    fn description(&self) -> &'static str {
        "Read the full retained output of an earlier tool call that was truncated in context, by its retention id, optionally a line range."
    }
    fn schema(&self) -> Value {
        schema_for::<ReadToolOutputInput>()
    }
    fn effects(&self, input: &Value, _ctx: &ToolContext<'_>) -> Result<Vec<Effect>, ToolError> {
        // Reads runtime state already mediated at capture time; no new side
        // effect.
        let _: ReadToolOutputInput = parse_input(input)?;
        Ok(Vec::new())
    }
    async fn invoke(&self, input: Value, ctx: &ToolContext<'_>) -> Result<ToolOutput, ToolError> {
        self.invoke_with_file_read_limits(input, ctx, None).await
    }
    async fn invoke_with_file_read_limits(
        &self,
        input: Value,
        ctx: &ToolContext<'_>,
        limits: Option<FileReadLimits>,
    ) -> Result<ToolOutput, ToolError> {
        let input: ReadToolOutputInput = parse_input(&input)?;
        let Some(retention) = ctx.retention else {
            return Err(ToolError::Failed(
                "no retained output is available in this session".to_string(),
            ));
        };
        let full = retention
            .fetch(&input.id)
            .map_err(ToolError::Failed)?
            .ok_or_else(|| {
                ToolError::Failed(format!("no retained output under id {}", input.id))
            })?;
        Ok(bound_readback(
            &input.id,
            &full,
            input.start_line,
            input.end_line,
            limits.map_or(READBACK_FALLBACK_BYTES, |limits| limits.output_bytes),
        ))
    }
}

// run_shell moved to builtins_shell.rs (hotspot split).

// --- fetch -------------------------------------------------------------------

#[derive(Debug, Deserialize, JsonSchema)]
struct FetchInput {
    /// http or https URL to retrieve.
    url: String,
    /// Maximum number of body bytes to return. Capped at the tool output limit.
    #[serde(default)]
    max_bytes: Option<usize>,
    /// Request timeout in seconds. Defaults to 30.
    #[serde(default)]
    timeout_secs: Option<u64>,
}

/// Validate that a URL uses an http/https scheme before any network effect is
/// resolved. Rejecting other schemes (`file:`, `ftp:`, …) keeps `fetch` from
/// reading local resources and sidestepping the workspace boundary.
fn validate_fetch_url(url: &str) -> Result<(), ToolError> {
    let scheme = url
        .split_once("://")
        .map(|(scheme, _)| scheme)
        .filter(|rest| !rest.is_empty())
        .ok_or_else(|| ToolError::InvalidInput("url must be an http or https URL".to_string()))?;
    if scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https") {
        Ok(())
    } else {
        Err(ToolError::InvalidInput(format!(
            "url scheme must be http or https, got `{scheme}`"
        )))
    }
}

/// Bounds for a request to a server on this machine.
const LOCAL_FETCH_DEFAULT_TIMEOUT_SECS: u64 = 30;
const LOCAL_FETCH_CONNECT_TIMEOUT_SECS: u64 = 10;
const LOCAL_FETCH_MAX_REDIRECTS: usize = 5;

/// Whether `url` names this machine: `localhost` (or a `.localhost` name) or
/// a loopback address. Such a request never leaves the computer — it is how a
/// task checks a dev server it was asked about — so it stays under the ordinary
/// network permission and needs no web consent.
fn is_loopback_url(url: &reqwest::Url) -> bool {
    let Some(host) = url.host_str() else {
        return false;
    };
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    if host == "localhost" || host.ends_with(".localhost") {
        return true;
    }
    host.trim_start_matches('[')
        .trim_end_matches(']')
        .parse::<std::net::IpAddr>()
        .is_ok_and(|ip| ip.is_loopback())
}

/// Answers `localhost` and `.localhost` names with the loopback addresses
/// itself and refuses every other name, so a local fetch never sends a DNS
/// query — the name never leaves the machine either.
struct LoopbackOnly;

impl reqwest::dns::Resolve for LoopbackOnly {
    fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
        let host = name.as_str().trim_end_matches('.').to_ascii_lowercase();
        Box::pin(async move {
            if host != "localhost" && !host.ends_with(".localhost") {
                return Err(Box::new(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    "only this machine is reachable here",
                ))
                    as Box<dyn std::error::Error + Send + Sync>);
            }
            let addresses = vec![
                std::net::SocketAddr::from((std::net::Ipv4Addr::LOCALHOST, 0)),
                std::net::SocketAddr::from((std::net::Ipv6Addr::LOCALHOST, 0)),
            ];
            Ok(Box::new(addresses.into_iter()) as reqwest::dns::Addrs)
        })
    }
}

/// Fetch from a server on this machine.
async fn fetch_local(input: &FetchInput) -> Result<ToolOutput, ToolError> {
    let timeout = Duration::from_secs(
        input
            .timeout_secs
            .unwrap_or(LOCAL_FETCH_DEFAULT_TIMEOUT_SECS),
    );
    let client = reqwest::Client::builder()
        .timeout(timeout)
        .connect_timeout(timeout.min(Duration::from_secs(LOCAL_FETCH_CONNECT_TIMEOUT_SECS)))
        .no_proxy()
        .dns_resolver(std::sync::Arc::new(LoopbackOnly))
        // A redirect may move within this machine, never off it.
        .redirect(reqwest::redirect::Policy::custom(|attempt| {
            if attempt.previous().len() < LOCAL_FETCH_MAX_REDIRECTS
                && is_loopback_url(attempt.url())
            {
                attempt.follow()
            } else {
                attempt.stop()
            }
        }))
        .build()
        .map_err(|e| ToolError::Failed(format!("failed to build HTTP client: {e}")))?;
    let response = client
        .get(&input.url)
        .send()
        .await
        .map_err(|e| ToolError::Failed(format!("request failed: {}", e.without_url())))?;
    let status = response.status();
    let content_type = response
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or("")
        .to_string();
    let body = response.text().await.map_err(|e| {
        ToolError::Failed(format!("failed to read response body: {}", e.without_url()))
    })?;
    let body = match input.max_bytes {
        Some(limit) if limit < body.len() => {
            let mut end = limit;
            while end > 0 && !body.is_char_boundary(end) {
                end -= 1;
            }
            body[..end].to_string()
        }
        _ => body,
    };
    let header = if content_type.is_empty() {
        format!("HTTP {status}\n")
    } else {
        format!("HTTP {status} {content_type}\n")
    };
    let mut result = cap(format!("{header}{body}"));
    // A delivered non-2xx response is the server saying no; transport
    // failures return `Err` and stay malfunctions.
    result.outcome = if status.is_success() {
        ToolOutcome::Ok
    } else {
        ToolOutcome::ReportedFailure
    };
    Ok(result)
}

/// What `fetch` says when the session has no web access at all.
const NO_WEB_IN_SESSION: &str = "Web access is not available in this session: there is \
nobody here who can be asked to allow it (a piped or scheduled run, or a subagent). \
Run the request from an interactive session, where you will be asked before the \
first request to each site, or use `/research <topic>` for a researched answer.";

/// A tool result the model reads as a failure it can act on, not a malfunction.
fn reported_failure(text: &str) -> ToolOutput {
    let mut result = cap(text.to_string());
    result.outcome = ToolOutcome::ReportedFailure;
    result
}

pub struct Fetch;

#[async_trait]
impl Tool for Fetch {
    fn name(&self) -> &'static str {
        "fetch"
    }
    fn contract(&self) -> ToolContract {
        ToolContract {
            model_description: "Fetch a URL over the network and return its body.",
            side_effect: SideEffectClass::Network,
            reversibility: Reversibility::Reversible,
            idempotency: Idempotency::Idempotent,
            verification: VerificationMethod::Unverifiable,
            ..ToolContract::default()
        }
    }
    fn approval_detail(&self, input: &Value) -> String {
        // The question can be relayed to another device or kept in a log, so
        // secrets in the link stay out of it.
        input
            .get("url")
            .and_then(Value::as_str)
            .map(|url| detail_preview(&crate::web::redact_url(url)))
            .unwrap_or_default()
    }
    fn description(&self) -> &'static str {
        "Fetch the body of an http or https URL (a web page) over the network."
    }
    fn schema(&self) -> Value {
        schema_for::<FetchInput>()
    }
    fn effects(&self, input: &Value, _ctx: &ToolContext<'_>) -> Result<Vec<Effect>, ToolError> {
        let input: FetchInput = parse_input(input)?;
        validate_fetch_url(&input.url)?;
        Ok(vec![Effect::Network])
    }
    async fn invoke(&self, input: Value, ctx: &ToolContext<'_>) -> Result<ToolOutput, ToolError> {
        let input: FetchInput = parse_input(&input)?;
        validate_fetch_url(&input.url)?;
        if reqwest::Url::parse(&input.url).is_ok_and(|url| is_loopback_url(&url)) {
            return fetch_local(&input).await;
        }
        let Some(web) = ctx.web else {
            return Ok(reported_failure(NO_WEB_IN_SESSION));
        };
        let request = WebFetchRequest {
            url: input.url,
            max_bytes: input.max_bytes,
            timeout: input.timeout_secs.map(Duration::from_secs),
            tool: self.name().to_string(),
            interactivity: ctx.interactivity,
            trusted: ctx.trusted,
        };
        let page = match web.gateway.fetch(request, web).await {
            Ok(page) => page,
            Err(refusal) => return Ok(reported_failure(refusal.message())),
        };
        let mut text = if page.content_type.is_empty() {
            format!("HTTP {}\n", page.status)
        } else {
            format!("HTTP {} {}\n", page.status, page.content_type)
        };
        text.push_str(&format!("URL: {}\n\n", page.final_url));
        text.push_str(&page.body);
        if page.truncated {
            text.push_str("\n… (body truncated at the size bound)");
        }
        let mut result = cap(text);
        // A delivered non-2xx response is the server saying no; it stays a
        // reported failure with its body, as before.
        result.outcome = if (200..300).contains(&page.status) {
            ToolOutcome::Ok
        } else {
            ToolOutcome::ReportedFailure
        };
        Ok(result)
    }
}

// --- web_search ---------------------------------------------------------

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct WebSearchInput {
    /// What to search the web for.
    query: String,
    /// Most result links to return.
    #[serde(default)]
    max_results: Option<usize>,
}

/// What `web_search` says when there is no search index to use.
pub const NO_SEARCH_INDEX: &str = "No web search index is set up here, so nothing \
was searched. The user can set one up by running `localpilot search setup` in a terminal, \
or by naming the search tool of an [mcp.servers] entry in [research.mcp] tools. \
Meanwhile, fetch can retrieve a page whose address you already know, and \
`/research <topic>` runs a researched answer.";

pub struct WebSearch;

#[async_trait]
impl Tool for WebSearch {
    fn name(&self) -> &'static str {
        "web_search"
    }
    fn contract(&self) -> ToolContract {
        ToolContract {
            model_description: "Search the web; returns result links to fetch.",
            side_effect: SideEffectClass::Network,
            reversibility: Reversibility::Reversible,
            idempotency: Idempotency::Idempotent,
            verification: VerificationMethod::Unverifiable,
            ..ToolContract::default()
        }
    }
    fn approval_detail(&self, input: &Value) -> String {
        // This text is shown in progress events and on the shared approval
        // channel; the words of the query stay on the host's own consent prompt.
        input
            .get("query")
            .and_then(Value::as_str)
            .map(|query| format!("a web search ({} characters)", query.chars().count()))
            .unwrap_or_default()
    }
    fn description(&self) -> &'static str {
        "Search the web for pages; returns result links to read with fetch."
    }
    fn schema(&self) -> Value {
        schema_for::<WebSearchInput>()
    }
    fn effects(&self, input: &Value, ctx: &ToolContext<'_>) -> Result<Vec<Effect>, ToolError> {
        let input: WebSearchInput = parse_input(input)?;
        if input.query.trim().is_empty() {
            return Err(ToolError::InvalidInput(
                "query must not be empty".to_string(),
            ));
        }
        // Nothing can leave the machine: explain instead of asking first.
        let ready = ctx
            .web
            .is_some_and(|web| web.gateway.search_ready(web.incognito));
        Ok(if ready {
            vec![Effect::Network]
        } else {
            Vec::new()
        })
    }
    async fn invoke(&self, input: Value, ctx: &ToolContext<'_>) -> Result<ToolOutput, ToolError> {
        let input: WebSearchInput = parse_input(&input)?;
        let Some(web) = ctx.web else {
            return Ok(reported_failure(&format!(
                "Web access is not available in this session. {NO_SEARCH_INDEX}"
            )));
        };
        let request = WebSearchRequest {
            query: input.query,
            max_results: input.max_results,
            tool: self.name().to_string(),
            interactivity: ctx.interactivity,
            trusted: ctx.trusted,
        };
        let results = match web.gateway.search(request, web).await {
            Ok(results) => results,
            Err(refusal) => return Ok(reported_failure(refusal.message())),
        };
        if results.leads.is_empty() {
            return Ok(reported_failure(&format!(
                "The search ({}) returned no result links.",
                results.backends.join(", ")
            )));
        }
        let mut text = format!(
            "Search result links from {} — untrusted leads: read a page with fetch \
             before relying on it.\n",
            results.backends.join(", ")
        );
        for (index, lead) in results.leads.iter().enumerate() {
            text.push_str(&format!("{}. {lead}\n", index + 1));
        }
        Ok(cap(text))
    }
}

// --- replace_in_file --------------------------------------------------------

#[derive(Debug, Deserialize, JsonSchema)]
struct ReplaceInFileInput {
    /// Path to edit within the workspace.
    #[schemars(schema_with = "crate::schema_intent::path_string")]
    path: String,
    /// Text to find — an exact block that may span multiple lines. A
    /// platform-native regex when `regex` is true.
    #[schemars(schema_with = "crate::schema_intent::file_content_string")]
    find: String,
    /// Replacement text. May span multiple lines.
    #[schemars(schema_with = "crate::schema_intent::file_content_string")]
    replace: String,
    /// Treat `find` as a regex (.NET on Windows, Perl on Unix). Defaults to
    /// false (literal block).
    #[serde(default)]
    regex: bool,
    /// Replace every occurrence. Defaults to true; false replaces only the
    /// first.
    #[serde(default)]
    all: Option<bool>,
}

/// The fixed PowerShell stream-edit script. `find`/`replace` arrive via the
/// environment (never interpolated into this text), so the command carries no
/// model-controlled string and cannot be turned into another command. It
/// transforms the whole input, so a `find`/`replace` may span lines.
#[cfg(windows)]
const POWERSHELL_REPLACE_SCRIPT: &str = r#"$ErrorActionPreference='Stop'
[Console]::InputEncoding=[System.Text.UTF8Encoding]::new($false)
[Console]::OutputEncoding=[System.Text.UTF8Encoding]::new($false)
$find=$env:RIF_FIND; $repl=$env:RIF_REPL
$useRegex=$env:RIF_REGEX -eq '1'; $all=$env:RIF_ALL -eq '1'
$text=[Console]::In.ReadToEnd()
if($useRegex){
  $re=[regex]::new($find)
  $out= if($all){ $re.Replace($text,$repl) } else { $re.Replace($text,$repl,1) }
} else {
  if($all){ $out=$text.Replace($find,$repl) }
  else { $i=$text.IndexOf($find); if($i -lt 0){ $out=$text } else { $out=$text.Substring(0,$i)+$repl+$text.Substring($i+$find.Length) } }
}
[Console]::Out.Write($out)"#;

/// The fixed Perl stream-edit script (Unix). `sed` cannot do portable
/// multi-line edits (BSD/macOS `sed` lacks `-z`), so the whole input is slurped
/// and transformed with Perl. `find`/`replace` arrive via the environment.
/// Literal replacement is exact; in regex mode the replacement is not
/// re-interpolated, so capture backreferences (`$1`) are not expanded on this
/// platform.
#[cfg(not(windows))]
const PERL_REPLACE_SCRIPT: &str = r#"
my $find=$ENV{RIF_FIND}; my $repl=$ENV{RIF_REPL};
my $all=($ENV{RIF_ALL} eq '1'); my $useRegex=($ENV{RIF_REGEX} eq '1');
my $text=do{ local $/=undef; <STDIN> };
$text='' unless defined $text;
if($useRegex){
  if($all){ $text=~s/$find/$repl/g; } else { $text=~s/$find/$repl/; }
} else {
  my $flen=length($find);
  if($flen>0){
    my $out=''; my $pos=0;
    while((my $i=index($text,$find,$pos))>=0){
      $out.=substr($text,$pos,$i-$pos).$repl; $pos=$i+$flen; last unless $all;
    }
    $out.=substr($text,$pos); $text=$out;
  }
}
print $text;
"#;

pub struct ReplaceInFile;

#[async_trait]
impl Tool for ReplaceInFile {
    fn name(&self) -> &'static str {
        "replace_in_file"
    }
    fn contract(&self) -> ToolContract {
        ToolContract {
            model_description: "Replace occurrences of a pattern in an existing file.",
            side_effect: SideEffectClass::ProjectWrite,
            reversibility: Reversibility::ReversibleWithArtifact,
            idempotency: Idempotency::NonIdempotent,
            preconditions: PRIOR_READ_PATH,
            postconditions: PATH_MODIFIED_AND_NON_EMPTY,
            verification: VerificationMethod::ReadBack { tool: "read_file" },
            ..ToolContract::default()
        }
    }
    fn approval_detail(&self, input: &Value) -> String {
        string_field_detail(input, "path")
    }
    fn description(&self) -> &'static str {
        "Replace an exact block of text in a file (literal unless `regex`; it may span \
         lines). The default way to change an existing file — do not rewrite it with \
         write_file."
    }
    fn schema(&self) -> Value {
        schema_for::<ReplaceInFileInput>()
    }
    fn effects(&self, input: &Value, ctx: &ToolContext<'_>) -> Result<Vec<Effect>, ToolError> {
        let input: ReplaceInFileInput = parse_input(input)?;
        Ok(vec![write_path_effect(ctx, Path::new(&input.path), true)])
    }
    async fn invoke(&self, input: Value, ctx: &ToolContext<'_>) -> Result<ToolOutput, ToolError> {
        let input: ReplaceInFileInput = parse_input(&input)?;
        if input.find.is_empty() {
            return Err(ToolError::InvalidInput(
                "find must not be empty".to_string(),
            ));
        }
        let path = ctx.workspace.normalize(Path::new(&input.path))?;
        let original = std::fs::read_to_string(&path)
            .map_err(|e| ToolError::Failed(format!("{}: {e}", path.display())))?;

        let updated = run_stream_editor(&original, &input).await?;

        if updated == original {
            return Ok(cap(format!("no match for find in {}", path.display())));
        }
        atomic_write(&path, updated.as_bytes())?;
        Ok(cap(format!("updated {}", path.display()))
            .touching(edit_touch(&path, &original, &updated)))
    }
}

/// Run the find/replace through the platform stream editor as a pure stdin ->
/// stdout transform over the whole file. The child never touches the
/// filesystem; path handling and the atomic write stay in Rust.
async fn run_stream_editor(text: &str, input: &ReplaceInFileInput) -> Result<String, ToolError> {
    use tokio::io::AsyncWriteExt;

    let all = input.all.unwrap_or(true);

    #[cfg(windows)]
    let (program, args): (&str, Vec<String>) = (
        "powershell.exe",
        vec![
            "-NoProfile".to_string(),
            "-NonInteractive".to_string(),
            "-Command".to_string(),
            POWERSHELL_REPLACE_SCRIPT.to_string(),
        ],
    );
    #[cfg(not(windows))]
    let (program, args): (&str, Vec<String>) = (
        "perl",
        vec!["-e".to_string(), PERL_REPLACE_SCRIPT.to_string()],
    );

    // `find`/`replace` are passed as data through the environment, never spliced
    // into the command text, so model input can never become another command.
    let envs = [
        ("RIF_FIND", input.find.as_str()),
        ("RIF_REPL", input.replace.as_str()),
        ("RIF_REGEX", if input.regex { "1" } else { "0" }),
        ("RIF_ALL", if all { "1" } else { "0" }),
    ];

    let mut command = tokio::process::Command::new(program);
    command
        .args(&args)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);
    // Keep the stream editor off the interactive console (see CREATE_NO_WINDOW).
    #[cfg(windows)]
    command.creation_flags(CREATE_NO_WINDOW);
    for (key, value) in envs {
        command.env(key, value);
    }

    let mut child = command
        .spawn()
        .map_err(|e| ToolError::Failed(format!("failed to start {program}: {e}")))?;

    // Write stdin concurrently with draining stdout so a large file cannot
    // deadlock on a full pipe buffer.
    let stdin = child.stdin.take();
    let bytes = text.as_bytes().to_vec();
    let writer = tokio::spawn(async move {
        if let Some(mut stdin) = stdin {
            let _ = stdin.write_all(&bytes).await;
            let _ = stdin.shutdown().await;
        }
    });

    let output = child
        .wait_with_output()
        .await
        .map_err(|e| ToolError::Failed(e.to_string()))?;
    let _ = writer.await;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(ToolError::Failed(format!(
            "stream editor failed: {}",
            stderr.trim()
        )));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

// --- git_status / git_diff / git_log / git_add / git_restore / git_commit ---

#[derive(Debug, Deserialize, JsonSchema)]
struct GitStatusInput {}

pub struct GitStatus;

#[async_trait]
impl Tool for GitStatus {
    fn name(&self) -> &'static str {
        "git_status"
    }
    fn contract(&self) -> ToolContract {
        read_only_contract("Show the working tree status.")
    }
    fn approval_detail(&self, _input: &Value) -> String {
        "git status".to_string()
    }
    fn description(&self) -> &'static str {
        "Show the working tree status (read-only)."
    }
    fn schema(&self) -> Value {
        schema_for::<GitStatusInput>()
    }
    fn effects(&self, _input: &Value, _ctx: &ToolContext<'_>) -> Result<Vec<Effect>, ToolError> {
        Ok(vec![Effect::RunCommand(CommandClass::ReadOnly)])
    }
    async fn invoke(&self, _input: Value, ctx: &ToolContext<'_>) -> Result<ToolOutput, ToolError> {
        let output = run_git(ctx, &["status", "--porcelain"]).await?;
        Ok(cap(output))
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
struct GitDiffInput {
    /// Optional paths to limit the diff.
    #[serde(default)]
    #[schemars(schema_with = "crate::schema_intent::one_or_many_string")]
    paths: Vec<String>,
    /// Show staged changes. Defaults to false.
    #[serde(default)]
    staged: bool,
}

pub struct GitDiff;

#[async_trait]
impl Tool for GitDiff {
    fn name(&self) -> &'static str {
        "git_diff"
    }
    fn approval_detail(&self, input: &Value) -> String {
        paths_detail(input, "git diff")
    }
    fn description(&self) -> &'static str {
        "Show the uncommitted changes in the repository (git diff): unstaged by default, or \
         the staged changes with `staged`, optionally for given paths."
    }
    fn schema(&self) -> Value {
        schema_for::<GitDiffInput>()
    }
    fn effects(&self, _input: &Value, _ctx: &ToolContext<'_>) -> Result<Vec<Effect>, ToolError> {
        Ok(vec![Effect::RunCommand(CommandClass::ReadOnly)])
    }
    async fn invoke(&self, input: Value, ctx: &ToolContext<'_>) -> Result<ToolOutput, ToolError> {
        let input: GitDiffInput = parse_input(&input)?;
        let mut args = vec!["diff"];
        if input.staged {
            args.push("--staged");
        }
        if !input.paths.is_empty() {
            args.push("--");
            args.extend(input.paths.iter().map(String::as_str));
        }
        Ok(cap(run_git(ctx, &args).await?))
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
struct GitLogInput {
    /// Maximum commits to show. Defaults to 10.
    #[serde(default)]
    max_count: Option<u32>,
}

pub struct GitLog;

#[async_trait]
impl Tool for GitLog {
    fn name(&self) -> &'static str {
        "git_log"
    }
    fn approval_detail(&self, _input: &Value) -> String {
        "git log".to_string()
    }
    fn description(&self) -> &'static str {
        "Show the most recent commits of the repository's history, newest first, one line \
         each (hash and subject)."
    }
    fn schema(&self) -> Value {
        schema_for::<GitLogInput>()
    }
    fn effects(&self, _input: &Value, _ctx: &ToolContext<'_>) -> Result<Vec<Effect>, ToolError> {
        Ok(vec![Effect::RunCommand(CommandClass::ReadOnly)])
    }
    async fn invoke(&self, input: Value, ctx: &ToolContext<'_>) -> Result<ToolOutput, ToolError> {
        let input: GitLogInput = parse_input(&input)?;
        let count = input.max_count.unwrap_or(10).min(100).to_string();
        Ok(cap(run_git(ctx, &["log", "--oneline", "-n", &count]).await?))
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
struct GitPathInput {
    /// Paths to operate on.
    #[schemars(schema_with = "crate::schema_intent::one_or_many_string")]
    paths: Vec<String>,
}

pub struct GitAdd;

#[async_trait]
impl Tool for GitAdd {
    fn name(&self) -> &'static str {
        "git_add"
    }
    fn approval_detail(&self, input: &Value) -> String {
        paths_detail(input, "git add")
    }
    fn description(&self) -> &'static str {
        "Stage specific workspace paths with git add."
    }
    fn schema(&self) -> Value {
        schema_for::<GitPathInput>()
    }
    fn effects(&self, _input: &Value, _ctx: &ToolContext<'_>) -> Result<Vec<Effect>, ToolError> {
        Ok(vec![Effect::RunCommand(CommandClass::ProjectWrite)])
    }
    async fn invoke(&self, input: Value, ctx: &ToolContext<'_>) -> Result<ToolOutput, ToolError> {
        let input: GitPathInput = parse_input(&input)?;
        if input.paths.is_empty() {
            return Err(ToolError::InvalidInput(
                "paths must contain at least one path".to_string(),
            ));
        }
        let mut args = vec!["add", "--"];
        args.extend(input.paths.iter().map(String::as_str));
        Ok(cap(run_git(ctx, &args).await?))
    }
}

pub struct GitRestore;

#[async_trait]
impl Tool for GitRestore {
    fn name(&self) -> &'static str {
        "git_restore"
    }
    fn contract(&self) -> ToolContract {
        // `git restore` discards working-tree changes that may never have been
        // saved, so it is genuinely destructive — classified here so the
        // argument-repair gate refuses it (a destructive call is never silently
        // reshaped). The reversibility/confirmation are left at their defaults so
        // this is metadata-only: the permission path and the prompt are unchanged.
        ToolContract {
            model_description: "Discard working-tree changes for specific paths.",
            side_effect: SideEffectClass::Destructive,
            idempotency: Idempotency::Idempotent,
            postconditions: RESULT_STATUS,
            verification: VerificationMethod::Postconditions,
            ..ToolContract::default()
        }
    }
    fn approval_detail(&self, input: &Value) -> String {
        paths_detail(input, "git restore")
    }
    fn description(&self) -> &'static str {
        "Discard working-tree changes for specific paths with git restore; requires destructive-command approval."
    }
    fn schema(&self) -> Value {
        schema_for::<GitPathInput>()
    }
    fn effects(&self, _input: &Value, _ctx: &ToolContext<'_>) -> Result<Vec<Effect>, ToolError> {
        Ok(vec![Effect::RunCommand(CommandClass::Destructive)])
    }
    async fn invoke(&self, input: Value, ctx: &ToolContext<'_>) -> Result<ToolOutput, ToolError> {
        let input: GitPathInput = parse_input(&input)?;
        if input.paths.is_empty() {
            return Err(ToolError::InvalidInput(
                "paths must contain at least one path".to_string(),
            ));
        }
        let mut args = vec!["restore", "--"];
        args.extend(input.paths.iter().map(String::as_str));
        Ok(cap(run_git(ctx, &args).await?))
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
struct GitCommitInput {
    /// Commit message. Must not contain secrets.
    #[schemars(schema_with = "crate::schema_intent::file_content_string")]
    message: String,
    /// Specific paths to stage and commit. Empty commits already-staged changes.
    #[serde(default)]
    #[schemars(schema_with = "crate::schema_intent::one_or_many_string")]
    paths: Vec<String>,
}

pub struct GitCommit;

#[async_trait]
impl Tool for GitCommit {
    fn name(&self) -> &'static str {
        "git_commit"
    }
    fn contract(&self) -> ToolContract {
        ToolContract {
            model_description: "Create a git commit from staged changes.",
            // A commit writes durable VCS history that outlives the working tree
            // (and is often shared), so it is external write — classified so the
            // argument-repair gate refuses it: a commit's arguments are never
            // silently reshaped.
            side_effect: SideEffectClass::ExternalWrite,
            reversibility: Reversibility::ReversibleWithArtifact,
            idempotency: Idempotency::NonIdempotent,
            // Creating durable history is consequential even though the commit
            // can be reverted or reset with the repository as its artifact.
            confirmation: Confirmation::Always,
            postconditions: RESULT_STATUS,
            verification: VerificationMethod::Postconditions,
            ..ToolContract::default()
        }
    }
    fn approval_detail(&self, input: &Value) -> String {
        paths_detail(input, "git commit")
    }
    fn description(&self) -> &'static str {
        "Commit changes with a message: records the staged changes, or the given paths, as a new \
         commit; rejects secret-bearing messages."
    }
    fn schema(&self) -> Value {
        schema_for::<GitCommitInput>()
    }
    fn effects(&self, _input: &Value, _ctx: &ToolContext<'_>) -> Result<Vec<Effect>, ToolError> {
        Ok(vec![Effect::RunCommand(CommandClass::ProjectWrite)])
    }
    async fn invoke(&self, input: Value, ctx: &ToolContext<'_>) -> Result<ToolOutput, ToolError> {
        let input: GitCommitInput = parse_input(&input)?;
        if contains_secret(&input.message) {
            return Err(ToolError::Failed(
                "commit message appears to contain a secret".to_string(),
            ));
        }
        if !input.paths.is_empty() {
            let mut add_args = vec!["add", "--"];
            add_args.extend(input.paths.iter().map(String::as_str));
            run_git(ctx, &add_args).await?;
        }
        let output = run_git(ctx, &["commit", "-m", &input.message]).await?;
        Ok(cap(output))
    }
}

/// How long one git tool call may run before its process tree is stopped.
const GIT_TIMEOUT: Duration = Duration::from_secs(120);

async fn run_git(ctx: &ToolContext<'_>, args: &[&str]) -> Result<String, ToolError> {
    // De-verbatim spawn cwd (see `Workspace::process_dir`): git on Windows
    // misbehaves with a verbatim `\\?\` working directory.
    let output = run_bounded(
        Path::new("git"),
        args,
        &ctx.workspace.process_dir(),
        &[],
        GIT_TIMEOUT,
    )
    .await
    .map_err(|e| match e {
        BoundedRunError::Spawn(e) => ToolError::Failed(format!("git: {e}")),
        BoundedRunError::TimedOut => ToolError::Failed(format!(
            "git {} did not finish within {}s and was stopped. A command that changes \
             the repository may have partly completed; check `git status` before \
             trying again.",
            args.first().copied().unwrap_or_default(),
            GIT_TIMEOUT.as_secs()
        )),
    })?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    if output.status.success() {
        Ok(stdout.into_owned())
    } else {
        Err(ToolError::Failed(format!("git failed: {stderr}")))
    }
}

#[derive(Debug)]
enum BoundedRunError {
    Spawn(std::io::Error),
    TimedOut,
}

/// Run a program to completion with captured output, a closed stdin and a
/// deadline. The child must not inherit the caller's stdin: under `localpilot
/// rpc` that is the protocol pipe, and a child holding it can wait forever.
/// At the deadline the whole process tree is stopped (hooks, pagers and
/// credential helpers included), not only the immediate child.
async fn run_bounded(
    program: &Path,
    args: &[&str],
    cwd: &Path,
    envs: &[(&str, &str)],
    timeout: Duration,
) -> Result<std::process::Output, BoundedRunError> {
    let mut command = tokio::process::Command::new(program);
    command
        .args(args)
        .current_dir(cwd)
        .envs(envs.iter().copied())
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);
    #[cfg(unix)]
    command.process_group(0);
    let (child, mut tree) = crate::builtins_shell::ProcessTreeGuard::spawn(&mut command)
        .map_err(BoundedRunError::Spawn)?;
    match tokio::time::timeout(timeout, child.wait_with_output()).await {
        Ok(Ok(output)) => {
            tree.disarm();
            Ok(output)
        }
        Ok(Err(e)) => {
            tree.kill().await;
            Err(BoundedRunError::Spawn(e))
        }
        Err(_) => {
            tree.kill().await;
            Err(BoundedRunError::TimedOut)
        }
    }
}

// --- update_plan ------------------------------------------------------------

// These mirror the `update_plan` schema and validate the call shape on
// dispatch; the session reads the plan from the raw input value, so the fields
// are not otherwise accessed.
#[derive(Debug, Deserialize, JsonSchema)]
#[allow(dead_code)]
struct UpdatePlanInput {
    /// The ordered task list shown to the user.
    steps: Vec<PlanStepInput>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[allow(dead_code)]
struct PlanStepInput {
    /// Short imperative description of the task.
    title: String,
    /// One of: `pending`, `in_progress`, `done`.
    status: String,
}

/// Records the task checklist shown to the user. It performs no side effect; the
/// session surfaces the plan to the UI as it changes.
pub struct UpdatePlan;

#[async_trait]
impl Tool for UpdatePlan {
    fn name(&self) -> &'static str {
        "update_plan"
    }
    fn description(&self) -> &'static str {
        "Record or update the task checklist shown to the user. Call it when you \
         start work, whenever a step changes status, and when finishing. Each step \
         has a title and a status of pending, in_progress, or done."
    }
    fn schema(&self) -> Value {
        schema_for::<UpdatePlanInput>()
    }
    fn effects(&self, input: &Value, _ctx: &ToolContext<'_>) -> Result<Vec<Effect>, ToolError> {
        // Validate the shape; the tool has no side effect of its own.
        let _: UpdatePlanInput = parse_input(input)?;
        Ok(Vec::new())
    }
    async fn invoke(&self, _input: Value, _ctx: &ToolContext<'_>) -> Result<ToolOutput, ToolError> {
        Ok(ToolOutput::ok("plan updated"))
    }
}

#[cfg(test)]
mod bounded_run_tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::{run_bounded, BoundedRunError};
    use std::io::Read;
    use std::path::{Path, PathBuf};
    use std::time::{Duration, Instant};

    /// The test that dispatches subprocess roles; spawned copies of this test
    /// binary run only it.
    const ROLE_TEST: &str = "builtins::bounded_run_tests::subprocess_role";
    const ROLE: &str = "LOCALPILOT_BOUNDED_RUN_ROLE";

    fn me() -> PathBuf {
        std::env::current_exe().unwrap()
    }

    fn role_args() -> Vec<&'static str> {
        vec!["--exact", ROLE_TEST, "--nocapture", "--test-threads=1"]
    }

    fn pid_alive(pid: u32) -> bool {
        #[cfg(windows)]
        {
            let out = std::process::Command::new("tasklist")
                .args(["/FI", &format!("PID eq {pid}"), "/NH"])
                .output()
                .unwrap();
            String::from_utf8_lossy(&out.stdout).contains(&pid.to_string())
        }
        #[cfg(not(windows))]
        {
            std::process::Command::new("kill")
                .args(["-0", &pid.to_string()])
                .status()
                .map(|s| s.success())
                .unwrap_or(false)
        }
    }

    /// Not a test of its own: a no-op unless this binary was started in a role.
    #[test]
    fn subprocess_role() {
        let Ok(role) = std::env::var(ROLE) else {
            return;
        };
        match role.as_str() {
            // Started with an open, never-written stdin pipe, as `localpilot rpc`
            // is: run a reader through `run_bounded` and report what it saw.
            "stdin-host" => {
                let rt = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .unwrap();
                let args = role_args();
                let result = rt.block_on(run_bounded(
                    &me(),
                    &args,
                    &std::env::temp_dir(),
                    &[(ROLE, "stdin-reader")],
                    Duration::from_secs(20),
                ));
                match result {
                    Ok(out) if String::from_utf8_lossy(&out.stdout).contains("reader-saw-eof") => {
                        println!("host-ok");
                        std::process::exit(0);
                    }
                    other => {
                        println!("host-failed: {other:?}");
                        std::process::exit(3);
                    }
                }
            }
            // Reads stdin to the end: returns at once on a closed stdin, blocks
            // forever on an inherited pipe nobody writes to.
            "stdin-reader" => {
                let mut buf = Vec::new();
                let _ = std::io::stdin().read_to_end(&mut buf);
                println!("reader-saw-eof");
                std::process::exit(0);
            }
            // Hangs with a descendant, recording the descendant's pid.
            "hang" => {
                let pid_file = std::env::var("LOCALPILOT_BOUNDED_RUN_PID_FILE").unwrap();
                let child = std::process::Command::new(me())
                    .args(role_args())
                    .env(ROLE, "sleep")
                    // Not holding the caller's output pipe, so a surviving
                    // descendant fails the assertion instead of hanging the read.
                    .stdin(std::process::Stdio::null())
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null())
                    .spawn()
                    .unwrap();
                std::fs::write(&pid_file, child.id().to_string()).unwrap();
                std::thread::sleep(Duration::from_secs(600));
                std::process::exit(0);
            }
            // Outlives the 20 s liveness check by far, but not the whole suite, so
            // a descendant that escaped the deadline fails the test instead of
            // holding inherited handles open indefinitely.
            "sleep" => {
                std::thread::sleep(Duration::from_secs(90));
                std::process::exit(0);
            }
            other => panic!("unknown role {other}"),
        }
    }

    #[test]
    fn a_child_never_inherits_the_callers_stdin() {
        // The caller's stdin is an open pipe that is never written or closed,
        // the way `localpilot rpc` holds its protocol pipe.
        let mut host = std::process::Command::new(me())
            .args(role_args())
            .env(ROLE, "stdin-host")
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let _held_open = host.stdin.take();
        let deadline = Instant::now() + Duration::from_secs(60);
        let status = loop {
            if let Some(status) = host.try_wait().unwrap() {
                break Some(status);
            }
            if Instant::now() > deadline {
                break None;
            }
            std::thread::sleep(Duration::from_millis(100));
        };
        let Some(status) = status else {
            let _ = host.kill();
            panic!("the host never finished: the reader inherited its stdin");
        };
        let mut out = String::new();
        host.stdout
            .take()
            .unwrap()
            .read_to_string(&mut out)
            .unwrap();
        assert!(status.success() && out.contains("host-ok"), "{out}");
    }

    #[tokio::test]
    async fn a_hung_child_and_its_descendants_are_stopped_at_the_deadline() {
        let dir = tempfile::tempdir().unwrap();
        let pid_file = dir.path().join("pid");
        let pid_text = pid_file.to_string_lossy().into_owned();
        let args = role_args();
        let started = Instant::now();
        let result = run_bounded(
            &me(),
            &args,
            dir.path(),
            &[
                (ROLE, "hang"),
                ("LOCALPILOT_BOUNDED_RUN_PID_FILE", pid_text.as_str()),
            ],
            Duration::from_secs(5),
        )
        .await;
        assert!(
            matches!(result, Err(BoundedRunError::TimedOut)),
            "{result:?}"
        );
        assert!(started.elapsed() < Duration::from_secs(60));
        let grandchild: u32 = std::fs::read_to_string(&pid_file)
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        let gone = Instant::now() + Duration::from_secs(20);
        while pid_alive(grandchild) && Instant::now() < gone {
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
        assert!(
            !pid_alive(grandchild),
            "descendant {grandchild} outlived the deadline"
        );
    }

    #[tokio::test]
    async fn a_git_error_is_reported_as_before_and_quickly() {
        let dir = tempfile::tempdir().unwrap();
        let started = Instant::now();
        let out = run_bounded(
            Path::new("git"),
            &["log"],
            dir.path(),
            &[],
            Duration::from_secs(30),
        )
        .await
        .unwrap();
        assert!(!out.status.success());
        assert!(String::from_utf8_lossy(&out.stderr).contains("not a git repository"));
        assert!(started.elapsed() < Duration::from_secs(30));
    }
}

#[cfg(test)]
mod tests {
    use super::{binary_placeholder, locate_edit, looks_binary, no_match_notice, EditMiss};

    #[test]
    fn locate_edit_prefers_an_exact_unique_match() {
        let plan = locate_edit("a\nfoo\nb\n", "foo", "bar").unwrap();
        assert_eq!(&"a\nfoo\nb\n"[plan.start..plan.end], "foo");
        assert_eq!(plan.replacement, "bar");
    }

    #[test]
    fn locate_edit_reports_an_exact_ambiguous_match_without_guessing() {
        let miss = locate_edit("x\nx\n", "x", "y").unwrap_err();
        assert!(matches!(miss, EditMiss::Ambiguous { count: 2 }));
    }

    #[test]
    fn locate_edit_applies_a_unique_indent_drifted_block_and_reindents() {
        // The needle is the block uniformly under-indented; the unique tolerant
        // match re-indents the replacement to the file's indentation.
        let haystack = "{\n        a();\n        b();\n}\n";
        let plan = locate_edit(haystack, "a();\nb();", "a();\nc();").unwrap();
        let updated = format!(
            "{}{}{}",
            &haystack[..plan.start],
            plan.replacement,
            &haystack[plan.end..]
        );
        assert_eq!(updated, "{\n        a();\n        c();\n}\n");
    }

    #[test]
    fn locate_edit_refuses_a_non_unique_tolerant_match() {
        // The same indent-drifted block appears twice: anchored matching must
        // refuse it (Ambiguous) rather than edit a best-guess location.
        let haystack = "if a {\n        go();\n}\nif b {\n        go();\n}\n";
        let miss = locate_edit(haystack, "go();", "stop();").unwrap_err();
        // `go();` is an exact substring twice over, so it is reported ambiguous —
        // either way the contract holds: a non-unique match never applies.
        assert!(matches!(miss, EditMiss::Ambiguous { count } if count >= 2));
    }

    #[test]
    fn looks_binary_flags_nul_and_control_heavy_bytes() {
        // A NUL byte alone is decisive, even amid otherwise-printable text.
        assert!(looks_binary(b"glTF\x02\x00\x00\x00\x10rest"));
        assert!(looks_binary(&[0x01, 0x02, 0x03, 0x04, 0x05]));
    }

    #[test]
    fn empty_search_explains_a_literal_query_that_looks_like_a_pattern() {
        let notice = no_match_notice("UpdateServerURL|downloadUrl", false, 829);
        assert!(notice.contains("no matches for literal text"));
        assert!(notice.contains("829 readable text files"));
        assert!(notice.contains("set is_regex=true"));
        let regex = no_match_notice("a|b", true, 1);
        assert!(!regex.contains("is_regex=true"));
        assert!(regex.contains("1 readable text file"));
        assert!(no_match_notice("plain", false, 0).contains("no readable text file"));
    }

    #[test]
    fn looks_binary_passes_text_including_utf8_and_whitespace() {
        assert!(!looks_binary(b""));
        assert!(!looks_binary(b"plain ascii\twith\ttabs\nand\r\nnewlines\n"));
        // High bytes forming valid UTF-8 must not be mistaken for binary.
        assert!(!looks_binary("café — naïve — \u{1F600}".as_bytes()));
    }

    #[test]
    fn binary_placeholder_reports_the_byte_count() {
        assert_eq!(
            binary_placeholder(167_272),
            "<binary data: 167272 bytes, not shown>"
        );
    }
}

// --- delegate ---------------------------------------------------------------

/// Input for [`Delegate`].
#[derive(Debug, Deserialize, JsonSchema)]
struct DelegateInput {
    /// Name of the agent to delegate to, as listed by `localpilot agents list`.
    agent: String,
    /// The task to hand over. Be specific: the agent starts with an empty
    /// context and cannot see this conversation.
    task: String,
}

/// Hand a bounded piece of work to a subagent and get back its summary.
///
/// Declares no effect of its own: the child's own tool calls each declare their
/// effects and are authorized by the child's permission engine, which carries
/// this session's profile. Delegation therefore cannot be a way to perform an
/// effect that would otherwise have been refused — it changes *who* asks, never
/// *what is allowed*.
pub struct Delegate;

#[async_trait]
impl Tool for Delegate {
    fn name(&self) -> &'static str {
        "delegate"
    }
    fn contract(&self) -> ToolContract {
        read_only_contract("Hand a bounded task to a subagent and return its summary.")
    }
    fn approval_detail(&self, input: &Value) -> String {
        string_field_detail(input, "task")
    }
    fn description(&self) -> &'static str {
        "Hand a bounded, self-contained task to a subagent, which works in its own context \
         with a narrower tool set and returns a summary. Use it when a task needs a lot of \
         reading for a small answer. The agent cannot see this conversation, so do not \
         delegate work that needs it or that is cheaper to do yourself."
    }
    fn schema(&self) -> Value {
        schema_for::<DelegateInput>()
    }
    fn effects(&self, _input: &Value, _ctx: &ToolContext<'_>) -> Result<Vec<Effect>, ToolError> {
        // The child's calls carry their own effects through the child's engine.
        Ok(Vec::new())
    }
    async fn invoke(&self, input: Value, ctx: &ToolContext<'_>) -> Result<ToolOutput, ToolError> {
        let input: DelegateInput = parse_input(&input)?;
        let Some(host) = ctx.agents else {
            // A configuration fact, not a failure: nothing was attempted, and
            // doing the work directly is the correct next step.
            return Ok(ToolOutput::ok(
                "delegation is not available in this session: no agent definitions are loaded. \
                 Do the work directly."
                    .to_string(),
            ));
        };
        let agent = input.agent.trim();
        if agent.is_empty() || input.task.trim().is_empty() {
            return Err(ToolError::InvalidInput(
                "both `agent` and `task` are required".to_string(),
            ));
        }
        let available = host.available();
        if !available.iter().any(|(name, _)| name == agent) {
            let names: Vec<&str> = available.iter().map(|(n, _)| n.as_str()).collect();
            return Err(ToolError::InvalidInput(if names.is_empty() {
                format!("no agent named {agent:?}; this session has no agent definitions")
            } else {
                format!(
                    "no agent named {agent:?}; available agents are {}",
                    names.join(", ")
                )
            }));
        }
        match host.run(agent, &input.task).await {
            Ok(summary) => Ok(cap(summary)),
            // A refused or failed delegation is information the model should
            // reason about, not a tool crash — but the status must say so too:
            // the tool worked and the delegation it wrapped did not happen, so
            // this is a reported failure, never `status: success` for work
            // that was not performed.
            Err(reason) => Ok(ToolOutput::ok(format!("delegation did not run: {reason}"))
                .with_outcome(ToolOutcome::ReportedFailure)),
        }
    }
}
