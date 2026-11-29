//! Canonical message intermediate representation (IR).
//!
//! Mirrors `lexi_cli.message_ir`. A message is an ordered list of typed content
//! parts ([`ContentPart::Text`], [`ContentPart::Image`]); content is lowered to
//! a provider's wire shape via that provider's `content_mapping`, so text chat
//! stays byte-identical while image input is additive. See
//! `docs/spec/message-ir-v0.md`.

use serde_json::{Map, Value};

use crate::template::render_template;

pub const DEFAULT_ROLE: &str = "user";
pub const TEXT: &str = "text";
pub const IMAGE: &str = "image";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ContentPart {
    Text {
        text: String,
    },
    Image {
        url: Option<String>,
        data: Option<String>,    // base64-encoded image bytes
        file_id: Option<String>, // handle from a prior Files-API upload
        media_type: Option<String>,
    },
}

impl ContentPart {
    pub fn type_name(&self) -> &'static str {
        match self {
            ContentPart::Text { .. } => TEXT,
            ContentPart::Image { .. } => IMAGE,
        }
    }

    /// For images: `"file"` (file_id) > `"base64"` (data) > `"url"`.
    pub fn source_kind(&self) -> Option<&'static str> {
        match self {
            ContentPart::Image { data, file_id, .. } => Some(if file_id.is_some() {
                "file"
            } else if data.is_some() {
                "base64"
            } else {
                "url"
            }),
            _ => None,
        }
    }

    pub fn to_value(&self) -> Value {
        let mut m = Map::new();
        match self {
            ContentPart::Text { text } => {
                m.insert("type".into(), Value::from(TEXT));
                m.insert("text".into(), Value::from(text.clone()));
            }
            ContentPart::Image {
                url,
                data,
                file_id,
                media_type,
            } => {
                m.insert("type".into(), Value::from(IMAGE));
                if let Some(u) = url {
                    m.insert("url".into(), Value::from(u.clone()));
                }
                if let Some(d) = data {
                    m.insert("data".into(), Value::from(d.clone()));
                }
                if let Some(f) = file_id {
                    m.insert("file_id".into(), Value::from(f.clone()));
                }
                if let Some(mt) = media_type {
                    m.insert("media_type".into(), Value::from(mt.clone()));
                }
            }
        }
        Value::Object(m)
    }

    /// Variables used to render this part's content-mapping template.
    fn render_vars(&self) -> Map<String, Value> {
        let mut m = Map::new();
        match self {
            ContentPart::Text { text } => {
                m.insert("text".into(), Value::from(text.clone()));
            }
            ContentPart::Image {
                url,
                data,
                file_id,
                media_type,
            } => {
                let mt = media_type.clone().unwrap_or_default();
                let data_uri = match data {
                    Some(d) => format!("data:{mt};base64,{d}"),
                    None => url.clone().unwrap_or_default(),
                };
                m.insert("url".into(), Value::from(url.clone().unwrap_or_default()));
                m.insert("data".into(), Value::from(data.clone().unwrap_or_default()));
                m.insert(
                    "file_id".into(),
                    Value::from(file_id.clone().unwrap_or_default()),
                );
                m.insert("media_type".into(), Value::from(mt));
                m.insert("data_uri".into(), Value::from(data_uri));
            }
        }
        m
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Message {
    pub role: String,
    pub content: Vec<ContentPart>,
}

impl Message {
    pub fn to_value(&self) -> Value {
        let mut m = Map::new();
        m.insert("role".into(), Value::from(self.role.clone()));
        m.insert(
            "content".into(),
            Value::Array(self.content.iter().map(ContentPart::to_value).collect()),
        );
        Value::Object(m)
    }
}

/// Build a single-text-part message (the common case).
pub fn text_message(text: &str, role: &str) -> Message {
    Message {
        role: role.to_string(),
        content: vec![ContentPart::Text {
            text: text.to_string(),
        }],
    }
}

/// Parse a content-part dict (`type: text` or `type: image`).
pub fn part_from_dict(data: &Value) -> Result<ContentPart, String> {
    let part_type = data.get("type").and_then(Value::as_str).unwrap_or(TEXT);
    match part_type {
        TEXT => Ok(ContentPart::Text {
            text: data
                .get("text")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
        }),
        IMAGE => {
            let media_type = data
                .get("media_type")
                .and_then(Value::as_str)
                .map(String::from);
            if let Some(f) = data.get("file_id").and_then(Value::as_str) {
                Ok(ContentPart::Image {
                    url: None,
                    data: None,
                    file_id: Some(f.to_string()),
                    media_type,
                })
            } else if let Some(d) = data.get("data").and_then(Value::as_str) {
                Ok(ContentPart::Image {
                    url: None,
                    data: Some(d.to_string()),
                    file_id: None,
                    media_type,
                })
            } else {
                Ok(ContentPart::Image {
                    url: Some(
                        data.get("url")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string(),
                    ),
                    data: None,
                    file_id: None,
                    media_type,
                })
            }
        }
        other => Err(format!(
            "unsupported content part type {other:?} (supported: \"text\", \"image\")"
        )),
    }
}

/// Parse a canonical message dict (content: list | string sugar | absent).
pub fn message_from_dict(data: &Value) -> Message {
    let role = data
        .get("role")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or(DEFAULT_ROLE)
        .to_string();
    let content = data.get("content");
    let parts = match content {
        Some(Value::String(s)) => vec![ContentPart::Text { text: s.clone() }],
        Some(Value::Array(a)) => a
            .iter()
            .map(|p| {
                if p.is_object() {
                    part_from_dict(p).unwrap_or_else(|_| ContentPart::Text {
                        text: p.to_string(),
                    })
                } else {
                    ContentPart::Text {
                        text: value_to_plain_string(p),
                    }
                }
            })
            .collect(),
        Some(Value::Null) | None => vec![ContentPart::Text {
            text: String::new(),
        }],
        Some(other) => vec![ContentPart::Text {
            text: value_to_plain_string(other),
        }],
    };
    Message {
        role,
        content: parts,
    }
}

fn value_to_plain_string(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

/// Upgrade a legacy prompt payload (`{prompt, role, ...}`) into a Message.
pub fn normalize_prompt_payload(payload: &Value) -> Message {
    let text = payload.get("prompt").and_then(Value::as_str).unwrap_or("");
    let role = payload
        .get("role")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or(DEFAULT_ROLE);
    text_message(text, role)
}

/// Concatenate the text of all text parts (joiner `""`).
pub fn text_of(message: &Message) -> String {
    message
        .content
        .iter()
        .filter_map(|p| match p {
            ContentPart::Text { text } => Some(text.as_str()),
            _ => None,
        })
        .collect()
}

/// Lower a text-only message to `{prompt, role}` bindings (no provider mapping).
pub fn to_prompt_bindings(message: &Message) -> Result<Value, String> {
    for part in &message.content {
        if !matches!(part, ContentPart::Text { .. }) {
            return Err(format!(
                "to_prompt_bindings supports only text parts; got {}",
                part.type_name()
            ));
        }
    }
    let mut m = Map::new();
    m.insert("role".into(), Value::from(message.role.clone()));
    m.insert("prompt".into(), Value::from(text_of(message)));
    Ok(Value::Object(m))
}

/// Pick a part's wire template: a `by_source` sub-template keyed by the part's
/// `source_kind` (image url vs base64), else the flat `template`.
fn select_template<'a>(part: &ContentPart, spec: &'a Value) -> Option<&'a Value> {
    match spec.get("by_source") {
        Some(by_source) => part
            .source_kind()
            .and_then(|kind| by_source.get(kind))
            .and_then(|sub| sub.get("template")),
        None => spec.get("template"),
    }
}

