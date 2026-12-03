//! Coding-agent drivers (`docs/agent-abstraction.md` §6): a driver file in
//! `lexi-core/agents/` says how Lexi talks to one kind of agent CLI. This
//! module is the pure part for `kind: exec` drivers — one headless run per
//! turn: the command line from a driver and a request
//! ([`agent_invocation`]) and the events in one line of its JSON Lines
//! output ([`agent_events`]) — and [`validate_driver`]. `lexi-host`
//! (`lexi_host::agents`) runs the process.
//!
//! ```yaml
//! name: claude-code
//! title: Claude Code
//! kind: exec
//! command: [claude, -p, --output-format, stream-json, --verbose]
//! args:                      # in order, each when its value is there
//!   - { flag: --model, from: model }
//!   - { flag: --permission-mode, from: access, map: { read: plan, write: acceptEdits } }
//!   - { flag: --resume, from: thread }
//!   - { before: [resume], from: thread }          # positional
//!   - { flag: -c, from: settings.effort, format: "model_reasoning_effort={}" }
//!   - { flag: --json }                            # always
//! prompt: { as: stdin }      # or { as: last_arg }; `arg: "-"` also passes `-`
//! env: { remove: [ANTHROPIC_API_KEY] }   # Lexi's keys never reach it…
//! keys: { anthropic: ANTHROPIC_API_KEY } # …unless it's billed to one (§5)
//! detect: { version: [claude, --version], signed_in: [claude, auth, status] }
//! events:
//!   session_id: { match: { type: system }, path: session_id }
//!   delta: { match: { type: stream_event }, path: event.delta.text }
//!   steps:
//!     - { match: { type: assistant }, items_path: message.content,
//!         item_filter: { type: tool_use }, label: "{name} {input.file_path|input.command}" }
//!   final:
//!     match: { type: result }
//!     text: result
//!     error: { when: { is_error: true }, path: errors }
//!     metadata: { cost_usd: total_cost_usd }
//!   errors:
//!     - { match: { type: error }, path: message }
//! ```

use serde_json::{json, Map, Value};

use crate::path::get_path;

/// A request value as an argument: strings as they are, numbers and
/// booleans as text; null, empty strings and anything else are absent.
fn arg_text(v: Option<&Value>) -> Option<String> {
    match v? {
        Value::String(s) if !s.is_empty() => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

/// One run's command line: `req` is `{message, folder, access?, model?,
/// thread?, system?, settings?}` (`thread`: the agent's own conversation to
/// resume). Returns `{argv, workdir, stdin?,
/// env_remove}` — the program and its arguments, the folder to run in, the
/// message on standard input (`prompt: {as: stdin}`, the default) and the
/// environment variables to leave out. An error says what's wrong with the
/// request for this agent (an access mode it doesn't have).
pub fn agent_invocation(def: &Value, req: &Value) -> Result<Value, String> {
    let name = def
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or("this agent");
    let mut argv: Vec<String> = def
        .get("command")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|v| v.as_str().map(String::from))
        .collect();
    if argv.is_empty() {
        return Err(format!("{name}: the definition has no command"));
    }
    for spec in def
        .get("args")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let Some(from) = spec.get("from").and_then(Value::as_str) else {
            // No `from`: always there.
            if let Some(flag) = spec.get("flag").and_then(Value::as_str) {
                argv.push(flag.to_string());
            }
            continue;
        };
        let Some(mut value) = arg_text(get_path(req, from)) else {
            continue;
        };
        if let Some(map) = spec.get("map").and_then(Value::as_object) {
            match map.get(&value) {
                Some(Value::Null) => continue,
                Some(v) => match arg_text(Some(v)) {
                    Some(t) => value = t,
                    None => continue,
                },
                None => {
                    let known: Vec<&str> = map.keys().map(String::as_str).collect();
                    return Err(format!(
                        "{name} has no {from} {value:?} (it has: {})",
                        known.join(", ")
                    ));
                }
            }
        }
        if let Some(f) = spec.get("format").and_then(Value::as_str) {
            value = f.replace("{}", &value);
        }
        if let Some(flag) = spec.get("flag").and_then(Value::as_str) {
            argv.push(flag.to_string());
        }
        for b in spec
            .get("before")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
        {
            argv.push(b.to_string());
        }
        argv.push(value);
    }
    let message = req
        .get("message")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let how = def
        .pointer("/prompt/as")
        .and_then(Value::as_str)
        .unwrap_or("stdin");
    let mut out = json!({
        "argv": argv,
        "workdir": req.get("folder").cloned().unwrap_or(Value::Null),
        "env_remove": def.pointer("/env/remove").cloned().unwrap_or_else(|| json!([])),
    });
    match how {
        "last_arg" => out["argv"]
            .as_array_mut()
            .unwrap()
            .push(Value::from(message)),
        "stdin" => {
            // Some CLIs read stdin only when told to (`-`).
            if let Some(a) = def.pointer("/prompt/arg").and_then(Value::as_str) {
                out["argv"].as_array_mut().unwrap().push(Value::from(a));
            }
            out["stdin"] = Value::from(message)
        }
        other => return Err(format!("{name}: unknown prompt.as {other:?}")),
    }
    Ok(out)
}

