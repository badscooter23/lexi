//! Admin operations in their machine-interface shapes
//! (`docs/spec/cli-machine-v1.md` §3), shared by the CLI's `--json` output and
//! the Python library. The file-level reads and writes live in [`crate::config`];
//! this module composes them into the summaries every surface returns.

use serde_json::{json, Map, Value};

use crate::config::{self, ACTIVE_PROMPT};
use crate::keystore::Source;
use crate::HostError;

/// App settings every install has, overlaid by `config.json`.
pub const SETTING_DEFAULTS: &[(&str, &str)] = &[
    ("cli_name", "lexi"),
    ("prompt", "cmd"),
    ("prompt_delimiter", ">"),
    ("edit_mode", "vi"),
    ("key_store", "auto"),
];

/// The app settings: [`SETTING_DEFAULTS`] overlaid with the saved `config.json`.
pub fn settings() -> Result<Map<String, Value>, HostError> {
    let mut merged: Map<String, Value> = SETTING_DEFAULTS
        .iter()
        .map(|(k, v)| (k.to_string(), Value::from(*v)))
        .collect();
    merged.insert(
        "request_timeout".into(),
        Value::from(config::DEFAULT_REQUEST_TIMEOUT),
    );
    merged.insert(
        "sessions_keep".into(),
        Value::from(crate::sessions::DEFAULT_SESSIONS_KEEP),
    );
    merged.insert(
        "sessions_max_size".into(),
        Value::from(crate::sessions::DEFAULT_SESSIONS_MAX_SIZE),
    );
    merged.insert(
        "agents_parallel".into(),
        Value::from(crate::agents::DEFAULT_AGENTS_PARALLEL),
    );
    merged.insert(
        "agent_diff_chars".into(),
        Value::from(crate::agents::DEFAULT_AGENT_DIFF_CHARS),
    );
    merged.insert(
        "agent_tasks_keep".into(),
        Value::from(crate::agents::DEFAULT_AGENT_TASKS_KEEP),
    );
    merged.insert(
        "effort_check_timeout".into(),
        Value::from(crate::efforts::DEFAULT_CHECK_TIMEOUT),
    );
    for k in ["sessions_keep_threshold", "sessions_size_threshold"] {
        merged.insert(
            k.into(),
            Value::from(crate::sessions::DEFAULT_SESSIONS_THRESHOLD),
        );
    }
    if let Value::Object(saved) = config::load_config()? {
        merged.extend(saved);
    }
    merged.shift_remove("version"); // legacy key; the version comes from the binary
    Ok(merged)
}

/// A provider's entry in `providers-config.yaml`, or `UnknownProvider`.
pub fn provider_config(name: &str) -> Result<Value, HostError> {
    config::load_providers()?
        .get("providers")
        .and_then(|p| p.get(name))
        .cloned()
        .ok_or_else(|| HostError::UnknownProvider(name.to_string()))
}

/// Every provider: `{name, template, url, api, apis, default_model,
/// hosted_models, hosted_model_fields, key_source}` (never the key itself).
/// `api` is the catch-all binding's API; `apis` lists every binding's.
pub fn provider_summaries() -> Result<Vec<Value>, HostError> {
    let cfg = config::load_providers()?;
    let Some(providers) = cfg.get("providers").and_then(Value::as_object) else {
        return Ok(Vec::new());
    };
    providers
        .iter()
        .map(|(name, pcfg)| {
            let bindings = lexi_core::provider_bindings(pcfg);
            let catch_all = bindings
                .iter()
                .find(|b| b.get("for").is_none())
                .or(bindings.first());
            Ok(json!({
                "name": name,
                "template": pcfg.get("template"),
                "url": pcfg.get("url"),
                "api": catch_all.and_then(|b| b.get("api")),
                "apis": bindings.iter().filter_map(|b| b.get("api")).collect::<Vec<_>>(),
                "default_model": catch_all
                    .and_then(|b| b.get("default_model"))
                    .or(pcfg.get("default_model")),
                "hosted_models": crate::hosted::catalog_cfg(pcfg).get("path").cloned(),
                "hosted_model_fields": crate::hosted::catalog_cfg(pcfg).get("fields").cloned(),
                // A key that can't be read (an unreadable file) shows as none.
                "key_source": config::api_key_source(name, pcfg).ok().flatten(),
            }))
        })
        .collect()
}

