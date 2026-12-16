use serde::Deserialize;
use serde_json::Value;

use crate::attach::{Att, IMAGE};

#[derive(Debug, Deserialize)]
pub struct Record {
    #[serde(rename = "type")]
    pub kind: String,
    pub uuid: Option<String>,
    #[serde(rename = "parentUuid")]
    pub parent_uuid: Option<String>,
    #[serde(rename = "subtype")]
    pub subtype: Option<String>,
    pub timestamp: Option<String>,
    pub cwd: Option<String>,
    #[serde(rename = "isSidechain")]
    pub is_sidechain: Option<bool>,
    #[serde(rename = "isMeta")]
    pub is_meta: Option<bool>,
    #[serde(rename = "isCompactSummary")]
    pub is_compact_summary: Option<bool>,
    pub message: Option<Message>,
    #[serde(rename = "toolUseResult")]
    pub tool_use_result: Option<Value>,
    pub attachment: Option<Attached>,
    /// A turn the API refused: `true` with `terminal_reason: "api_error"`. `subtype` says
    /// `"success"` on the very line, so it is not the question (#651).
    #[serde(rename = "is_error")]
    pub is_error: Option<bool>,
    #[serde(rename = "terminal_reason")]
    pub terminal_reason: Option<String>,
    /// The sentence a refused turn ended with, on the `result` line that says it.
    #[serde(rename = "result")]
    pub result: Option<String>,
    /// A retry the harness is about to make: `system` records of subtype `api_error` (#652).
    /// `error` there is an object; on the `isApiErrorMessage` record below it is the kind's word.
    #[serde(rename = "error")]
    pub error: Option<Value>,
    #[serde(rename = "retryAttempt")]
    pub retry_attempt: Option<u32>,
    #[serde(rename = "maxRetries")]
    pub max_retries: Option<u32>,
    #[serde(rename = "retryInMs")]
    pub retry_in_ms: Option<u64>,
    /// The record that carries the sentence the TUI prints when a turn is refused (#652).
    #[serde(rename = "isApiErrorMessage")]
    pub is_api_error_message: Option<bool>,
    #[serde(rename = "apiErrorStatus")]
    pub api_error_status: Option<u16>,
    /// `"updates"` makes a worded `thinking` block a message the TUI shows (#725).
    #[serde(rename = "thinkingDisplay")]
    pub thinking_display: Option<String>,
}