/// Whether `event` has every `path: value` in `rule.match`.
fn matches(event: &Value, cond: Option<&Value>) -> bool {
    match cond.and_then(Value::as_object) {
        None => true,
        Some(m) => m.iter().all(|(p, want)| get_path(event, p) == Some(want)),
    }
}

/// A value as display text: strings as they are, arrays joined, the rest as
/// compact JSON.
fn text_of(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Array(a) => a.iter().map(text_of).collect::<Vec<_>>().join("; "),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

/// `"{name} {input.file_path|input.command}"` filled from `item`: each
/// `{a|b}` is the first of its paths that's there (else nothing), on one
/// line (its first), spaces collapsed. (The host shortens it for display,
/// after taking the workspace's path out of it.)
fn render_label(template: &str, item: &Value) -> String {
    let mut out = String::new();
    let mut rest = template;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        let Some(close) = rest[open..].find('}') else {
            out.push_str(&rest[open..]);
            rest = "";
            break;
        };
        let alts = &rest[open + 1..open + close];
        let v = alts
            .split('|')
            .filter_map(|p| get_path(item, p.trim()))
            .find(|v| !v.is_null());
        if let Some(v) = v {
            out.push_str(&text_of(v));
        }
        rest = &rest[open + close + 1..];
    }
    out.push_str(rest);
    out.lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// The items a rule applies to: `items_path` filtered by `item_filter`, or
/// the event itself.
fn rule_items<'a>(event: &'a Value, rule: &Value) -> Vec<&'a Value> {
    match rule.get("items_path").and_then(Value::as_str) {
        Some(p) => get_path(event, p)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter(|it| matches(it, rule.get("item_filter")))
            .collect(),
        None => vec![event],
    }
}

/// The events in one line of an agent's output (`events:` in its
/// definition), in order: `{kind: "session", id}`, `{kind: "delta", text}`
/// (live text), `{kind: "text", text}` (a whole piece of the answer),
/// `{kind: "step", label}` (a tool call or command), `{kind: "error", text}`
/// and `{kind: "final", text?, error?, metadata}` (the run's end). A line
/// that isn't JSON, or matches nothing, gives none.
pub fn agent_events(def: &Value, line: &str) -> Vec<Value> {
    let Ok(event) = serde_json::from_str::<Value>(line.trim()) else {
        return Vec::new();
    };
    let ev = &def["events"];
    let mut out = Vec::new();
    let rule = |name: &str| ev.get(name).filter(|r| matches(&event, r.get("match")));

    if let Some(r) = rule("session_id") {
        if let Some(id) = r
            .get("path")
            .and_then(Value::as_str)
            .and_then(|p| arg_text(get_path(&event, p)))
        {
            out.push(json!({ "kind": "session", "id": id }));
        }
    }
    if let Some(r) = rule("delta") {
        if let Some(t) = r
            .get("path")
            .and_then(Value::as_str)
            .and_then(|p| get_path(&event, p))
            .and_then(Value::as_str)
            .filter(|t| !t.is_empty())
        {
            out.push(json!({ "kind": "delta", "text": t }));
        }
    }
    if let Some(r) = rule("text") {
        let field = r.get("field").and_then(Value::as_str);
        let path = r.get("path").and_then(Value::as_str);
        for it in rule_items(&event, r) {
            let t = match (field, path) {
                (Some(f), _) => get_path(it, f),
                (None, Some(p)) => get_path(it, p),
                _ => None,
            };
            if let Some(t) = t.and_then(Value::as_str).filter(|t| !t.trim().is_empty()) {
                out.push(json!({ "kind": "text", "text": t }));
            }
        }
    }
    for r in ev
        .get("steps")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|r| matches(&event, r.get("match")))
    {
        let template = r.get("label").and_then(Value::as_str).unwrap_or("{name}");
        for it in rule_items(&event, r) {
            let label = render_label(template, it);
            if !label.is_empty() {
                out.push(json!({ "kind": "step", "label": label }));
            }
        }
    }
    for r in ev
        .get("errors")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|r| matches(&event, r.get("match")))
    {
        let text = r
            .get("path")
            .and_then(Value::as_str)
            .and_then(|p| get_path(&event, p))
            .map(text_of)
            .filter(|t| !t.trim().is_empty())
            .unwrap_or_else(|| "the agent reported an error".to_string());
        out.push(json!({ "kind": "error", "text": text }));
    }
    if let Some(r) = rule("final") {
        let mut fin = Map::new();
        fin.insert("kind".into(), Value::from("final"));
        if let Some(t) = r
            .get("text")
            .and_then(Value::as_str)
            .and_then(|p| get_path(&event, p))
            .and_then(Value::as_str)
        {
            fin.insert("text".into(), Value::from(t));
        }
        if let Some(e) = r.get("error") {
            let when = e.get("when").is_some_and(|w| matches(&event, Some(w)));
            let unless = e.get("unless").is_some_and(|u| !matches(&event, Some(u)));
            if when || unless {
                let text = e
                    .get("path")
                    .and_then(Value::as_str)
                    .and_then(|p| get_path(&event, p))
                    .map(text_of)
                    .filter(|t| !t.trim().is_empty())
                    .or_else(|| {
                        e.get("label")
                            .and_then(Value::as_str)
                            .map(|l| render_label(l, &event))
                    })
                    .unwrap_or_else(|| "the agent stopped with an error".to_string());
                fin.insert("error".into(), Value::from(text));
            }
        }
        let mut meta = Map::new();
        for (k, p) in r
            .get("metadata")
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
        {
            if let Some(v) = p
                .as_str()
                .and_then(|p| get_path(&event, p))
                .filter(|v| !v.is_null())
            {
                meta.insert(k.clone(), v.clone());
            }
        }
        fin.insert("metadata".into(), Value::Object(meta));
        out.push(Value::Object(fin));
    }
    out
}