/// Add a provider (`providers add`): checks the API definition exists, writes
/// the entry, saves `api_key` — `(key name, key)` — as that key's saved key
/// (the OS key store, else an owner-only key file — never the config), and
/// makes `default_model` its default.
pub fn create_provider(
    name: &str,
    url: &str,
    default_model: &str,
    api_key: Option<(&str, &str)>,
    api: &str,
    hosted_models: &str,
) -> Result<(), HostError> {
    config::load_api_def(api)?;
    let mut entry = Map::new();
    entry.insert("url".into(), Value::from(url));
    entry.insert("hosted_models".into(), Value::from(hosted_models));
    entry.insert("api".into(), Value::from(api));
    entry.insert("default_model".into(), Value::from(default_model));
    config::add_provider(name, &entry)?;
    if let Some((key_name, key)) = api_key {
        config::set_api_key(&format!("{name}#{key_name}"), key)?;
    }
    config::set_kind_default(name, "chat", Some(default_model))
}

fn mask(key: &str) -> String {
    let chars: Vec<char> = key.chars().collect();
    if chars.len() > 8 {
        let head: String = chars[..4].iter().collect();
        let tail: String = chars[chars.len() - 4..].iter().collect();
        format!("{head}{}{tail}", "*".repeat(chars.len() - 8))
    } else {
        "*".repeat(chars.len())
    }
}

