//! Common options (`docs/prompt-design.md` §5): the vocabulary shipped in
//! `lexi-core/options.yaml`, and what each option is for one provider and
//! model. Folding values into a request is `prepare_chat`'s job
//! (`lexi_core::fold_options`).

use std::sync::OnceLock;

use serde_json::{json, Map, Value};

use crate::{config, HostError};

/// The common options' generic specs (`lexi-core/options.yaml`, embedded):
/// `{name: {type, minimum?, maximum?, enum?, default?, unit?, limit?,
/// over_maximum?, for, flag, alias?, control, description}}`.
pub fn vocabulary() -> &'static Value {
    static VOCAB: OnceLock<Value> = OnceLock::new();
    VOCAB.get_or_init(|| {
        serde_yaml::from_str(include_str!("../../lexi-core/options.yaml"))
            .expect("lexi-core/options.yaml is valid YAML")
    })
}

/// The common option names, in vocabulary order.
pub fn option_names() -> Vec<String> {
    vocabulary()
        .as_object()
        .map(|m| m.keys().cloned().collect())
        .unwrap_or_default()
}

/// Every common option, with the field each API definition (`api`, else all
/// of them, shipped and custom) carries it in: `[{name, type, description,
/// flag, …, apis: {api: field | null}}]`. A field `null` means that API
/// doesn't carry it, so the option is ignored there.
pub fn list_options(api: Option<&str>) -> Result<Value, HostError> {
    let names: Vec<String> = match api {
        Some(a) => vec![a.to_string()],
        None => config::list_api_defs()?
            .into_iter()
            .map(|(n, _)| n)
            .collect(),
    };
    let mut defs = Vec::new();
    for n in &names {
        let def = config::load_api_def(n)?;
        // An agent (a command, not an HTTP API) has its own settings, not
        // the common options.
        if api.is_none() && lexi_core::is_process_api(&def) {
            continue;
        }
        defs.push((n.clone(), def));
    }
    let empty = json!({});
    let mut out = Vec::new();
    for spec in lexi_core::option_specs(&empty, vocabulary(), &empty) {
        let name = spec["name"].as_str().unwrap_or_default().to_string();
        let mut entry = spec.as_object().cloned().unwrap_or_default();
        for k in ["sent_as", "from"] {
            entry.remove(k);
        }
        // The option's own words and bounds (no API narrows them here).
        if let Some(spec) = vocabulary().get(&name).and_then(Value::as_object) {
            for k in ["enum", "minimum", "maximum", "default"] {
                if let Some(v) = spec.get(k) {
                    entry.insert(k.into(), v.clone());
                }
            }
        }
        let mut apis = Map::new();
        for (api_name, def) in &defs {
            apis.insert(
                api_name.clone(),
                lexi_core::option_field(def, &name).map_or(Value::Null, Value::from),
            );
        }
        entry.insert("apis".into(), Value::Object(apis));
        out.push(Value::Object(entry));
    }
    Ok(Value::Array(out))
}

/// What each common option is for `provider` and `model` (else the default
/// for `output`, as `respond` picks it): `{provider, model, api, options:
/// [{name, sent_as, minimum?, maximum?, default?, enum?, from, …}]}` —
/// `lexi_core::option_specs` over the effective definition and the model's
/// catalog limits. `sent_as: null` means this API doesn't carry the option.
pub fn options_for(
    provider: &str,
    model: Option<&str>,
    output: Option<&str>,
) -> Result<Value, HostError> {
    let resolved = crate::models::resolve_model(provider, model, output)?;
    let limits = Value::Object(resolved.limits.clone());
    Ok(json!({
        "provider": provider,
        "model": resolved.model,
        "api": resolved.api,
        "options": lexi_core::option_specs(&resolved.effective, vocabulary(), &limits),
    }))
}

/// What each common option is for the API definition `api` alone — no
/// provider, model or catalog limit: `{api, options: [{name, sent_as,
/// minimum?, maximum?, default?, enum?, from, …}]}` (`lexi_core::option_specs`
/// over the definition as shipped, or your custom one).
pub fn options_for_api(api: &str) -> Result<Value, HostError> {
    let def = config::load_api_def(api)?;
    Ok(json!({
        "api": api,
        "options": lexi_core::option_specs(&def, vocabulary(), &json!({})),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_shipped_mark_names_a_common_option_once() {
        let names = option_names();
        for api in config::embedded_api_names() {
            let def = config::load_api_def(api).unwrap();
            let mut marks = Vec::new();
            collect(&def["request"]["body_schema"]["properties"], &mut marks);
            // Every x-option names a common option…
            for m in &marks {
                assert!(
                    names.contains(m),
                    "{api}: x-option {m:?} isn't a common option"
                );
            }
            // …and no option is carried by two fields.
            let mut seen = marks.clone();
            seen.sort();
            seen.dedup();
            assert_eq!(seen.len(), marks.len(), "{api}: an option is marked twice");
        }
    }

    fn collect(props: &Value, out: &mut Vec<String>) {
        let Some(props) = props.as_object() else {
            return;
        };
        for schema in props.values() {
            match schema.get("x-option") {
                Some(Value::String(n)) => out.push(n.clone()),
                Some(Value::Object(m)) => {
                    if let Some(n) = m.get("name").and_then(Value::as_str) {
                        out.push(n.to_string());
                    }
                }
                _ => {}
            }
            collect(&schema["properties"], out);
        }
    }

    #[test]
    fn the_same_option_reaches_each_api_by_its_own_name() {
        let field = |api: &str, opt: &str| {
            lexi_core::option_field(&config::load_api_def(api).unwrap(), opt)
        };
        assert_eq!(
            field("messages", "max_output_tokens").as_deref(),
            Some("max_tokens")
        );
        assert_eq!(
            field("responses", "max_output_tokens").as_deref(),
            Some("max_output_tokens")
        );
        assert_eq!(
            field("chat-completions", "max_output_tokens").as_deref(),
            Some("max_tokens")
        );
        assert_eq!(
            field("messages", "reasoning").as_deref(),
            Some("output_config.effort")
        );
        assert_eq!(
            field("responses", "reasoning").as_deref(),
            Some("reasoning.effort")
        );
        assert_eq!(
            field("responses", "system").as_deref(),
            Some("instructions")
        );
        assert_eq!(
            field("chat-completions", "system").as_deref(),
            Some("messages")
        );
        assert_eq!(field("messages", "temperature"), None);
    }
}