/// The harness files twelve kinds of `attachment` record and one of them is conversation: a prompt
/// the operator typed while a turn was running, which the turn absorbs and which is written **here
/// and in no `user` record anywhere** — 64 of 64 across this machine's 61 transcripts (#462).
///
/// `origin` is the whole discrimination. The other 230 `queued_command` records are the harness
/// queueing its own background results to itself, and every one of those carries a null origin
/// against a person's `{"kind":"human"}` (#463) — rendering them would bury the conversation under
/// the plumbing on a view pinned to its end, which is what #363 already cost once.
#[derive(Debug, Deserialize)]
pub struct Attached {
    #[serde(rename = "type")]
    pub kind: String,
    pub prompt: Option<Content>,
    pub origin: Option<PromptOrigin>,
    #[serde(rename = "planFilePath")]
    pub plan_file: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct PromptOrigin {
    pub kind: Option<String>,
}

impl Attached {
    fn spoken(&self) -> bool {
        self.kind == "queued_command" && self.origin.as_ref().and_then(|o| o.kind.as_deref()) == Some("human")
    }
}

pub fn queued_prompt(record: &Record) -> Option<&Content> {
    let attached = record.attachment.as_ref()?;
    attached.spoken().then_some(attached.prompt.as_ref()).flatten()
}

/// Whether a `user` record carries the operator's own words, as against a tool's result coming
/// back: the difference between a new turn starting and a turn continuing.
pub fn speaks(record: &Record) -> bool {
    let Some(content) = record.message.as_ref().and_then(|m| m.content.as_ref()) else {
        return false;
    };
    match content {
        Content::Text(text) => !text.is_empty(),
        Content::Blocks(blocks) => blocks.iter().any(|b| matches!(b, ContentBlock::Text { .. })),
    }
}

pub fn take_queued_prompt(record: &mut Record) -> Option<Content> {
    let attached = record.attachment.take()?;
    attached.spoken().then_some(attached.prompt).flatten()
}

#[derive(Debug, Deserialize)]
pub struct Message {
    pub content: Option<Content>,
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
pub enum Content {
    Text(String),
    Blocks(Vec<ContentBlock>),
}

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ContentBlock {
    Text {
        text: String,
    },
    ToolUse {
        id: String,
        name: String,
        #[serde(default)]
        input: Value,
    },
    Image {
        #[serde(default)]
        source: Value,
    },
    ToolResult {
        tool_use_id: String,
        #[serde(default)]
        content: Value,
        #[serde(default)]
        is_error: bool,
    },
    Thinking {
        #[serde(default)]
        thinking: String,
    },
    #[serde(other)]
    Other,
}

/// Every attachment in one record, in the order [`super::ClaudeParser`] meets them. **The two
/// walks have to agree**: an id names an attachment by its ordinal within the record, so a block
/// this yields and the parser skips would hand the next marker somebody else's bytes.
pub fn attachments(record: &Record) -> Vec<Att<'_>> {
    let content = record
        .message
        .as_ref()
        .and_then(|m| m.content.as_ref())
        .or_else(|| queued_prompt(record));
    let Some(Content::Blocks(blocks)) = content else {
        return Vec::new();
    };
    let mut found = Vec::new();
    for block in blocks {
        match block {
            ContentBlock::Image { source } => found.extend(image(source)),
            ContentBlock::ToolResult { content, .. } => found.extend(result_atts(content)),
            _ => {}
        }
    }
    found
}

/// A `Read` of a picture arrives as a `tool_result` whose content array holds an `image` and no
/// text at all, so there is nothing in the result for a reader to go on unless this is named. It
/// is also **512 of the 513 images** on this machine, against a single paste (#248).
pub fn result_atts(content: &Value) -> Vec<Att<'_>> {
    content
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default()
        .iter()
        .filter(|item| item.get("type").and_then(Value::as_str) == Some("image"))
        .filter_map(|item| image(item.get("source")?))
        .collect()
}

pub fn image(source: &Value) -> Option<Att<'_>> {
    Some(Att {
        kind: IMAGE,
        mime: source.get("media_type").and_then(Value::as_str),
        name: None,
        data: source.get("data").and_then(Value::as_str)?,
    })
}

pub fn image_subtype(source: &Value) -> Option<&str> {
    source
        .get("media_type")
        .and_then(Value::as_str)
        .and_then(|m| m.strip_prefix("image/"))
}

pub fn result_text(content: &Value) -> String {
    match content {
        Value::String(s) => s.clone(),
        Value::Array(items) => items
            .iter()
            .filter_map(|i| i.get("text").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

/// Rebuilds a unified diff from the `structuredPatch` hunks Edit/Write leave on the tool result.
pub fn unified_patch(tool_use_result: &Value) -> Option<(Option<String>, String)> {
    let hunks = tool_use_result.get("structuredPatch")?.as_array()?;
    if hunks.is_empty() {
        return None;
    }
    let path = tool_use_result
        .get("filePath")
        .and_then(Value::as_str)
        .map(str::to_string);
    let mut out = String::new();
    for hunk in hunks {
        let old_start = hunk.get("oldStart").and_then(Value::as_u64).unwrap_or(0);
        let old_lines = hunk.get("oldLines").and_then(Value::as_u64).unwrap_or(0);
        let new_start = hunk.get("newStart").and_then(Value::as_u64).unwrap_or(0);
        let new_lines = hunk.get("newLines").and_then(Value::as_u64).unwrap_or(0);
        out.push_str(&format!(
            "@@ -{old_start},{old_lines} +{new_start},{new_lines} @@\n"
        ));
        let lines = hunk
            .get("lines")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or_default();
        for line in lines {
            if let Some(line) = line.as_str() {
                out.push_str(line);
                out.push('\n');
            }
        }
    }
    Some((path, out))
}