/// Render one content part into a provider's wire shape via its template.
fn lower_content_part(part: &ContentPart, parts_mapping: &Map<String, Value>) -> Value {
    match parts_mapping
        .get(part.type_name())
        .and_then(|spec| select_template(part, spec))
    {
        Some(template) => render_template(template, &part.render_vars()),
        None => part.to_value(), // no mapping: best-effort passthrough
    }
}

/// Lower a Message to template bindings, provider-aware.
///
/// Returns `{role, content, prompt}` (content a string when `text_only_as_string`
/// and the message is a single text part, else a list of lowered parts). Falls
/// back to `{role, prompt}` when `content_mapping` is absent.
pub fn lower_message(message: &Message, content_mapping: Option<&Value>) -> Value {
    let mapping = match content_mapping.and_then(Value::as_object) {
        Some(m) => m,
        None => {
            let mut out = Map::new();
            out.insert("role".into(), Value::from(message.role.clone()));
            out.insert("prompt".into(), Value::from(text_of(message)));
            return Value::Object(out);
        }
    };

    let empty = Map::new();
    let parts_mapping = mapping
        .get("parts")
        .and_then(Value::as_object)
        .unwrap_or(&empty);
    let text_only_as_string = mapping
        .get("text_only_as_string")
        .and_then(Value::as_bool)
        .unwrap_or(false);

    let content = if text_only_as_string
        && message.content.len() == 1
        && matches!(message.content[0], ContentPart::Text { .. })
    {
        match &message.content[0] {
            ContentPart::Text { text } => Value::from(text.clone()),
            _ => unreachable!(),
        }
    } else {
        Value::Array(
            message
                .content
                .iter()
                .map(|p| lower_content_part(p, parts_mapping))
                .collect(),
        )
    };

    let mut out = Map::new();
    out.insert("role".into(), Value::from(message.role.clone()));
    out.insert("content".into(), content);
    out.insert("prompt".into(), Value::from(text_of(message)));
    Value::Object(out)
}

