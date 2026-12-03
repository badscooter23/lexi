//! The pure part of the ACP driver (`docs/agent-abstraction.md` §6.1): how
//! Lexi answers an agent's permission request ([`acp_permission`]) and what
//! one `session/update` notification means to it ([`acp_update`]). The
//! JSON-RPC client that uses them is `lexi_host::agents` (`acp.rs`).
//!
//! Permissions follow the task's access (§7.1):
//! - `read`: reading, searching, fetching and thinking are allowed;
//!   anything that changes or runs something is refused.
//! - `write` (its own folder): the same, plus edits, deletes and moves whose
//!   every location is inside the folder. Running commands is refused (as
//!   the exec drivers' modes do).
//! - `copy` (a git worktree of your project): changes as for `write`, and
//!   commands too — that's what a copy is for (running the tests).
//!
//! Nothing waits for a person: a refusal is answered at once, and recorded.

use serde_json::{json, Value};

/// Tool kinds that only look.
const LOOKING: [&str; 4] = ["read", "search", "fetch", "think"];
/// Tool kinds that change files.
const CHANGING: [&str; 3] = ["edit", "delete", "move"];

/// Whether `path` is `folder` or inside it (both absolute; `/` or `\`).
fn inside(path: &str, folder: &str) -> bool {
    let norm = |p: &str| p.replace('\\', "/").trim_end_matches('/').to_string();
    let (p, f) = (norm(path), norm(folder));
    !f.is_empty() && (p == f || p.starts_with(&format!("{f}/")))
}

/// Answer a `session/request_permission`. `req` is `{access: read|write,
/// folder, tool_call: {kind?, title?, locations?: [{path}]}, options:
/// [{optionId, kind}]}` (the tool call as last seen: the request's own
/// fields over the notified ones). Returns `{allowed, reason, response}`;
/// `response` is the JSON-RPC result: `{outcome: {outcome: "selected",
/// optionId}}`, or `{outcome: {outcome: "cancelled"}}` when no option fits.
pub fn acp_permission(req: &Value) -> Value {
    let access = req["access"].as_str().unwrap_or("read");
    let folder = req["folder"].as_str().unwrap_or("");
    let call = &req["tool_call"];
    let kind = call["kind"].as_str().unwrap_or("other");
    let paths: Vec<&str> = call["locations"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|l| l["path"].as_str())
        .collect();
    let (allowed, reason) = if LOOKING.contains(&kind) {
        (true, "it only looks".to_string())
    } else if CHANGING.contains(&kind) {
        if access != "write" && access != "copy" {
            (false, "the task only reads its folder".to_string())
        } else if paths.is_empty() {
            (
                false,
                "it doesn't say which files it would change".to_string(),
            )
        } else if let Some(p) = paths.iter().find(|p| !inside(p, folder)) {
            (false, format!("outside the task's folder: {p}"))
        } else {
            (true, "inside the task's folder".to_string())
        }
    } else if kind == "execute" {
        if access == "copy" {
            (true, "it runs in the task's copy".to_string())
        } else {
            (
                false,
                "only a task in a copy runs commands (--copy)".to_string(),
            )
        }
    } else {
        (false, format!("a {kind} tool isn't allowed"))
    };
    let options: Vec<&Value> = req["options"].as_array().into_iter().flatten().collect();
    let want: [&str; 2] = if allowed {
        ["allow_once", "allow_always"]
    } else {
        ["reject_once", "reject_always"]
    };
    let pick = want
        .iter()
        .find_map(|k| options.iter().find(|o| o["kind"] == *k))
        .and_then(|o| o["optionId"].as_str());
    let response = match pick {
        Some(id) => json!({ "outcome": { "outcome": "selected", "optionId": id } }),
        None => json!({ "outcome": { "outcome": "cancelled" } }),
    };
    json!({ "allowed": allowed && pick.is_some(), "reason": reason, "response": response })
}

/// A step's label from a tool call: its title, else its kind and first
/// location, with `folder`'s path taken off.
fn step_label(call: &Value, folder: &str) -> String {
    let title = call["title"].as_str().unwrap_or("").trim();
    let label = if title.is_empty() {
        let kind = call["kind"].as_str().unwrap_or("tool");
        match call["locations"][0]["path"].as_str() {
            Some(p) => format!("{kind} {p}"),
            None => kind.to_string(),
        }
    } else {
        title.to_string()
    };
    let f = folder.trim_end_matches(['/', '\\']);
    let label = if f.is_empty() {
        label
    } else {
        label
            .replace(&format!("{f}/"), "")
            .replace(&format!("{f}\\"), "")
    };
    label.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// What one `session/update` (its `update` object) means: a list of
/// `{kind: delta, text, message?}` (the agent's message; `message` its
/// messageId), `{kind: step, id, label, tool_kind}` (a new tool call),
/// `{kind: tool_status, id, status}`, `{kind: usage, used?, size?,
/// cost_usd?}` (a cost in other currencies is left out), `{kind: plan,
/// entries}`. Thoughts, the user's own message (a replay), commands and
/// modes mean nothing to Lexi: none.
pub fn acp_update(update: &Value, folder: &str) -> Vec<Value> {
    let mut out = Vec::new();
    match update["sessionUpdate"].as_str() {
        Some("agent_message_chunk") => {
            if update["content"]["type"] == "text" {
                if let Some(t) = update["content"]["text"].as_str() {
                    let mut ev = json!({ "kind": "delta", "text": t });
                    if let Some(m) = update["messageId"].as_str() {
                        ev["message"] = Value::from(m);
                    }
                    out.push(ev);
                }
            }
        }
        Some("tool_call") => {
            out.push(json!({
                "kind": "step",
                "id": update["toolCallId"],
                "label": step_label(update, folder),
                "tool_kind": update.get("kind").cloned().unwrap_or(Value::from("other")),
            }));
            if let Some(s) = update["status"].as_str().filter(|s| *s != "pending") {
                out.push(json!({ "kind": "tool_status", "id": update["toolCallId"], "status": s }));
            }
        }
        Some("tool_call_update") => {
            if let Some(s) = update["status"].as_str() {
                out.push(json!({ "kind": "tool_status", "id": update["toolCallId"], "status": s }));
            }
        }
        Some("usage_update") => {
            let mut ev = json!({ "kind": "usage" });
            for k in ["used", "size"] {
                if let Some(n) = update[k].as_u64() {
                    ev[k] = Value::from(n);
                }
            }
            if update["cost"]["currency"] == "USD" {
                if let Some(a) = update["cost"]["amount"].as_f64() {
                    ev["cost_usd"] = Value::from(a);
                }
            }
            out.push(ev);
        }
        Some("plan") => out.push(json!({ "kind": "plan", "entries": update["entries"] })),
        _ => {}
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inside_takes_whole_names_and_either_separator() {
        assert!(inside("/w/own/a.txt", "/w/own"));
        assert!(inside("/w/own", "/w/own/"));
        assert!(!inside("/w/owner/a.txt", "/w/own"));
        assert!(inside(r"C:\t\own\a.svg", r"C:\t\own"));
        assert!(!inside("/w/a.txt", ""));
    }
}
