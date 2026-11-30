//! Reads a session's JSONL transcript.
//!
//! The file is append-only and grows without bound, so only its tail is read.
//! Alongside the messages, Claude Code writes single-purpose metadata lines
//! (`ai-title`, `permission-mode`, `worktree-state`, `pr-link`, ...) and those
//! carry most of what the detail pane shows.

use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde_json::Value;

use crate::model::{
    cap_text, ContextUsage, CostState, Detail, Driver, ModelCost, PullRequest, Trace, TraceKind,
    Turn, Worktree, MODEL_SYNTHETIC, PROMPT_CHARS_MAX, PROMPT_SEARCH_BYTES_MAX,
    PROMPT_SEARCH_CHUNK_BYTES, TRANSCRIPT_LINES_MAX, TRANSCRIPT_TAIL_BYTES_MAX,
};

/// Find `projects/*/<session_id>.jsonl`.
///
/// The project directory is the session's cwd with its separators and dots
/// rewritten, but that encoding is undocumented, so the directories are searched
/// instead of reconstructed. Callers cache the result: a session's transcript
/// path does not change while it runs.
pub fn locate(claude_home: &Path, session_id: &str) -> Option<PathBuf> {
    let projects = claude_home.join("projects");
    let entries = std::fs::read_dir(&projects).ok()?;
    let filename = format!("{session_id}.jsonl");
    for entry in entries {
        let Ok(entry) = entry else { continue };
        let candidate = entry.path().join(&filename);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

pub fn read(path: &Path) -> Detail {
    let mut detail = Detail {
        transcript: Some(path.to_path_buf()),
        ..Default::default()
    };

    // The transcript is rewritten on every turn, so its mtime is the session's
    // real last-activity time — cheaper and more reliable than parsing the
    // timestamp strings inside.
    if let Ok(meta) = std::fs::metadata(path) {
        if let Ok(modified) = meta.modified() {
            detail.transcript_age_secs = SystemTime::now()
                .duration_since(modified)
                .ok()
                .map(|d| d.as_secs());
        }
    }

    let lines = match read_tail_lines(path) {
        Ok(lines) => lines,
        Err(err) => {
            detail.read_error = Some(err.to_string());
            return detail;
        }
    };

    parse_lines(&lines, &mut detail);

    // A long turn can push the human's prompt out of the tail window, leaving it
    // full of tool results. Search further back rather than reporting none.
    if detail.last_prompt.is_none() {
        detail.last_prompt = find_prompt_before_tail(path);
    }

    detail
}

/// Scan backwards from where the tail began, one chunk at a time, and stop at the
/// first prompt found. Reads at most `PROMPT_SEARCH_BYTES_MAX` beyond the tail.
fn find_prompt_before_tail(path: &Path) -> Option<String> {
    let mut file = std::fs::File::open(path).ok()?;
    let len = file.metadata().ok()?.len();

    let mut end = len.saturating_sub(TRANSCRIPT_TAIL_BYTES_MAX);
    let floor = end.saturating_sub(PROMPT_SEARCH_BYTES_MAX);

    while end > floor {
        let start = end.saturating_sub(PROMPT_SEARCH_CHUNK_BYTES).max(floor);
        let span = (end - start) as usize;

        file.seek(SeekFrom::Start(start)).ok()?;
        let mut buffer = vec![0u8; span];
        file.read_exact(&mut buffer).ok()?;
        let text = String::from_utf8_lossy(&buffer);

        // Reversed, because the newest prompt in the chunk is the one wanted.
        // The first line is dropped whenever the chunk starts mid-line.
        let mut lines: Vec<&str> = text.lines().collect();
        if start > 0 && !lines.is_empty() {
            lines.remove(0);
        }
        for line in lines.iter().rev() {
            let Ok(entry) = serde_json::from_str::<Value>(line) else {
                continue;
            };
            if entry.get("type").and_then(Value::as_str) != Some("user") {
                continue;
            }
            if entry.get("isSidechain").and_then(Value::as_bool) == Some(true) {
                continue;
            }
            if let Some(text) = user_prompt_text(&entry) {
                return Some(text);
            }
        }

        end = start;
    }
    None
}

/// Read at most the last `TRANSCRIPT_TAIL_BYTES_MAX` and split into lines,
/// dropping the leading fragment when the window lands mid-line.
fn read_tail_lines(path: &Path) -> std::io::Result<Vec<String>> {
    let mut file = std::fs::File::open(path)?;
    let len = file.metadata()?.len();
    let start = len.saturating_sub(TRANSCRIPT_TAIL_BYTES_MAX);
    file.seek(SeekFrom::Start(start))?;

    let mut buffer = Vec::with_capacity(TRANSCRIPT_TAIL_BYTES_MAX as usize);
    file.take(TRANSCRIPT_TAIL_BYTES_MAX)
        .read_to_end(&mut buffer)?;
    let text = String::from_utf8_lossy(&buffer);

    let mut lines: Vec<String> = Vec::new();
    for (index, line) in text.lines().enumerate() {
        if index == 0 && start > 0 {
            continue;
        }
        if line.is_empty() {
            continue;
        }
        lines.push(line.to_string());
    }
    if lines.len() > TRANSCRIPT_LINES_MAX {
        lines.drain(..lines.len() - TRANSCRIPT_LINES_MAX);
    }
    Ok(lines)
}

/// State that only makes sense once every line is read: the prompt a
/// `last-prompt` line points at, and which of the three title kinds won.
#[derive(Default)]
struct Pending {
    prompt_leaf: Option<String>,
    prompts_by_uuid: HashMap<String, String>,
    newest_prompt: Option<String>,
    ai_title: Option<String>,
    custom_title: Option<String>,
    agent_name: Option<String>,
}

impl Pending {
    fn apply(self, detail: &mut Detail) {
        // A title the user set outranks one the model generated.
        detail.title = self.custom_title.or(self.agent_name).or(self.ai_title);
        detail.last_prompt = self
            .prompt_leaf
            .and_then(|uuid| self.prompts_by_uuid.get(&uuid).cloned())
            .or(self.newest_prompt);
    }
}

fn parse_lines(lines: &[String], detail: &mut Detail) {
    let mut pending = Pending::default();

    for line in lines {
        let Ok(entry) = serde_json::from_str::<Value>(line) else {
            continue;
        };

        // Subagent traffic is reported separately; it must not overwrite the
        // parent session's model, usage or prompt.
        if entry.get("isSidechain").and_then(Value::as_bool) == Some(true) {
            continue;
        }

        if let Some(branch) = entry.get("gitBranch").and_then(Value::as_str) {
            if !branch.is_empty() {
                detail.git_branch = Some(branch.to_string());
            }
        }

        parse_entry(&entry, detail, &mut pending);
    }

    pending.apply(detail);
}

fn parse_entry(entry: &Value, detail: &mut Detail, pending: &mut Pending) {
    let field = |key: &str| entry.get(key).and_then(Value::as_str).map(str::to_string);

    match entry.get("type").and_then(Value::as_str).unwrap_or("") {
        "assistant" => parse_assistant(entry, detail),
        "user" => {
            // The prompt is named by a `last-prompt` line rather than being the
            // newest user entry, because tool results are user entries too.
            record_user_traces(entry, detail);
            if let Some(text) = user_prompt_text(entry) {
                if let Some(uuid) = entry.get("uuid").and_then(Value::as_str) {
                    pending
                        .prompts_by_uuid
                        .insert(uuid.to_string(), text.clone());
                }
                pending.newest_prompt = Some(text);
            }
            detail.totals.user_messages += 1;
        }
        "last-prompt" => pending.prompt_leaf = field("leafUuid"),
        "ai-title" => pending.ai_title = field("aiTitle"),
        "custom-title" => pending.custom_title = field("customTitle"),
        "agent-name" => pending.agent_name = field("agentName"),
        "permission-mode" => detail.permission_mode = field("permissionMode"),
        "mode" => detail.mode = field("mode"),
        "worktree-state" => parse_worktree(entry, detail),
        "pr-link" => parse_pull_request(entry, detail),
        "cost-state" => parse_cost_state(entry, detail),
        "system" => parse_system(entry, detail),
        "file-history-delta" => {
            if let Some(path) = field("trackingPath") {
                detail.activity.record_file(PathBuf::from(path));
            }
        }
        _ => {}
    }
}

fn parse_assistant(entry: &Value, detail: &mut Detail) {
    let Some(message) = entry.get("message") else {
        return;
    };

    // A locally-generated message reports zero tokens against no model. Counting
    // it would blank the context gauge and mislabel the model.
    if message.get("model").and_then(Value::as_str) == Some(MODEL_SYNTHETIC) {
        return;
    }

    detail.totals.assistant_messages += 1;
    // Every line of a turn carries the same attribution, and a turn that no
    // skill drives carries none, so the newest line is always the right answer.
    detail.activity.driver = read_driver(entry);
    record_assistant_traces(message, detail);

    if let Some(effort) = entry.get("effort").and_then(Value::as_str) {
        detail.effort = Some(effort.to_string());
    }
    if let Some(model) = message.get("model").and_then(Value::as_str) {
        detail.model = Some(model.to_string());
    }
    let Some(usage) = message.get("usage") else {
        return;
    };

    let field = |key: &str| usage.get(key).and_then(Value::as_u64).unwrap_or(0);
    let current = ContextUsage {
        input: field("input_tokens"),
        cache_read: field("cache_read_input_tokens"),
        cache_creation: field("cache_creation_input_tokens"),
        output: field("output_tokens"),
    };

    detail.totals.output_tokens += current.output;
    detail.totals.cache_creation_tokens += current.cache_creation;
    detail.totals.thinking_tokens += usage
        .get("output_tokens_details")
        .and_then(|d| d.get("thinking_tokens"))
        .and_then(Value::as_u64)
        .unwrap_or(0);
    detail.totals.web_searches += usage
        .get("server_tool_use")
        .and_then(|s| s.get("web_search_requests"))
        .and_then(Value::as_u64)
        .unwrap_or(0);
    if let Some(tier) = usage.get("service_tier").and_then(Value::as_str) {
        detail.service_tier = Some(tier.to_string());
    }

    detail.usage_peak = detail.usage_peak.max(current.total());
    detail.usage = Some(current);
}

/// A skill frames the whole turn, so it wins over one MCP call inside it.
fn read_driver(entry: &Value) -> Option<Driver> {
    let named = |key: &str| {
        entry
            .get(key)
            .and_then(Value::as_str)
            .filter(|name| !name.is_empty())
            .map(str::to_string)
    };
    named("attributionSkill")
        .map(Driver::Skill)
        .or_else(|| named("attributionMcpTool").map(Driver::McpTool))
}

/// The key holding a summary someone wrote for the call. Only Bash, Agent and
/// Monitor carry one.
const TOOL_SUMMARY_KEY: &str = "description";

/// The input keys naming what a call was aimed at, best first. A file path beats
/// a search pattern, and a URL beats the prompt sent with it.
const TOOL_DETAIL_KEYS: [&str; 7] = [
    "file_path",
    "pattern",
    "url",
    "query",
    "skill",
    "command",
    "prompt",
];

/// Thinking, replies, and tool calls, in block order.
fn record_assistant_traces(message: &Value, detail: &mut Detail) {
    let Some(blocks) = message.get("content").and_then(Value::as_array) else {
        return;
    };
    for block in blocks {
        let text = |key: &str| block.get(key).and_then(Value::as_str).unwrap_or("");
        let trace = match block.get("type").and_then(Value::as_str) {
            Some("thinking") => Trace::text(TraceKind::Thinking, text("thinking")),
            Some("text") => Trace::text(TraceKind::Reply, text("text")),
            Some("tool_use") => {
                let Some(name) = block.get("name").and_then(Value::as_str) else {
                    continue;
                };
                tool_trace(name, block.get("input"))
            }
            _ => continue,
        };
        detail.activity.record_trace(trace);
    }
}

fn tool_trace(name: &str, input: Option<&Value>) -> Trace {
    Trace::tool(
        tool_name(name),
        tool_field(input, |map| {
            map.get(TOOL_SUMMARY_KEY).and_then(Value::as_str)
        }),
        tool_field(input, |map| {
            TOOL_DETAIL_KEYS
                .iter()
                .find_map(|key| map.get(*key).and_then(Value::as_str))
                // An MCP call matches none of the keys above, so it falls
                // back to whatever string it does carry.
                .or_else(|| map.values().find_map(Value::as_str))
        }),
    )
}

/// A typed prompt, or the results of tool calls.
fn record_user_traces(entry: &Value, detail: &mut Detail) {
    if let Some(text) = user_prompt_text(entry) {
        detail
            .activity
            .record_trace(Trace::text(TraceKind::Prompt, &text));
        return;
    }
    let Some(blocks) = entry.pointer("/message/content").and_then(Value::as_array) else {
        return;
    };
    for block in blocks {
        if block.get("type").and_then(Value::as_str) == Some("tool_result") {
            let text = block.get("content").map(block_text).unwrap_or_default();
            detail
                .activity
                .record_trace(Trace::text(TraceKind::Result, &text));
        }
    }
}

/// Text of a string or of text blocks.
fn block_text(content: &Value) -> String {
    match content {
        Value::String(text) => text.clone(),
        Value::Array(parts) => parts
            .iter()
            .filter_map(|part| part.get("text").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

/// `mcp__claude_ai_Linear__get_issue` is mostly plumbing. The last segment is
/// the part that names what was called.
fn tool_name(raw: &str) -> String {
    raw.rsplit("__").next().unwrap_or(raw).to_string()
}

/// Pull one input out of a call. Newlines are kept for the preview; the pane
/// flattens the row itself.
fn tool_field<'a>(
    input: Option<&'a Value>,
    pick: impl Fn(&'a serde_json::Map<String, Value>) -> Option<&'a str>,
) -> String {
    input
        .and_then(Value::as_object)
        .and_then(pick)
        .map(cap_text)
        .unwrap_or_default()
}

fn parse_system(entry: &Value, detail: &mut Detail) {
    match entry.get("subtype").and_then(Value::as_str).unwrap_or("") {
        "away_summary" => {
            if let Some(content) = entry.get("content").and_then(Value::as_str) {
                detail.activity.recap = Some(strip_recap_hint(content));
            }
        }
        "turn_duration" => {
            detail.activity.last_turn = Some(Turn {
                duration_ms: entry.get("durationMs").and_then(Value::as_u64).unwrap_or(0),
                messages: entry
                    .get("messageCount")
                    .and_then(Value::as_u64)
                    .unwrap_or(0),
            });
        }
        _ => {}
    }
}

/// The recap ends with a "(disable recaps in /config)" hint meant for the person
/// running that session, not for a dashboard reading it from outside.
fn strip_recap_hint(content: &str) -> String {
    let text = content.trim();
    let Some(open) = text.rfind('(') else {
        return text.to_string();
    };
    if text.ends_with(')') && text[open..].contains("/config") {
        return text[..open].trim_end().to_string();
    }
    text.to_string()
}

/// `cost-state` totals the whole session and bills each model separately, keyed
/// by the full id with the `[1m]` suffix intact. It is the one line that names
/// the variant the session runs; assistant messages carry only the base id.
///
/// Every line restates the running total, so the newest one replaces the last
/// rather than adding to it.
fn parse_cost_state(entry: &Value, detail: &mut Detail) {
    let money = |key: &str| entry.get(key).and_then(Value::as_f64).unwrap_or(0.0);
    let count = |key: &str| entry.get(key).and_then(Value::as_u64).unwrap_or(0);

    let mut models = read_model_costs(entry);
    // Highest cost first, by id where two match, so the pane
    // holds still between refreshes.
    models.sort_by(|a, b| b.cost_usd.total_cmp(&a.cost_usd).then(a.id.cmp(&b.id)));

    detail.cost = Some(CostState {
        cost_usd: money("totalCostUSD"),
        lines_added: count("totalLinesAdded"),
        lines_removed: count("totalLinesRemoved"),
        api_ms: count("totalAPIDuration"),
        api_ms_without_retries: count("totalAPIDurationWithoutRetries"),
        tool_ms: count("totalToolDuration"),
        total_ms: count("totalDuration"),
        models,
    });
}

/// `modelUsage` holds a `hasUnknownModelCost` flag beside the models, so only
/// the keys whose value is an object name a model.
fn read_model_costs(entry: &Value) -> Vec<ModelCost> {
    let Some(billed) = entry.get("modelUsage").and_then(Value::as_object) else {
        return Vec::new();
    };
    billed
        .iter()
        .filter_map(|(id, usage)| {
            let usage = usage.as_object()?;
            Some(ModelCost {
                id: id.clone(),
                cost_usd: usage.get("costUSD").and_then(Value::as_f64).unwrap_or(0.0),
            })
        })
        .collect()
}

fn parse_worktree(entry: &Value, detail: &mut Detail) {
    // Leaving a worktree is recorded as an explicit null, so a null has to clear
    // the worktree the session was in, not be skipped as missing data.
    let state = match entry.get("worktreeSession") {
        Some(Value::Object(_)) => entry.get("worktreeSession").unwrap(),
        _ => {
            detail.worktree = None;
            return;
        }
    };
    let get = |key: &str| {
        state
            .get(key)
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string()
    };
    detail.worktree = Some(Worktree {
        name: get("worktreeName"),
        branch: get("worktreeBranch"),
        original_branch: get("originalBranch"),
        path: get("worktreePath"),
    });
}

fn parse_pull_request(entry: &Value, detail: &mut Detail) {
    let Some(number) = entry.get("prNumber").and_then(Value::as_u64) else {
        return;
    };
    detail.pull_request = Some(PullRequest {
        number,
        url: entry
            .get("prUrl")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        repository: entry
            .get("prRepository")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
    });
}

/// Pull the human's own words out of a `user` entry.
///
/// Returns None for the entries that are mechanically user-role but were not
/// typed by anyone: tool results, injected reminders, and resumption caveats.
fn user_prompt_text(entry: &Value) -> Option<String> {
    if entry.get("isMeta").and_then(Value::as_bool) == Some(true) {
        return None;
    }
    let content = entry.get("message")?.get("content")?;

    let text = match content {
        Value::String(text) => text.clone(),
        Value::Array(blocks) => {
            let mut collected = String::new();
            for block in blocks {
                // Any tool_result block makes this entry tool output, not a prompt.
                if block.get("type").and_then(Value::as_str) == Some("tool_result") {
                    return None;
                }
                if let Some(part) = block.get("text").and_then(Value::as_str) {
                    if !collected.is_empty() {
                        collected.push('\n');
                    }
                    collected.push_str(part);
                }
            }
            collected
        }
        _ => return None,
    };

    let trimmed = text.trim();
    if trimmed.is_empty()
        || trimmed.starts_with("<system-reminder>")
        || trimmed.starts_with("<command-name>")
        || trimmed.starts_with("<local-command")
        || trimmed.starts_with("Caveat:")
    {
        return None;
    }

    let mut out: String = trimmed.chars().take(PROMPT_CHARS_MAX).collect();
    if trimmed.chars().count() > PROMPT_CHARS_MAX {
        out.push('…');
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{one_line, TOOL_DETAIL_CHARS_MAX, TRACE_MAX};

    /// A transcript shaped like the real thing: metadata lines, a tool result
    /// that must not be mistaken for a prompt, and a subagent line that must not
    /// overwrite the parent's state.
    fn fixture() -> Vec<String> {
        [
            r#"{"type":"mode","mode":"normal","sessionId":"s"}"#,
            r#"{"type":"permission-mode","permissionMode":"auto","sessionId":"s"}"#,
            r#"{"type":"ai-title","aiTitle":"generated","sessionId":"s"}"#,
            r#"{"type":"agent-name","agentName":"named","sessionId":"s"}"#,
            r#"{"type":"custom-title","customTitle":"chosen","sessionId":"s"}"#,
            r#"{"type":"user","uuid":"u1","gitBranch":"main","message":{"role":"user","content":"the real prompt"}}"#,
            r#"{"type":"user","uuid":"u2","message":{"role":"user","content":[{"type":"tool_result","content":"ok"}]}}"#,
            r#"{"type":"user","uuid":"u3","message":{"role":"user","content":"<system-reminder>ignore me</system-reminder>"}}"#,
            r#"{"type":"assistant","effort":"high","message":{"model":"claude-opus-5","usage":{"input_tokens":5,"cache_read_input_tokens":90000,"cache_creation_input_tokens":100,"output_tokens":400,"service_tier":"standard","output_tokens_details":{"thinking_tokens":50},"server_tool_use":{"web_search_requests":1}}}}"#,
            r#"{"type":"assistant","isSidechain":true,"message":{"model":"claude-haiku-4-5","usage":{"input_tokens":1,"cache_read_input_tokens":999999,"output_tokens":1}}}"#,
            r#"{"type":"assistant","message":{"model":"claude-opus-5","usage":{"input_tokens":2,"cache_read_input_tokens":50000,"cache_creation_input_tokens":10,"output_tokens":20}}}"#,
            r#"{"type":"pr-link","prNumber":863,"prUrl":"https://example.test/pull/863","prRepository":"example/repo"}"#,
            r#"{"type":"last-prompt","leafUuid":"u1","sessionId":"s"}"#,
        ]
        .iter()
        .map(|line| line.to_string())
        .collect()
    }

    fn parsed() -> Detail {
        let mut detail = Detail::default();
        parse_lines(&fixture(), &mut detail);
        detail
    }

    #[test]
    fn context_comes_from_the_newest_message_and_peak_is_kept() {
        let detail = parsed();
        let usage = detail.usage.expect("usage");
        // The last non-sidechain assistant message, not the largest one.
        assert_eq!(usage.total(), 2 + 50_000 + 10 + 20);
        // The peak survives the drop, which is what compaction looks like.
        assert_eq!(detail.usage_peak, 5 + 90_000 + 100 + 400);
    }

    #[test]
    fn a_subagent_message_does_not_overwrite_the_session() {
        let detail = parsed();
        assert_eq!(detail.model.as_deref(), Some("claude-opus-5"));
        assert!(detail.usage_peak < 999_999);
        // Only the two parent assistant messages are counted.
        assert_eq!(detail.totals.assistant_messages, 2);
    }

    #[test]
    fn a_synthetic_message_does_not_blank_the_context() {
        let mut lines = fixture();
        // Claude Code appends this after an interrupt: zero tokens, no model.
        lines.push(
            r#"{"type":"assistant","message":{"model":"<synthetic>","content":[{"type":"text","text":"No response requested."}],"usage":{"input_tokens":0,"cache_read_input_tokens":0,"cache_creation_input_tokens":0,"output_tokens":0}}}"#
                .to_string(),
        );

        let mut detail = Detail::default();
        parse_lines(&lines, &mut detail);

        assert_eq!(detail.model.as_deref(), Some("claude-opus-5"));
        assert_eq!(detail.usage.expect("usage").total(), 2 + 50_000 + 10 + 20);
        assert_eq!(detail.totals.assistant_messages, 2);
    }

    /// A line as Claude Code writes it, kept whole so the field names stay
    /// checked against the real thing.
    const COST_LINE: &str = r#"{"type":"cost-state","sessionId":"b307a8ab","totalCostUSD":1.2217330000000002,"totalAPIDuration":132206,"totalAPIDurationWithoutRetries":132181,"totalToolDuration":2219,"totalLinesAdded":0,"totalLinesRemoved":0,"totalDuration":366380,"startTime":1787850088308,"modelUsage":{"claude-haiku-4-5-20251001":{"inputTokens":909,"outputTokens":12,"cacheReadInputTokens":0,"cacheCreationInputTokens":0,"webSearchRequests":0,"costUSD":0.000969},"claude-opus-5[1m]":{"inputTokens":540,"outputTokens":9484,"cacheReadInputTokens":1143608,"cacheCreationInputTokens":40916,"webSearchRequests":0,"costUSD":1.2207640000000002},"hasUnknownModelCost":false}}"#;

    fn costed(line: &str) -> CostState {
        let mut lines = fixture();
        lines.push(line.to_string());
        let mut detail = Detail::default();
        parse_lines(&lines, &mut detail);
        detail.cost.expect("cost")
    }

    #[test]
    fn a_cost_state_line_records_the_whole_session() {
        let cost = costed(COST_LINE);

        assert!((cost.cost_usd - 1.221_733).abs() < 1e-9);
        assert_eq!(cost.lines_added, 0);
        assert_eq!(cost.lines_removed, 0);
        assert_eq!(cost.api_ms, 132_206);
        assert_eq!(cost.api_ms_without_retries, 132_181);
        assert_eq!(cost.tool_ms, 2_219);
        assert_eq!(cost.total_ms, 366_380);

        // `hasUnknownModelCost` sits beside the models and is not one of them.
        assert_eq!(cost.models.len(), 2);
        // Highest cost first, whatever order the line listed them in.
        assert_eq!(cost.models[0].id, "claude-opus-5[1m]");
        assert!((cost.models[0].cost_usd - 1.220_764).abs() < 1e-9);
        assert_eq!(cost.models[1].id, "claude-haiku-4-5-20251001");
        assert!((cost.models[1].cost_usd - 0.000_969).abs() < 1e-9);
    }

    /// The `[1m]` variant appears nowhere else in the transcript, so this line
    /// is the only thing standing between a 1M session and a 5x overstated bar.
    #[test]
    fn cost_state_names_the_long_context_variant() {
        assert!(costed(COST_LINE).billed_long("claude-opus-5"));
    }

    #[test]
    fn cost_state_without_the_suffix_is_not_long() {
        let cost = costed(
            r#"{"type":"cost-state","sessionId":"s","modelUsage":{"claude-haiku-4-5-20251001":{"inputTokens":924},"claude-opus-5":{"inputTokens":36627}}}"#,
        );
        assert!(!cost.billed_long("claude-opus-5"));
    }

    /// Each line carries the running total, so summing them would bill the
    /// session several times over.
    #[test]
    fn the_newest_cost_state_replaces_the_last() {
        let mut lines = fixture();
        lines.push(
            r#"{"type":"cost-state","sessionId":"s","totalCostUSD":1.0,"totalDuration":100,"modelUsage":{"claude-haiku-4-5-20251001":{"costUSD":1.0}}}"#
                .to_string(),
        );
        lines.push(
            r#"{"type":"cost-state","sessionId":"s","totalCostUSD":2.5,"totalDuration":900,"modelUsage":{"claude-opus-5":{"costUSD":2.5}}}"#
                .to_string(),
        );

        let mut detail = Detail::default();
        parse_lines(&lines, &mut detail);

        let cost = detail.cost.expect("cost");
        assert!((cost.cost_usd - 2.5).abs() < 1e-9);
        assert_eq!(cost.total_ms, 900);
        assert_eq!(cost.models.len(), 1);
        assert_eq!(cost.models[0].id, "claude-opus-5");
    }

    #[test]
    fn a_cost_state_without_model_usage_keeps_its_totals() {
        let cost = costed(r#"{"type":"cost-state","sessionId":"s","totalCostUSD":0.42}"#);

        assert!((cost.cost_usd - 0.42).abs() < 1e-9);
        assert_eq!(cost.total_ms, 0);
        assert!(cost.models.is_empty());
    }

    /// `parse_lines` drops every sidechain entry before it dispatches, so a
    /// subagent's bill never reaches the parser at all.
    #[test]
    fn a_sidechain_cost_state_never_lands() {
        let mut lines = fixture();
        lines.push(
            r#"{"type":"cost-state","isSidechain":true,"sessionId":"s","totalCostUSD":9.9,"modelUsage":{"claude-opus-5[1m]":{"costUSD":9.9}}}"#
                .to_string(),
        );

        let mut detail = Detail::default();
        parse_lines(&lines, &mut detail);

        assert!(detail.cost.is_none());
    }

    /// The lines the Activity pane reads, in the shape the real transcript
    /// writes them: a recap with its /config trailer, a finished turn, an
    /// attributed tool call, and an edited file.
    fn activity_lines() -> Vec<String> {
        [
            r#"{"type":"system","subtype":"turn_duration","durationMs":418374,"messageCount":135}"#,
            r#"{"type":"system","subtype":"away_summary","content":"Merged main and pushed. Next step is yours. (disable recaps in /config)"}"#,
            r#"{"type":"file-history-delta","trackingPath":"/repo/src/app.rs"}"#,
            r#"{"type":"file-history-delta","trackingPath":"/repo/src/ui/mod.rs"}"#,
            r#"{"type":"file-history-delta","trackingPath":"/repo/src/app.rs"}"#,
            r#"{"type":"assistant","attributionSkill":"pstack:poteto-mode","message":{"model":"claude-opus-5","content":[{"type":"tool_use","name":"Bash","input":{"command":"cargo test\n  --quiet","description":"Run the test suite"}}]}}"#,
            r#"{"type":"assistant","attributionMcpTool":"get_issue","message":{"model":"claude-opus-5","content":[{"type":"tool_use","name":"mcp__claude_ai_Linear__get_issue","input":{"id":"ENG-2766"}}]}}"#,
            r#"{"type":"assistant","isSidechain":true,"message":{"model":"claude-opus-5","content":[{"type":"tool_use","name":"Grep","input":{"pattern":"subagent only"}}]}}"#,
        ]
        .iter()
        .map(|line| line.to_string())
        .collect()
    }

    fn activity() -> crate::model::Activity {
        let mut detail = Detail::default();
        parse_lines(&activity_lines(), &mut detail);
        detail.activity
    }

    #[test]
    fn tool_calls_are_kept_in_the_order_they_ran() {
        let activity = activity();
        assert_eq!(activity.trace.len(), 2);
        // Bash carries both, and both are kept: the summary says why the call
        // ran, and only the command says what it will do.
        assert_eq!(activity.trace[0].name, "Bash");
        assert_eq!(activity.trace[0].summary, "Run the test suite");
        assert_eq!(one_line(&activity.trace[0].text), "cargo test --quiet");
        // An MCP tool keeps its last segment and falls back to its only input.
        assert_eq!(activity.trace[1].name, "get_issue");
        assert_eq!(activity.trace[1].summary, "");
        assert_eq!(activity.trace[1].text, "ENG-2766");
    }

    #[test]
    fn thinking_replies_and_results_are_traced_in_order() {
        let lines: Vec<String> = [
            r#"{"type":"user","uuid":"u1","message":{"role":"user","content":"fix it"}}"#,
            r#"{"type":"assistant","message":{"model":"claude-opus-5","content":[{"type":"thinking","thinking":"look first"}]}}"#,
            r#"{"type":"assistant","message":{"model":"claude-opus-5","content":[{"type":"text","text":"On it."}]}}"#,
            r#"{"type":"assistant","message":{"model":"claude-opus-5","content":[{"type":"tool_use","name":"Bash","input":{"command":"ls"}}]}}"#,
            r#"{"type":"user","message":{"role":"user","content":[{"type":"tool_result","content":[{"type":"text","text":"a\nb"}]}]}}"#,
        ]
        .iter()
        .map(|line| line.to_string())
        .collect();
        let mut detail = Detail::default();
        parse_lines(&lines, &mut detail);
        let kinds: Vec<TraceKind> = detail.activity.trace.iter().map(|t| t.kind).collect();
        assert_eq!(
            kinds,
            [
                TraceKind::Prompt,
                TraceKind::Thinking,
                TraceKind::Reply,
                TraceKind::Tool,
                TraceKind::Result
            ]
        );
        assert_eq!(detail.activity.trace[1].text, "look first");
        assert_eq!(detail.activity.trace[4].text, "a\nb");
    }

    #[test]
    fn a_subagents_tool_calls_stay_out_of_the_parent() {
        assert!(!activity().trace.iter().any(|call| call.name == "Grep"));
    }

    #[test]
    fn the_newest_assistant_line_says_what_is_driving() {
        assert_eq!(
            activity().driver,
            Some(Driver::McpTool("get_issue".to_string()))
        );
    }

    /// A turn nothing drives has to clear the last one's skill, or a finished
    /// skill reads as still running for the rest of the session.
    fn driver_after(extra: &str) -> Option<Driver> {
        let mut lines = activity_lines();
        lines.push(extra.to_string());
        let mut detail = Detail::default();
        parse_lines(&lines, &mut detail);
        detail.activity.driver
    }

    #[test]
    fn an_unattributed_turn_clears_the_driver() {
        assert_eq!(
            driver_after(
                r#"{"type":"assistant","message":{"model":"claude-opus-5","content":[]}}"#
            ),
            None
        );
    }

    #[test]
    fn a_skill_outranks_an_mcp_tool_on_the_same_line() {
        assert_eq!(
            driver_after(
                r#"{"type":"assistant","attributionSkill":"omarchy","attributionMcpTool":"get_issue","message":{"model":"claude-opus-5","content":[]}}"#
            ),
            Some(Driver::Skill("omarchy".to_string()))
        );
    }

    #[test]
    fn the_recap_drops_the_hint_meant_for_that_session() {
        assert_eq!(
            activity().recap.as_deref(),
            Some("Merged main and pushed. Next step is yours.")
        );
    }

    #[test]
    fn the_last_turn_is_read_whole() {
        let turn = activity().last_turn.expect("turn");
        assert_eq!(turn.duration_ms, 418_374);
        assert_eq!(turn.messages, 135);
    }

    #[test]
    fn a_file_edited_twice_is_listed_once_and_moves_to_the_end() {
        let files = activity().files;
        assert_eq!(
            files,
            vec![
                PathBuf::from("/repo/src/ui/mod.rs"),
                PathBuf::from("/repo/src/app.rs"),
            ]
        );
    }

    #[test]
    fn the_activity_ring_stays_bounded() {
        let call = r#"{"type":"assistant","message":{"model":"claude-opus-5","content":[{"type":"tool_use","name":"Read","input":{"file_path":"/repo/src/app.rs"}}]}}"#;
        let lines: Vec<String> = std::iter::repeat_n(call.to_string(), TRACE_MAX * 3).collect();

        let mut detail = Detail::default();
        parse_lines(&lines, &mut detail);
        assert_eq!(detail.activity.trace.len(), TRACE_MAX);
    }

    /// The preview shows the newlines; the row flattens them.
    #[test]
    fn a_multiline_command_keeps_its_lines() {
        let input = serde_json::json!({"command": "first\n  second\n\tthird"});
        let detail = tool_field(Some(&input), |map| {
            map.get("command").and_then(Value::as_str)
        });
        assert_eq!(detail, "first\n  second\n\tthird");
        assert_eq!(one_line(&detail), "first second third");
    }

    /// The open call is copied whole, so what is held has to be the whole thing
    /// up to a cap set well past any real command.
    #[test]
    fn only_a_pathological_command_is_cut() {
        let long = "x".repeat(TOOL_DETAIL_CHARS_MAX * 2);
        let input = serde_json::json!({"command": long});
        let detail = tool_field(Some(&input), |map| {
            map.get("command").and_then(Value::as_str)
        });
        assert_eq!(detail.chars().count(), TOOL_DETAIL_CHARS_MAX + 1);
        assert!(detail.ends_with('…'));
    }

    #[test]
    fn a_title_the_user_set_outranks_a_generated_one() {
        assert_eq!(parsed().title.as_deref(), Some("chosen"));
    }

    #[test]
    fn the_prompt_is_the_one_last_prompt_names() {
        let detail = parsed();
        assert_eq!(detail.last_prompt.as_deref(), Some("the real prompt"));
    }

    #[test]
    fn tool_results_and_injected_text_are_not_prompts() {
        let tool_result = serde_json::json!({
            "type": "user",
            "message": {"role": "user", "content": [{"type": "tool_result", "content": "ok"}]}
        });
        assert_eq!(user_prompt_text(&tool_result), None);

        let reminder = serde_json::json!({
            "type": "user",
            "message": {"role": "user", "content": "<system-reminder>hi</system-reminder>"}
        });
        assert_eq!(user_prompt_text(&reminder), None);

        let meta = serde_json::json!({
            "type": "user", "isMeta": true,
            "message": {"role": "user", "content": "bookkeeping"}
        });
        assert_eq!(user_prompt_text(&meta), None);
    }

    #[test]
    fn metadata_lines_populate_the_detail_pane() {
        let detail = parsed();
        assert_eq!(detail.permission_mode.as_deref(), Some("auto"));
        assert_eq!(detail.mode.as_deref(), Some("normal"));
        assert_eq!(detail.git_branch.as_deref(), Some("main"));
        assert_eq!(detail.effort.as_deref(), Some("high"));
        assert_eq!(detail.service_tier.as_deref(), Some("standard"));
        let pr = detail.pull_request.expect("pr");
        assert_eq!(pr.number, 863);
        assert_eq!(pr.repository, "example/repo");
        assert_eq!(detail.totals.thinking_tokens, 50);
        assert_eq!(detail.totals.web_searches, 1);
    }

    #[test]
    fn leaving_a_worktree_clears_it() {
        let lines: Vec<String> = [
            r#"{"type":"worktree-state","worktreeSession":{"worktreeName":"fix/thing","worktreeBranch":"worktree-fix+thing","originalBranch":"main","worktreePath":"/tmp/wt"}}"#,
            r#"{"type":"worktree-state","worktreeSession":null}"#,
        ]
        .iter()
        .map(|l| l.to_string())
        .collect();

        let mut detail = Detail::default();
        parse_lines(&lines, &mut detail);
        assert!(
            detail.worktree.is_none(),
            "a null worktreeSession must clear the worktree, not leave a blank one"
        );
    }

    #[test]
    fn entering_a_worktree_records_it() {
        let lines = vec![
            r#"{"type":"worktree-state","worktreeSession":{"worktreeName":"fix/thing","worktreeBranch":"worktree-fix+thing","originalBranch":"main","worktreePath":"/tmp/wt"}}"#
                .to_string(),
        ];
        let mut detail = Detail::default();
        parse_lines(&lines, &mut detail);
        let worktree = detail.worktree.expect("worktree");
        assert_eq!(worktree.name, "fix/thing");
        assert_eq!(worktree.original_branch, "main");
    }

    #[test]
    fn an_oversized_prompt_is_truncated_rather_than_held_whole() {
        let long = "x".repeat(PROMPT_CHARS_MAX * 2);
        let entry = serde_json::json!({
            "type": "user",
            "message": {"role": "user", "content": long}
        });
        let text = user_prompt_text(&entry).expect("text");
        assert_eq!(text.chars().count(), PROMPT_CHARS_MAX + 1);
        assert!(text.ends_with('…'));
    }
}