// ---------------------------------------------------------------------------
// Threads (v0.3): a conversation — a system prompt and user/assistant turns.
// ---------------------------------------------------------------------------

/// `content_mapping` for one role: the mapping with its `by_role.<role>`
/// overlay (`parts` merged by part type, other keys replaced).
fn role_content_mapping(content_mapping: Option<&Value>, role: &str) -> Option<Value> {
    let base = content_mapping?.as_object()?;
    let mut out = base.clone();
    out.remove("by_role");
    if let Some(over) = base
        .get("by_role")
        .and_then(|b| b.get(role))
        .and_then(Value::as_object)
    {
        for (k, v) in over {
            match (k.as_str(), out.get_mut(k), v) {
                ("parts", Some(Value::Object(parts)), Value::Object(vparts)) => {
                    for (pk, pv) in vparts {
                        parts.insert(pk.clone(), pv.clone());
                    }
                }
                _ => {
                    out.insert(k.clone(), v.clone());
                }
            }
        }
    }
    Some(Value::Object(out))
}

/// Lower a conversation into body paths for this API, as a
/// [`crate::PromptLayer`]. `thread` is `{system?: text, messages: [{role:
/// user|assistant, content}]}` (content a string or a list of parts, as in
/// [`message_from_dict`]); it ends with a user message, and assistant
/// messages carry text only.
///
/// The definition's `messages_mapping` says where it goes:
///
/// ```yaml
/// messages_mapping:
///   path: messages            # the body field that holds the list
///   system: { path: system }  # the system prompt in its own field…
///   # system: { as: first_message }   # …or as a first {role: system} message
///   roles: { assistant: model }       # optional: role names this API uses
/// ```
///
/// Each message is lowered through `content_mapping` (with its `by_role`
/// overlay for that role) and rendered with the list property's `x-render`
/// template item (default `{role, content}`).
pub fn lower_thread(api_def: &Value, thread: &Value) -> Result<crate::PromptLayer, String> {
    let mapping = api_def
        .get("messages_mapping")
        .and_then(Value::as_object)
        .ok_or("this API takes no conversation (its definition has no messages_mapping)")?;
    let path = mapping
        .get("path")
        .and_then(Value::as_str)
        .unwrap_or("messages");
    let messages = thread
        .get("messages")
        .and_then(Value::as_array)
        .ok_or("a thread is {system?, messages: [...]}")?;
    if messages.is_empty() {
        return Err("a thread needs at least one message".into());
    }
    let default_template = serde_json::json!({ "role": "{{role}}", "content": "{{content}}" });
    let top = path.split('.').next().unwrap_or(path);
    let template = api_def
        .pointer(&format!(
            "/request/body_schema/properties/{top}/x-render/template/0"
        ))
        .cloned()
        .unwrap_or(default_template);
    let roles = mapping.get("roles").and_then(Value::as_object);
    let role_name = |r: &str| -> Value {
        roles
            .and_then(|m| m.get(r))
            .cloned()
            .unwrap_or_else(|| Value::from(r))
    };
    let content_mapping = api_def.get("content_mapping");
    let mut list = Vec::new();
    for (i, m) in messages.iter().enumerate() {
        let msg = message_from_dict(m);
        match msg.role.as_str() {
            "user" | "assistant" => {}
            "system" => {
                return Err(format!(
                "message {}: put the system prompt in the thread's `system`, not in its messages",
                i + 1
            ))
            }
            other => {
                return Err(format!(
                    "message {}: role {other:?} isn't user or assistant",
                    i + 1
                ))
            }
        }
        if msg.role == "assistant" && msg.content.iter().any(|p| p.type_name() != TEXT) {
            return Err(format!(
                "message {}: an assistant message can carry only text (for now)",
                i + 1
            ));
        }
        let cm = role_content_mapping(content_mapping, &msg.role);
        let mut vars = match lower_message(&msg, cm.as_ref()) {
            Value::Object(o) => o,
            _ => Map::new(),
        };
        vars.insert("role".into(), role_name(&msg.role));
        list.push(render_template(&template, &vars));
    }
    if messages
        .last()
        .map(|m| message_from_dict(m).role != "user")
        .unwrap_or(true)
    {
        return Err("a thread ends with a user message".into());
    }
    let mut layer = crate::PromptLayer {
        paths: vec![(path.to_string(), Value::Array(list))],
        prepend: Vec::new(),
    };
    let system = thread
        .get("system")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty());
    if let Some(system) = system {
        let spec = mapping.get("system").and_then(Value::as_object);
        match (
            spec.and_then(|s| s.get("path")).and_then(Value::as_str),
            spec.and_then(|s| s.get("as")).and_then(Value::as_str),
        ) {
            (Some(p), _) => layer.paths.push((p.to_string(), Value::from(system))),
            (None, Some("first_message")) => {
                let mut vars = Map::new();
                vars.insert(
                    "role".into(),
                    spec.and_then(|s| s.get("role"))
                        .cloned()
                        .unwrap_or_else(|| Value::from("system")),
                );
                vars.insert("content".into(), Value::from(system));
                layer
                    .prepend
                    .push((path.to_string(), render_template(&template, &vars)));
            }
            _ => return Err("this API has no system prompt (messages_mapping.system)".into()),
        }
    }
    Ok(layer)
}

