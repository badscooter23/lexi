//! `options` — the common options (`lexi-core/options.yaml`): one name per
//! meaning across APIs (`docs/prompt-design.md` §5). Also the flag parsing
//! `respond` and `prompts set` share for them.

use serde_json::{Map, Value};

use crate::cli::OptionsCmd;
use crate::output::{scalar, table, Io};

pub(crate) fn run(io: &mut Io<'_>, cmd: OptionsCmd) -> u8 {
    match cmd {
        OptionsCmd::List { api, table } => list(io, api.as_deref(), table),
        OptionsCmd::Show {
            provider,
            api,
            model,
            output,
        } => match (provider, api) {
            (_, Some(api)) => show_api(io, &api),
            (Some(p), None) => show(io, &p, model.as_deref(), output.as_deref()),
            (None, None) => io.fail("give a provider, or --api API"),
        },
    }
}

/// The common option a flag (`--max-tokens`, `-m`, `--max_tokens`) names.
pub(crate) fn option_for_flag(tok: &str) -> Option<(String, Map<String, Value>)> {
    let norm = |f: &str| match f.strip_prefix("--") {
        Some(rest) => format!("--{}", rest.replace('_', "-")),
        None => f.to_string(),
    };
    let tok = norm(tok);
    let vocab = lexi_host::options::vocabulary().as_object()?;
    vocab.iter().find_map(|(name, spec)| {
        let spec = spec.as_object()?;
        let mut flags: Vec<String> = spec
            .get("flag")
            .and_then(Value::as_str)
            .map(|f| vec![norm(f)])
            .unwrap_or_default();
        for a in spec
            .get("alias")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            if let Some(a) = a.as_str() {
                flags.push(norm(a));
            }
        }
        flags.contains(&tok).then(|| (name.clone(), spec.clone()))
    })
}

/// A common option's value from the command line, typed by its spec; a
/// repeated (`strings`) option adds to `into`'s list.
pub(crate) fn set_option(
    into: &mut Map<String, Value>,
    name: &str,
    spec: &Map<String, Value>,
    raw: &str,
) -> Result<(), String> {
    let flag = spec.get("flag").and_then(Value::as_str).unwrap_or(name);
    let v = match spec.get("type").and_then(Value::as_str).unwrap_or("string") {
        "integer" => Value::from(
            raw.trim()
                .parse::<i64>()
                .map_err(|_| format!("{flag} is a whole number, not {raw:?}"))?,
        ),
        "number" => Value::from(
            raw.trim()
                .parse::<f64>()
                .map_err(|_| format!("{flag} is a number, not {raw:?}"))?,
        ),
        "boolean" => Value::from(matches!(raw, "true" | "yes" | "1" | "on")),
        "strings" => {
            let mut items = into
                .get(name)
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            items.push(Value::from(raw));
            Value::Array(items)
        }
        _ => Value::from(raw),
    };
    into.insert(name.to_string(), v);
    Ok(())
}

/// `options list [--api API] [-t]`.
fn list(io: &mut Io<'_>, api: Option<&str>, as_table: bool) -> u8 {
    let opts = match lexi_host::options::list_options(api) {
        Ok(v) => v,
        Err(e) => return io.fail(e),
    };
    let items = opts.as_array().cloned().unwrap_or_default();
    let human = if let Some(api) = api {
        let rows = items
            .iter()
            .map(|o| {
                vec![
                    scalar(o.get("name")),
                    scalar(o.get("flag")),
                    match o["apis"][api].as_str() {
                        Some(f) => f.to_string(),
                        None => "— (not sent)".into(),
                    },
                ]
            })
            .collect();
        table(
            &format!("Common options in {api}"),
            &["Option", "Flag", "Sent as"],
            rows,
        )
    } else if as_table {
        // One column per API that carries any option; the rest are named below.
        let mut apis: Vec<String> = items
            .first()
            .and_then(|o| o["apis"].as_object())
            .map(|m| m.keys().cloned().collect())
            .unwrap_or_default();
        let carries = |a: &str| items.iter().any(|o| o["apis"][a].is_string());
        let none: Vec<String> = apis.iter().filter(|a| !carries(a)).cloned().collect();
        apis.retain(|a| carries(a));
        let mut headers = vec!["Option", "Flag"];
        headers.extend(apis.iter().map(String::as_str));
        let rows = items
            .iter()
            .map(|o| {
                let mut row = vec![scalar(o.get("name")), scalar(o.get("flag"))];
                row.extend(apis.iter().map(|a| match o["apis"][a.as_str()].as_str() {
                    Some(f) => f.to_string(),
                    None => "—".into(),
                }));
                row
            })
            .collect();
        let mut out = table("Common options (— : not sent by that API)", &headers, rows);
        if !none.is_empty() {
            out.push_str(&format!("\nNo common options in: {}", none.join(", ")));
        }
        out
    } else {
        let mut lines = Vec::new();
        for o in &items {
            lines.push(format!(
                "{:<18} {:<14} {:<8} {}",
                scalar(o.get("name")),
                scalar(o.get("flag")),
                scalar(o.get("type")),
                scalar(o.get("description"))
            ));
            let apis = o["apis"].as_object().cloned().unwrap_or_default();
            let carried: Vec<String> = apis
                .iter()
                .filter_map(|(a, f)| f.as_str().map(|f| format!("{a}: {f}")))
                .collect();
            let not: Vec<&str> = apis
                .iter()
                .filter(|(_, f)| f.is_null())
                .map(|(a, _)| a.as_str())
                .collect();
            lines.push(format!(
                "    sent as  {}",
                if carried.is_empty() {
                    "(no API carries it)".to_string()
                } else {
                    carried.join(" · ")
                }
            ));
            if !not.is_empty() {
                lines.push(format!("    ignored  {}", not.join(", ")));
            }
        }
        lines.join("\n")
    };
    io.result(human, opts)
}

