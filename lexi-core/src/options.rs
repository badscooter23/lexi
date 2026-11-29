//! Common options: one name per meaning across APIs (`docs/prompt-design.md`
//! §5).
//!
//! The vocabulary (`lexi-core/options.yaml`, passed in as data) gives each
//! option's generic spec. An API definition marks the body property that
//! carries an option with `x-option`:
//!
//! ```yaml
//! max_tokens: { type: integer, x-option: max_output_tokens }
//! effort:     { type: string, x-option: { name: reasoning, values: { none: low } } }
//! messages:   { type: array, x-option: { name: system, as: system_message } }
//! ```
//!
//! [`option_specs`] folds the generic spec with the marked property's schema
//! and the model's catalog limits into what the option is for one pick;
//! [`fold_options`] turns a set of option values into body paths for that API.

use serde_json::{json, Map, Value};

/// A property marked `x-option`: where it is and how a value is mapped.
#[derive(Debug, Clone)]
struct Mark {
    /// Dotted path of the property in the body.
    path: String,
    name: String,
    /// `values`: option value → the API's value (`null` leaves it out).
    values: Option<Map<String, Value>>,
    /// `as: system_message`: put `{role: system, content}` first in this list.
    as_: Option<String>,
    schema: Map<String, Value>,
}

fn collect_marks(props: &Map<String, Value>, prefix: &str, out: &mut Vec<Mark>) {
    for (name, schema) in props {
        let Some(schema) = schema.as_object() else {
            continue;
        };
        let path = if prefix.is_empty() {
            name.clone()
        } else {
            format!("{prefix}.{name}")
        };
        let mark = match schema.get("x-option") {
            Some(Value::String(n)) => Some((n.clone(), None, None)),
            Some(Value::Object(m)) => m.get("name").and_then(Value::as_str).map(|n| {
                (
                    n.to_string(),
                    m.get("values").and_then(Value::as_object).cloned(),
                    m.get("as").and_then(Value::as_str).map(String::from),
                )
            }),
            _ => None,
        };
        if let Some((name, values, as_)) = mark {
            out.push(Mark {
                path: path.clone(),
                name,
                values,
                as_,
                schema: schema.clone(),
            });
        }
        if let Some(nested) = schema.get("properties").and_then(Value::as_object) {
            collect_marks(nested, &path, out);
        }
    }
}

fn marks(api_def: &Value) -> Vec<Mark> {
    let mut out = Vec::new();
    if let Some(props) = api_def
        .pointer("/request/body_schema/properties")
        .and_then(Value::as_object)
    {
        collect_marks(props, "", &mut out);
    }
    out
}

fn mark_for<'a>(marks: &'a [Mark], name: &str) -> Option<&'a Mark> {
    marks.iter().find(|m| m.name == name)
}

/// The body path that carries option `name` in this API (`max_tokens` for
/// `max_output_tokens` on messages), if any.
pub fn option_field(api_def: &Value, name: &str) -> Option<String> {
    mark_for(&marks(api_def), name).map(|m| m.path.clone())
}

fn vocab_entries(vocabulary: &Value) -> Vec<(&String, &Map<String, Value>)> {
    vocabulary
        .as_object()
        .map(|m| {
            m.iter()
                .filter_map(|(k, v)| v.as_object().map(|o| (k, o)))
                .collect()
        })
        .unwrap_or_default()
}