#[cfg(test)]
mod thread_tests {
    use super::*;
    use serde_json::json;

    fn api(system: Value) -> Value {
        json!({
            "request": { "body_schema": { "properties": {
                "input": { "type": "array", "x-render": { "template": [{ "role": "{{role}}", "content": "{{content}}" }] } }
            } } },
            "messages_mapping": { "path": "input", "system": system },
            "content_mapping": {
                "parts": { "text": { "template": { "type": "input_text", "text": "{{text}}" } } },
                "by_role": { "assistant": { "parts": { "text": { "template": { "type": "output_text", "text": "{{text}}" } } } } }
            }
        })
    }

    #[test]
    fn a_thread_lowers_each_turn_by_its_role() {
        let layer = lower_thread(
            &api(json!({ "path": "instructions" })),
            &json!({ "system": "Be brief.", "messages": [
                { "role": "user", "content": "Hi" },
                { "role": "assistant", "content": "Hello!" },
                { "role": "user", "content": "And now?" }
            ] }),
        )
        .unwrap();
        assert_eq!(
            layer.paths,
            vec![
                (
                    "input".to_string(),
                    json!([
                        { "role": "user", "content": [{ "type": "input_text", "text": "Hi" }] },
                        { "role": "assistant", "content": [{ "type": "output_text", "text": "Hello!" }] },
                        { "role": "user", "content": [{ "type": "input_text", "text": "And now?" }] }
                    ])
                ),
                ("instructions".to_string(), json!("Be brief.")),
            ]
        );
        assert!(layer.prepend.is_empty());
    }

    #[test]
    fn the_system_prompt_can_be_a_first_message() {
        let layer = lower_thread(
            &api(json!({ "as": "first_message" })),
            &json!({ "system": "S", "messages": [{ "role": "user", "content": "Q" }] }),
        )
        .unwrap();
        assert_eq!(
            layer.prepend,
            vec![(
                "input".to_string(),
                json!({ "role": "system", "content": "S" })
            )]
        );
    }

    #[test]
    fn bad_threads_are_refused() {
        let a = api(json!({ "path": "instructions" }));
        let ends_with_assistant = json!({ "messages": [
            { "role": "user", "content": "Q" }, { "role": "assistant", "content": "A" }
        ] });
        assert!(lower_thread(&a, &ends_with_assistant)
            .unwrap_err()
            .contains("ends with a user"));
        let system_in_list = json!({ "messages": [{ "role": "system", "content": "S" }] });
        assert!(lower_thread(&a, &system_in_list)
            .unwrap_err()
            .contains("thread's `system`"));
        let image_reply = json!({ "messages": [
            { "role": "user", "content": "Q" },
            { "role": "assistant", "content": [{ "type": "image", "url": "u" }] },
            { "role": "user", "content": "Q2" }
        ] });
        assert!(lower_thread(&a, &image_reply)
            .unwrap_err()
            .contains("only text"));
        assert!(lower_thread(&json!({}), &ends_with_assistant)
            .unwrap_err()
            .contains("no conversation"));
    }
}