fn range(o: &Value) -> String {
    match (o.get("minimum"), o.get("maximum")) {
        (Some(a), Some(b)) => format!("{}–{}", scalar(Some(a)), scalar(Some(b))),
        (Some(a), None) => format!("≥ {}", scalar(Some(a))),
        (None, Some(b)) => format!("≤ {}", scalar(Some(b))),
        _ => match o.get("enum").and_then(Value::as_array) {
            Some(words) => words
                .iter()
                .map(|w| scalar(Some(w)))
                .collect::<Vec<_>>()
                .join(" | "),
            None => String::new(),
        },
    }
}

/// `options show PROVIDER [--model M] [--output KIND]`.
fn show(io: &mut Io<'_>, provider: &str, model: Option<&str>, output: Option<&str>) -> u8 {
    // A key doesn't change what a model takes: `openai#work` is `openai`.
    let provider = match lexi_host::config::split_key_arg(provider, None) {
        Ok((p, _)) => p,
        Err(e) => return io.fail(e),
    };
    let v = match lexi_host::options::options_for(&provider, model, output) {
        Ok(v) => v,
        Err(e) => return io.fail(e),
    };
    let title = format!(
        "Options for {provider}, model {} ({} API)",
        scalar(v.get("model")),
        scalar(v.get("api"))
    );
    spec_table(io, &title, "(the provider's)", v)
}

/// `options show --api API`.
fn show_api(io: &mut Io<'_>, api: &str) -> u8 {
    let v = match lexi_host::options::options_for_api(api) {
        Ok(v) => v,
        Err(e) => return io.fail(e),
    };
    let title = format!("Options in the {api} API (before any provider or model adjusts it)");
    spec_table(io, &title, "(the provider's)", v)
}

/// The Option | Sent as | Default | Range | From table of `v["options"]`.
fn spec_table(io: &mut Io<'_>, title: &str, no_default: &str, v: Value) -> u8 {
    let rows = v["options"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|o| {
            let sent = match o["sent_as"].as_str() {
                None => "— (not sent)".to_string(),
                Some(f) if o["as"] == "system_message" => format!("{f} (a system message first)"),
                Some(f) => f.to_string(),
            };
            let from = o["from"]
                .as_object()
                .map(|m| {
                    m.iter()
                        .map(|(k, s)| format!("{k}: {}", scalar(Some(s))))
                        .collect::<Vec<_>>()
                        .join(", ")
                })
                .unwrap_or_default();
            vec![
                scalar(o.get("name")),
                sent,
                if o["sent_as"].is_null() {
                    String::new()
                } else {
                    o.get("default")
                        .map_or(no_default.to_string(), |d| scalar(Some(d)))
                },
                if o["sent_as"].is_null() {
                    String::new()
                } else {
                    range(o)
                },
                from,
            ]
        })
        .collect();
    let human = table(
        title,
        &["Option", "Sent as", "Default", "Range", "From"],
        rows,
    );
    io.result(human, v)
}