/// A bound and where it came from.
struct Bounds {
    minimum: Option<(f64, &'static str)>,
    maximum: Option<(f64, &'static str)>,
}

fn num(v: Option<&Value>) -> Option<f64> {
    v.and_then(Value::as_f64)
}

fn bounds(spec: &Map<String, Value>, mark: Option<&Mark>, limits: &Value) -> Bounds {
    let mut minimum = num(spec.get("minimum")).map(|v| (v, "vocabulary"));
    let mut maximum = num(spec.get("maximum")).map(|v| (v, "vocabulary"));
    let tighter_min = |cur: Option<(f64, &'static str)>, v: Option<f64>, from| match (cur, v) {
        (Some((c, f)), Some(v)) if c >= v => Some((c, f)),
        (_, Some(v)) => Some((v, from)),
        (c, None) => c,
    };
    let tighter_max = |cur: Option<(f64, &'static str)>, v: Option<f64>, from| match (cur, v) {
        (Some((c, f)), Some(v)) if c <= v => Some((c, f)),
        (_, Some(v)) => Some((v, from)),
        (c, None) => c,
    };
    if let Some(m) = mark {
        minimum = tighter_min(minimum, num(m.schema.get("minimum")), "api");
        maximum = tighter_max(maximum, num(m.schema.get("maximum")), "api");
    }
    if let Some(key) = spec.get("limit").and_then(Value::as_str) {
        maximum = tighter_max(maximum, num(limits.get(key)), "model");
    }
    Bounds { minimum, maximum }
}

/// A number as JSON: whole numbers as integers.
fn num_value(v: f64) -> Value {
    if v.fract() == 0.0 && v.abs() < 9.0e15 {
        Value::from(v as i64)
    } else {
        Value::from(v)
    }
}

/// The option's value read back in the vocabulary's words (`minimal` → `none`).
fn unmap_word(mark: &Mark, api_value: &Value) -> Value {
    if let Some(values) = &mark.values {
        for (word, mapped) in values {
            if mapped == api_value {
                return Value::from(word.as_str());
            }
        }
    }
    api_value.clone()
}

fn map_value(mark: &Mark, v: &Value) -> Value {
    match (v.as_str(), &mark.values) {
        (Some(s), Some(values)) => values.get(s).cloned().unwrap_or_else(|| v.clone()),
        _ => v.clone(),
    }
}

/// What every common option is for one pick: the generic spec folded with
/// the API property that carries it (`x-option`) and the model's catalog
/// `limits` (`{max_output_tokens: N}`). One entry per vocabulary option, in
/// vocabulary order:
///
/// `{name, type, description, flag, alias?, for, control, step?, unit?,
///   sent_as (the body path, or null when this API doesn't carry it), as?,
///   minimum?, maximum?, enum?, default?, from: {minimum?, maximum?, default?}}`
///
/// Bounds: the tightest of the vocabulary's, the property's and the model's
/// limit; `from` says which (`vocabulary`, `api`, `model`). The default is
/// the property's (the API definition, as the provider and model adjust it),
/// else the vocabulary's; none means nothing is sent. An enum lists the
/// vocabulary's words this API takes.
pub fn option_specs(api_def: &Value, vocabulary: &Value, limits: &Value) -> Vec<Value> {
    let marks = marks(api_def);
    vocab_entries(vocabulary)
        .into_iter()
        .map(|(name, spec)| {
            let mark = mark_for(&marks, name);
            let mut out = Map::new();
            out.insert("name".into(), json!(name));
            for k in [
                "type",
                "description",
                "flag",
                "alias",
                "repeat",
                "for",
                "control",
                "step",
                "unit",
            ] {
                if let Some(v) = spec.get(k) {
                    out.insert(k.into(), v.clone());
                }
            }
            out.insert(
                "sent_as".into(),
                mark.map(|m| json!(m.path)).unwrap_or(Value::Null),
            );
            if let Some(a) = mark.and_then(|m| m.as_.as_deref()) {
                out.insert("as".into(), json!(a));
            }
            let mut from = Map::new();
            if let Some(m) = mark {
                let b = bounds(spec, mark, limits);
                if let Some((v, f)) = b.minimum {
                    out.insert("minimum".into(), num_value(v));
                    from.insert("minimum".into(), json!(f));
                }
                if let Some((v, f)) = b.maximum {
                    out.insert("maximum".into(), num_value(v));
                    from.insert("maximum".into(), json!(f));
                }
                if let Some(words) = spec.get("enum").and_then(Value::as_array) {
                    let api_enum = m.schema.get("enum").and_then(Value::as_array);
                    let taken: Vec<Value> = words
                        .iter()
                        .filter(|w| {
                            let mapped = map_value(m, w);
                            mapped.is_null() || api_enum.is_none_or(|e| e.contains(&mapped))
                        })
                        .cloned()
                        .collect();
                    out.insert("enum".into(), Value::Array(taken));
                }
                if let Some(d) = m.schema.get("default") {
                    out.insert("default".into(), unmap_word(m, d));
                    from.insert("default".into(), json!("api"));
                } else if let Some(d) = spec.get("default") {
                    out.insert("default".into(), d.clone());
                    from.insert("default".into(), json!("vocabulary"));
                }
            }
            out.insert("from".into(), Value::Object(from));
            Value::Object(out)
        })
        .collect()
}

/// A value checked against the option's type; a single string is a list of
/// one for `strings`.
fn typed(name: &str, ty: &str, v: &Value) -> Result<Value, String> {
    let ok = match ty {
        "integer" => v.as_i64().is_some() || v.as_u64().is_some(),
        "number" => v.is_number(),
        "string" => v.is_string(),
        "boolean" => v.is_boolean(),
        "strings" => {
            if let Some(s) = v.as_str() {
                return Ok(json!([s]));
            }
            v.as_array().is_some_and(|a| a.iter().all(Value::is_string))
        }
        _ => true,
    };
    if ok {
        Ok(v.clone())
    } else {
        let what = match ty {
            "strings" => "text, or a list of text",
            "integer" => "a whole number",
            "number" => "a number",
            "string" => "text",
            "boolean" => "true or false",
            other => other,
        };
        Err(format!("{name} is {what}, not {v}"))
    }
}

/// Check option values against the vocabulary alone (names, types, generic
/// bounds and words), as when a prompt is saved. Returns one message per
/// problem; an empty list means they're fine.
pub fn check_options(vocabulary: &Value, options: &Map<String, Value>) -> Vec<String> {
    let entries = vocab_entries(vocabulary);
    let mut errors = Vec::new();
    for (name, v) in options {
        let Some((_, spec)) = entries.iter().find(|(n, _)| *n == name) else {
            let names: Vec<&str> = entries.iter().map(|(n, _)| n.as_str()).collect();
            errors.push(format!(
                "{name:?} isn't a common option (they are {}); put an API's own field under by_api",
                names.join(", ")
            ));
            continue;
        };
        if v.is_null() {
            continue;
        }
        let ty = spec.get("type").and_then(Value::as_str).unwrap_or("");
        let v = match typed(name, ty, v) {
            Ok(v) => v,
            Err(e) => {
                errors.push(e);
                continue;
            }
        };
        if let Some(words) = spec.get("enum").and_then(Value::as_array) {
            if !words.contains(&v) {
                let w: Vec<String> = words
                    .iter()
                    .map(|w| w.as_str().unwrap_or("").to_string())
                    .collect();
                errors.push(format!("{name} is one of {}, not {v}", w.join(", ")));
            }
        }
        if let Some(n) = v.as_f64() {
            if let Some(min) = num(spec.get("minimum")).filter(|m| n < *m) {
                errors.push(format!(
                    "{name} {v} is below its minimum ({})",
                    num_value(min)
                ));
            }
            if let Some(max) = num(spec.get("maximum")).filter(|m| n > *m) {
                errors.push(format!(
                    "{name} {v} is above its maximum ({})",
                    num_value(max)
                ));
            }
        }
    }
    errors
}

/// The result of [`fold_options`].
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Folded {
    /// Body paths and values, in vocabulary order.
    pub paths: Vec<(String, Value)>,
    /// Items to put first in a body list (`as: system_message`): `(path, item)`.
    pub prepend: Vec<(String, Value)>,
    /// Options this API doesn't carry (not sent).
    pub ignored: Vec<String>,
    /// Values that were lowered to the pick's maximum.
    pub notes: Vec<String>,
}

impl Folded {
    /// `{paths: [[path, value]…], prepend: [[path, item]…], ignored, notes}`.
    pub fn to_value(&self) -> Value {
        let pairs =
            |v: &[(String, Value)]| -> Value { v.iter().map(|(p, x)| json!([p, x])).collect() };
        json!({
            "paths": pairs(&self.paths),
            "prepend": pairs(&self.prepend),
            "ignored": self.ignored,
            "notes": self.notes,
        })
    }
}

/// Turn common option values into body paths for this API (`api_def`, the
/// effective definition): each value is checked against the pick's spec
/// ([`option_specs`]), mapped if the mark says how, and placed at the
/// marked property. An option this API doesn't carry is ignored (listed in
/// `ignored`, not an error). A value above the pick's maximum is refused —
/// or, when `lower` (the value came from a saved prompt, not the command)
/// and the option's `over_maximum` is `lower`, lowered to it with a note. A
/// name the vocabulary doesn't have, a value of the wrong type, below the
/// minimum, or not one of the words, is an error. With `check` false (the
/// CLI's `--no-validate`) values are only typed and mapped, not bounded.
pub fn fold_options(
    api_def: &Value,
    vocabulary: &Value,
    limits: &Value,
    options: &Map<String, Value>,
    lower: bool,
    check: bool,
) -> Result<Folded, String> {
    let errors = check_options(vocabulary, options);
    if !errors.is_empty() {
        return Err(errors.join("; "));
    }
    let marks = marks(api_def);
    let mut out = Folded::default();
    for (name, spec) in vocab_entries(vocabulary) {
        let Some(raw) = options.get(name).filter(|v| !v.is_null()) else {
            continue;
        };
        let Some(mark) = mark_for(&marks, name) else {
            out.ignored.push(name.clone());
            continue;
        };
        let ty = spec.get("type").and_then(Value::as_str).unwrap_or("");
        let mut v = typed(name, ty, raw)?;
        if let Some(n) = v.as_f64().filter(|_| check) {
            let b = bounds(spec, Some(mark), limits);
            if let Some((min, _)) = b.minimum.filter(|(m, _)| n < *m) {
                return Err(format!(
                    "{name} {v} is below the minimum here ({})",
                    num_value(min)
                ));
            }
            if let Some((max, from)) = b.maximum.filter(|(m, _)| n > *m) {
                let lowers = spec.get("over_maximum").and_then(Value::as_str) == Some("lower");
                let whose = if from == "model" {
                    "this model"
                } else {
                    "this API"
                };
                if lower && lowers {
                    out.notes.push(format!(
                        "{name} {v} is more than {whose} allows; lowered to {}",
                        num_value(max)
                    ));
                    v = num_value(max);
                } else {
                    return Err(format!(
                        "{name} {v} is more than {whose} allows ({})",
                        num_value(max)
                    ));
                }
            }
        }
        let mapped = map_value(mark, &v);
        if mapped.is_null() {
            continue;
        }
        if let Some(e) = mark
            .schema
            .get("enum")
            .and_then(Value::as_array)
            .filter(|_| check)
        {
            if !e.contains(&mapped) {
                return Err(format!("{name} {v} isn't one this API takes"));
            }
        }
        if mark.as_.as_deref() == Some("system_message") {
            out.prepend.push((
                mark.path.clone(),
                json!({ "role": "system", "content": mapped }),
            ));
        } else {
            out.paths.push((mark.path.clone(), mapped));
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vocab() -> Value {
        json!({
            "max_output_tokens": { "type": "integer", "minimum": 1, "limit": "max_output_tokens", "over_maximum": "lower" },
            "temperature": { "type": "number", "minimum": 0 },
            "reasoning": { "type": "string", "enum": ["none", "low", "medium", "high"] },
            "system": { "type": "string" },
            "seed": { "type": "integer" }
        })
    }

    fn api() -> Value {
        json!({ "request": { "body_schema": { "properties": {
            "messages": { "type": "array", "x-option": { "name": "system", "as": "system_message" } },
            "max_tokens": { "type": "integer", "default": 4096, "x-option": "max_output_tokens" },
            "temperature": { "type": "number", "maximum": 1, "x-option": "temperature" },
            "reasoning": { "type": "object", "properties": {
                "effort": { "type": "string", "enum": ["minimal", "low", "medium", "high"],
                            "x-option": { "name": "reasoning", "values": { "none": "minimal" } } }
            } }
        } } } })
    }

    fn opts(v: Value) -> Map<String, Value> {
        v.as_object().unwrap().clone()
    }

    #[test]
    fn an_option_goes_to_the_field_that_carries_it() {
        let f = fold_options(
            &api(),
            &vocab(),
            &json!({}),
            &opts(json!({
                "max_output_tokens": 2000, "reasoning": "none", "system": "Be brief.", "seed": 7
            })),
            false,
            true,
        )
        .unwrap();
        assert_eq!(
            f.paths,
            vec![
                ("max_tokens".to_string(), json!(2000)),
                ("reasoning.effort".to_string(), json!("minimal")),
            ]
        );
        assert_eq!(
            f.prepend,
            vec![(
                "messages".to_string(),
                json!({"role": "system", "content": "Be brief."})
            )]
        );
        assert_eq!(f.ignored, vec!["seed"]);
    }

    #[test]
    fn a_value_over_the_maximum_is_refused_or_lowered() {
        let limits = json!({ "max_output_tokens": 1000 });
        let o = opts(json!({ "max_output_tokens": 2000 }));
        let err = fold_options(&api(), &vocab(), &limits, &o, false, true).unwrap_err();
        assert!(err.contains("more than this model allows (1000)"), "{err}");
        let f = fold_options(&api(), &vocab(), &limits, &o, true, true).unwrap();
        assert_eq!(f.paths, vec![("max_tokens".to_string(), json!(1000))]);
        assert_eq!(f.notes.len(), 1);
        // temperature doesn't lower, even from a prompt.
        let o = opts(json!({ "temperature": 1.5 }));
        let err = fold_options(&api(), &vocab(), &limits, &o, true, true).unwrap_err();
        assert!(err.contains("more than this API allows (1)"), "{err}");
    }

    #[test]
    fn unknown_names_and_wrong_types_are_errors() {
        let e = check_options(
            &vocab(),
            &opts(json!({ "max_tokens": 5, "reasoning": "lots", "seed": "x" })),
        );
        assert_eq!(e.len(), 3, "{e:?}");
        assert!(e[0].contains("isn't a common option"));
    }

    #[test]
    fn a_picks_spec_folds_the_vocabulary_api_and_model() {
        let specs = option_specs(&api(), &vocab(), &json!({ "max_output_tokens": 64000 }));
        let by = |n: &str| specs.iter().find(|s| s["name"] == n).unwrap().clone();
        let mot = by("max_output_tokens");
        assert_eq!(mot["sent_as"], "max_tokens");
        assert_eq!(mot["default"], 4096);
        assert_eq!(mot["minimum"], 1);
        assert_eq!(mot["maximum"], 64000);
        assert_eq!(
            mot["from"],
            json!({ "minimum": "vocabulary", "maximum": "model", "default": "api" })
        );
        assert_eq!(by("temperature")["maximum"], 1);
        assert_eq!(
            by("reasoning")["enum"],
            json!(["none", "low", "medium", "high"])
        );
        assert_eq!(by("seed")["sent_as"], Value::Null);
        assert_eq!(by("system")["as"], "system_message");
        assert_eq!(
            option_field(&api(), "max_output_tokens").as_deref(),
            Some("max_tokens")
        );
    }
}