/// What's wrong with a driver file (none: it's fine): its name and kind
/// (`exec`, or `acp`: see `crate::acp`), a command, its args, how the prompt is passed, the variables
/// it takes keys in, its checks and its events.
pub fn validate_driver(def: &Value) -> Vec<String> {
    let mut errors = Vec::new();
    if !def
        .get("name")
        .and_then(Value::as_str)
        .is_some_and(|n| !n.trim().is_empty())
    {
        errors.push("Missing or empty 'name'.".into());
    }
    let kind = def.get("kind").and_then(Value::as_str);
    match kind {
        Some("exec") | Some("acp") => {}
        Some(k) => errors.push(format!("'kind' is exec or acp, not {k:?}.")),
        None => errors.push("Missing 'kind' (exec or acp).".into()),
    }
    let strings = |v: Option<&Value>| {
        v.and_then(Value::as_array).is_some_and(|a| {
            !a.is_empty() && a.iter().all(|v| v.as_str().is_some_and(|s| !s.is_empty()))
        })
    };
    if !strings(def.get("command")) {
        errors.push("'command' must be a non-empty list of strings.".into());
    }
    if let Some(args) = def.get("args") {
        match args.as_array() {
            None => errors.push("'args' must be a list.".into()),
            Some(a) => {
                for (i, spec) in a.iter().enumerate() {
                    let from = spec.get("from").and_then(Value::as_str).is_some();
                    let flag = spec.get("flag").and_then(Value::as_str).is_some();
                    if !from && !flag {
                        errors.push(format!(
                            "'args[{i}]' needs 'from' (the request value it passes) or a 'flag' (always passed)."
                        ));
                    }
                }
            }
        }
    }
    if let Some(how) = def.pointer("/prompt/as").and_then(Value::as_str) {
        if how != "stdin" && how != "last_arg" {
            errors.push(format!("'prompt.as' is stdin or last_arg, not {how:?}."));
        }
    }
    if let Some(keys) = def.get("keys") {
        let ok = keys.as_object().is_some_and(|m| {
            m.values()
                .all(|v| v.as_str().is_some_and(|s| !s.is_empty()))
        });
        if !ok {
            errors.push("'keys' maps a provider to the variable its key goes in ({anthropic: ANTHROPIC_API_KEY}).".into());
        }
    }
    for k in ["version", "signed_in"] {
        if let Some(v) = def.get("detect").and_then(|d| d.get(k)) {
            if !strings(Some(v)) {
                errors.push(format!(
                    "'detect.{k}' must be a command: a non-empty list of strings."
                ));
            }
        }
    }
    if kind == Some("exec") && def.pointer("/events/final").is_none() {
        errors.push("Missing 'events.final' (how the run's end is recognized).".into());
    }
    if let Some(m) = def.get("modes") {
        if !m
            .as_object()
            .is_some_and(|m| m.values().all(Value::is_string))
        {
            errors.push("'modes' maps an access (read, write) to the agent's mode for it.".into());
        }
    }
    errors
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_take_the_first_path_there_on_one_line() {
        let it = json!({ "name": "Bash", "input": { "command": "cargo test\n--all" } });
        assert_eq!(
            render_label("{name} {input.file_path|input.command}", &it),
            "Bash cargo test"
        );
        assert_eq!(render_label("{name} {input.nope}", &it), "Bash");
        assert_eq!(
            render_label("{x}  {y}", &json!({ "x": "a  b", "y": 1 })),
            "a b 1"
        );
    }

    #[test]
    fn a_mapped_value_it_lacks_is_an_error() {
        let def = json!({ "name": "a", "command": ["a"], "args": [{ "flag": "--mode", "from": "access", "map": { "read": "plan" } }] });
        let ok = agent_invocation(&def, &json!({ "access": "read", "message": "hi" })).unwrap();
        assert_eq!(ok["argv"], json!(["a", "--mode", "plan"]));
        assert_eq!(ok["stdin"], "hi");
        let err = agent_invocation(&def, &json!({ "access": "write" })).unwrap_err();
        assert!(err.contains("no access \"write\""), "{err}");
    }
}
