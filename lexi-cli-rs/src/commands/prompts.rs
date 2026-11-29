//! `prompts` — saved prompts (`prompts/*.json`; the active one is named `$$`).

use serde_json::{json, Value};

use crate::cli::PromptsCmd;
use crate::output::{pretty, scalar, table, Io};

use lexi_host::admin::{
    check_prompt, prompt_defaults, prompt_value as prompt_json, set_prompt_text,
};
use lexi_host::config::ACTIVE_PROMPT;

pub(crate) fn run(io: &mut Io<'_>, cmd: PromptsCmd) -> u8 {
    match cmd {
        PromptsCmd::List {
            name,
            raw,
            detailed,
            table,
        } => list(io, name, raw, detailed, table),
        PromptsCmd::Set { args } => set(io, &args),
        PromptsCmd::Rm { name } => rm(io, &name),
        PromptsCmd::Activate { name } => activate(io, &name),
        PromptsCmd::Text(args) => adhoc(io, &args),
    }
}

/// Apply prompt text and options to `base` (a prompt in the current
/// format): bare words and `--prompt` values form the text; the common
/// options' flags (`-m/--max-tokens`, `-t/--temperature`, `--reasoning`,
/// `--system`, …) set `options`; `-r/--role` the first message's role;
/// `--set path=value` / `--unset path` edit the prompt file by path.
fn apply_prompt_options(
    tokens: &[String],
    mut base: Value,
    require_prompt: bool,
) -> Result<Value, String> {
    let mut text: Vec<&str> = Vec::new();
    let mut options = base
        .get("options")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    // A repeated option given here replaces the saved list.
    let mut fresh: Vec<String> = Vec::new();
    let mut i = 0;
    let value = |i: usize, what: &str| -> Result<&String, String> {
        tokens
            .get(i + 1)
            .ok_or_else(|| format!("{what} requires a value"))
    };
    let mut edits: Vec<(String, Option<Value>)> = Vec::new();
    while i < tokens.len() {
        let tok = tokens[i].as_str();
        match tok {
            "--role" | "-r" => {
                base["messages"][0]["role"] = Value::from(value(i, "role")?.as_str());
                i += 2;
            }
            "--prompt" => {
                text.push(value(i, "prompt")?);
                i += 2;
            }
            "--set" => {
                let (path, v) = crate::coerce::parse_set_arg(value(i, "--set")?)?;
                edits.push((path, Some(v)));
                i += 2;
            }
            "--unset" => {
                edits.push((value(i, "--unset")?.clone(), None));
                i += 2;
            }
            _ if tok.starts_with('-') && tok != "-" => {
                let Some((name, spec)) = super::options::option_for_flag(tok) else {
                    return Err(format!(
                        "unknown option {tok:?} (the common options are in `lexi options list`)"
                    ));
                };
                if !fresh.contains(&name) {
                    options.remove(&name);
                    fresh.push(name.clone());
                }
                super::options::set_option(&mut options, &name, &spec, value(i, tok)?)?;
                i += 2;
            }
            _ => {
                text.push(tok);
                i += 1;
            }
        }
    }
    if options.is_empty() {
        if let Some(o) = base.as_object_mut() {
            o.remove("options");
        }
    } else {
        base["options"] = Value::Object(options);
    }
    let text = text.join(" ").trim().replace("\\n", "\n");
    if !text.is_empty() {
        set_prompt_text(&mut base, &text);
    }
    for (path, v) in edits {
        match v {
            Some(v) => lexi_core::path::set_path(&mut base, &path, v),
            None => lexi_core::path::unset_path(&mut base, &path),
        }
    }
    let base = lexi_host::config::normalize_prompt(&base);
    if require_prompt && scalar(base.get("prompt")).is_empty() {
        return Err("prompt text is required".into());
    }
    Ok(base)
}

fn set(io: &mut Io<'_>, args: &[String]) -> u8 {
    // A leading bare word names the prompt when anything follows it; on its
    // own it is the active prompt's text.
    let (name, rest) = match args.first() {
        Some(first) if !first.starts_with('-') && args.len() >= 2 => (first.as_str(), &args[1..]),
        _ => (ACTIVE_PROMPT, args),
    };
    let base = match lexi_host::config::load_prompts() {
        Ok(p) => p
            .into_iter()
            .find(|(n, _)| n == name)
            .map(|(_, b)| b)
            .unwrap_or_else(prompt_defaults),
        Err(e) => return io.fail(e),
    };
    let body = match apply_prompt_options(rest, base, false) {
        Ok(b) => b,
        Err(e) => return io.fail(e),
    };
    if scalar(body.get("prompt")).is_empty() {
        return io.fail("prompts set requires prompt text (use --prompt or supply text)");
    }
    if let Err(e) = check_prompt(&body) {
        return io.fail(e);
    }
    match lexi_host::config::save_prompt(name, &body) {
        Ok(()) => io.result(format!("Saved prompt '{name}'."), prompt_json(name, &body)),
        Err(e) => io.fail(e),
    }
}