/// A provider's API keys (`docs/key-storage-design.md` §12).
///
/// For `provider#key` (`provider#` the unnamed key), that key: `{provider,
/// key_name, label, source, from, key, error, sources, save_to, store,
/// env}`:
/// - `sources`: where it's looked for, in order — its `api_key` list with the
///   saved key in its place — each `{kind, from, state, note?}` (`kind`:
///   `env`, `file`, `command`, `saved`, `config`; `state`: `used`,
///   `missing`, `error`, `not run`, `not checked`).
/// - `source`/`from`: the kind and place of the key that's used, and `key` it
///   (masked unless `reveal`) — all null when there's none; `error` is a read
///   error that stopped the lookup. Commands run only with `reveal`: else a
///   command is `not run`, and is `source` when it would be used.
/// - `save_to`: where `providers api-key set` saves the key (`the macOS
///   Keychain`, or its key file); `store`: `{kind, available, locked}` —
///   where saved keys are kept (`kind` `keychain`, `credential-manager`,
///   `secret-service` or `file`), and whether reading the saved key failed
///   because the store is locked.
/// - `env`: the first environment variable the key's list reads, if any.
///
/// For a provider alone, every key (§12.5): [`config::key_names`]'s `{provider,
/// default_key, variable, ready, uses, reason}` with `keys` each the above.
pub fn api_key_info(target: &str, reveal: bool) -> Result<Value, HostError> {
    let (provider, key) = config::split_key_arg(target, None)?;
    provider_config(&provider)?;
    if key.is_some() {
        return one_key_info(target, reveal);
    }
    let mut all = config::key_names(&provider)?;
    let names: Vec<String> = all["keys"]
        .as_array()
        .map(|rows| {
            rows.iter()
                .filter_map(|r| r["name"].as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default();
    let mut keys = Vec::new();
    for name in &names {
        let mut info = one_key_info(&format!("{provider}#{name}"), reveal)?;
        info["default"] = Value::Bool(all["default_key"] == name.as_str());
        keys.push(info);
    }
    all["keys"] = Value::Array(keys);
    Ok(all)
}

fn one_key_info(target: &str, reveal: bool) -> Result<Value, HostError> {
    let plan = config::key_plan(target, reveal)?;
    let lookup = &plan.lookup;
    let used = lookup.source();
    let env = plan.sources.iter().find_map(|s| match s {
        Source::Env(v) => Some(v.clone()),
        _ => None,
    });
    Ok(json!({
        "provider": plan.provider,
        "key_name": plan.key,
        "label": config::key_label(&plan.key),
        "source": used.map(Source::kind),
        "from": used.map(Source::describe),
        "key": lookup.key.as_deref().map(|k| if reveal { k.to_string() } else { mask(k) }),
        "error": lookup.failure().map(|(s, e)| format!("couldn't read {}: {e}", s.describe())),
        "sources": lookup.to_value(),
        "save_to": plan.save_to,
        "store": {
            "kind": plan.store,
            "available": true,
            "locked": lookup.failure().is_some_and(|(s, e)| {
                matches!(s, Source::Saved(_)) && crate::key_store::is_locked_error(e)
            }),
        },
        "env": env,
    }))
}

/// A new prompt before anything is set: no text and no options (each
/// provider's own defaults apply until you set one).
pub fn prompt_defaults() -> Value {
    config::normalize_prompt(&json!({ "version": config::PROMPT_VERSION, "prompt": "" }))
}

/// Set a prompt's text (its first message's content, and `prompt`).
pub fn set_prompt_text(doc: &mut Value, text: &str) {
    *doc = config::normalize_prompt(doc);
    doc["messages"][0]["content"] = Value::from(text);
    doc["prompt"] = Value::from(text);
}

/// Check a prompt before it's saved: it has text, its `options` are common
/// options of the right type ([`lexi_core::check_options`]), and `by_api`
/// names known API definitions.
pub fn check_prompt(doc: &Value) -> Result<(), HostError> {
    let doc = config::normalize_prompt(doc);
    if doc["prompt"].as_str().is_none_or(|t| t.trim().is_empty()) {
        return Err(HostError::Prompt("a prompt needs prompt text".into()));
    }
    match doc.get("options") {
        None | Some(Value::Null) => {}
        Some(Value::Object(opts)) => {
            let errors = lexi_core::check_options(crate::options::vocabulary(), opts);
            if !errors.is_empty() {
                return Err(HostError::Prompt(errors.join("; ")));
            }
        }
        Some(_) => {
            return Err(HostError::Prompt(
                "options is an object: {name: value}".into(),
            ))
        }
    }
    match doc.get("by_api") {
        None | Some(Value::Null) => {}
        Some(Value::Object(apis)) => {
            let known: Vec<String> = config::list_api_defs()?
                .into_iter()
                .map(|(n, _)| n)
                .collect();
            for (api, fields) in apis {
                if !known.contains(api) {
                    return Err(HostError::Prompt(format!(
                        "by_api: no API definition is named {api:?} (they are {})",
                        known.join(", ")
                    )));
                }
                if !fields.is_object() {
                    return Err(HostError::Prompt(format!(
                        "by_api.{api} is an object: {{field path: value}}"
                    )));
                }
            }
        }
        Some(_) => {
            return Err(HostError::Prompt(
                "by_api is an object: {api: {path: value}}".into(),
            ))
        }
    }
    Ok(())
}

/// Merge `patch` into the object at `doc[key]`: a `null` value removes that
/// entry; an empty result removes the key.
fn merge_entries(doc: &mut Value, key: &str, patch: &Map<String, Value>) {
    let mut cur = doc
        .get(key)
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    for (k, v) in patch {
        if v.is_null() {
            cur.remove(k);
        } else {
            cur.insert(k.clone(), v.clone());
        }
    }
    if let Some(o) = doc.as_object_mut() {
        if cur.is_empty() {
            o.remove(key);
        } else {
            o.insert(key.into(), Value::Object(cur));
        }
    }
}

/// A saved prompt as a summary: `{name, active, …its fields}`.
pub fn prompt_value(name: &str, body: &Value) -> Value {
    let mut obj = Map::new();
    obj.insert("name".into(), Value::from(name));
    obj.insert("active".into(), Value::from(name == ACTIVE_PROMPT));
    if let Value::Object(fields) = body {
        for (k, v) in fields {
            obj.entry(k.clone()).or_insert_with(|| v.clone());
        }
    }
    Value::Object(obj)
}

/// Every saved prompt as a summary — the active prompt (`$$`) first, then by name.
pub fn prompt_summaries() -> Result<Vec<Value>, HostError> {
    let mut prompts = config::load_prompts()?;
    prompts.sort_by_key(|(n, _)| (n != ACTIVE_PROMPT, n.clone()));
    Ok(prompts.iter().map(|(n, b)| prompt_value(n, b)).collect())
}

/// Create or update a saved prompt, starting from the saved one (else
/// [`prompt_defaults`]). `fields`:
/// - `prompt`: its text; `role`: its first message's role;
/// - `options`: common options, merged in (`null` removes one);
/// - `by_api`: `{api: {path: value}}`, merged in by API (`null` removes one);
/// - `max_tokens` / `temperature`: the same as `options.max_output_tokens` /
///   `options.temperature`;
/// - anything else (`description`, `output`, …) is set as given.
///
/// The result is checked ([`check_prompt`]) and saved; returns its summary.
pub fn update_prompt(name: &str, fields: &Map<String, Value>) -> Result<Value, HostError> {
    let mut doc = config::load_prompts()?
        .into_iter()
        .find(|(n, _)| n == name)
        .map(|(_, b)| b)
        .unwrap_or_else(prompt_defaults);
    let mut options = Map::new();
    for (k, v) in fields {
        match k.as_str() {
            "prompt" => set_prompt_text(&mut doc, v.as_str().unwrap_or("")),
            "role" => doc["messages"][0]["role"] = v.clone(),
            "options" => {
                if let Some(o) = v.as_object() {
                    options.extend(o.clone());
                }
            }
            "max_tokens" => {
                options.insert("max_output_tokens".into(), v.clone());
            }
            "temperature" => {
                options.insert("temperature".into(), v.clone());
            }
            "by_api" => {
                if let Some(apis) = v.as_object() {
                    merge_entries(&mut doc, "by_api", apis);
                }
            }
            "version" | "messages" => {}
            _ => doc[k.as_str()] = v.clone(),
        }
    }
    merge_entries(&mut doc, "options", &options);
    check_prompt(&doc)?;
    config::save_prompt(name, &doc)?;
    Ok(prompt_value(name, &config::normalize_prompt(&doc)))
}

/// A definition's response text path, as `api list` shows it.
fn text_path(def: &Value) -> String {
    let te = def.pointer("/response/text_extract");
    if let Some(p) = te.and_then(|t| t.get("text_path")).and_then(Value::as_str) {
        return p.to_string();
    }
    match te.and_then(|t| t.get("items_path")).and_then(Value::as_str) {
        Some(items) => format!("items:{items}"),
        None => String::new(),
    }
}

/// Every API definition: `{name, description, path, text_path, builtin}`.
pub fn api_summaries() -> Result<Vec<Value>, HostError> {
    let shipped = config::embedded_api_names();
    config::list_api_defs()?
        .into_iter()
        .map(|(name, desc)| {
            let def = config::load_api_def(&name)?;
            Ok(json!({
                "name": name,
                "description": desc,
                "path": def.pointer("/request/path"),
                "text_path": text_path(&def),
                "builtin": shipped.contains(&name.as_str()),
            }))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn masks_keys() {
        assert_eq!(mask("sk-abcdefghij"), "sk-a*****ghij");
        assert_eq!(mask("short"), "*****");
    }

    #[test]
    fn an_old_prompt_keeps_only_its_text() {
        let v = config::normalize_prompt(&json!({
            "prompt": "tell a joke", "max_tokens": 256, "temperature": 0.7, "role": "system", "top_k": 3
        }));
        assert_eq!(
            v,
            json!({ "version": 2, "prompt": "tell a joke",
                    "messages": [{ "role": "user", "content": "tell a joke" }] })
        );
    }

    #[test]
    fn a_prompts_options_are_checked() {
        let mut doc = prompt_defaults();
        set_prompt_text(&mut doc, "hi");
        assert!(check_prompt(&doc).is_ok());
        doc["options"] = json!({ "max_output_tokens": 100, "reasoning": "high" });
        assert!(check_prompt(&doc).is_ok());
        doc["options"] = json!({ "max_tokens": 100 });
        let e = check_prompt(&doc).unwrap_err().to_string();
        assert!(e.contains("isn't a common option"), "{e}");
        doc["options"] = json!({ "temperature": "hot" });
        assert!(check_prompt(&doc).is_err());
    }

    #[test]
    fn prompt_values_mark_the_active_prompt() {
        let v = prompt_value("$$", &json!({"prompt": "hi", "name": "ignored"}));
        assert_eq!(v["active"], true);
        assert_eq!(v["name"], "$$");
        assert_eq!(v["prompt"], "hi");
    }
}