fn rm(io: &mut Io<'_>, name: &str) -> u8 {
    match lexi_host::config::load_prompts() {
        Ok(p) if p.iter().any(|(n, _)| n == name) => {}
        Ok(_) => return io.fail(format_args!("prompt {name:?} not found")),
        Err(e) => return io.fail(e),
    }
    match lexi_host::config::delete_prompt(name) {
        Ok(()) => io.result(
            format!("Removed prompt '{name}'."),
            json!({ "removed": name }),
        ),
        Err(e) => io.fail(e),
    }
}

fn activate(io: &mut Io<'_>, name: &str) -> u8 {
    match lexi_host::config::set_active_prompt(name) {
        Ok(()) => io.result(
            format!("Activated prompt '{name}'."),
            json!({ "active": name }),
        ),
        Err(e) => io.fail(e),
    }
}

fn adhoc(io: &mut Io<'_>, args: &[String]) -> u8 {
    match apply_prompt_options(args, prompt_defaults(), true) {
        Ok(body) => io.result(pretty(&body), body),
        Err(e) => io.fail(e),
    }
}

/// A prompt's options as `name=value …` (`by_api` fields as `api:path=value`).
fn options_text(body: &Value) -> String {
    let mut parts: Vec<String> = body
        .get("options")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .map(|(k, v)| format!("{k}={}", scalar(Some(v))))
        .collect();
    for (api, fields) in body
        .get("by_api")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
    {
        for (path, v) in fields.as_object().into_iter().flatten() {
            parts.push(format!("{api}:{path}={}", scalar(Some(v))));
        }
    }
    parts.join(" ")
}

fn line(name: &str, body: &Value, detailed: bool) -> String {
    let marker = if name == ACTIVE_PROMPT { "* " } else { "" };
    let mut s = format!("{marker}{name}: {}", scalar(body.get("prompt")));
    if detailed {
        let opts = options_text(body);
        s.push_str(&format!(
            "\n    {}",
            if opts.is_empty() {
                "(no options: each provider's defaults)".to_string()
            } else {
                opts
            }
        ));
    }
    s
}

fn table_rows(prompts: &[(String, Value)]) -> Vec<Vec<String>> {
    prompts
        .iter()
        .map(|(name, body)| vec![name.clone(), scalar(body.get("prompt")), options_text(body)])
        .collect()
}

const HEADERS: &[&str] = &["Name", "Prompt", "Options"];

fn list(io: &mut Io<'_>, name: Option<String>, raw: bool, detailed: bool, as_table: bool) -> u8 {
    let mut prompts = match lexi_host::config::load_prompts() {
        Ok(p) => p,
        Err(e) => return io.fail(e),
    };
    // Active prompt first, then the rest by name.
    prompts.sort_by_key(|(n, _)| (n != ACTIVE_PROMPT, n.clone()));

    if let Some(name) = name {
        let Some((_, body)) = prompts.iter().find(|(n, _)| *n == name) else {
            return io.fail(format_args!("prompt {name:?} not found"));
        };
        let one = [(name.clone(), body.clone())];
        let human = if raw {
            pretty(&json!({ name.clone(): body }))
        } else if as_table {
            table(&format!("Prompt {name}"), HEADERS, table_rows(&one))
        } else {
            line(&name, body, detailed)
        };
        return io.result(human, prompt_json(&name, body));
    }

    let json = Value::Array(prompts.iter().map(|(n, b)| prompt_json(n, b)).collect());
    let human = if prompts.is_empty() {
        "No prompts saved.".to_string()
    } else if raw {
        pretty(&Value::Object(prompts.iter().cloned().collect()))
    } else if as_table {
        table("Prompts", HEADERS, table_rows(&prompts))
    } else {
        prompts
            .iter()
            .map(|(n, b)| line(n, b, detailed))
            .collect::<Vec<_>>()
            .join("\n")
    };
    io.result(human, json)
}
