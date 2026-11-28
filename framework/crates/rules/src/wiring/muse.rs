//! Muse Code's native effort flag saves a default. Its temporary config must include
//! both the general effort and the selected model's effort.

use std::collections::BTreeMap;
use std::io::ErrorKind;
use std::path::Path;

use serde_json::{Value, json};

use super::Wiring;
use super::config_files::muse_settings_file;
use super::settings::{spans, without};
use crate::Rule;
use crate::formats::parse_jsonc;

const EFFORT: &str = "reasoning_effort";
const MODEL_EFFORTS: &str = "model_reasoning_efforts";

/// Whether the launch can honor a requested effort for Muse Code.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MuseEffort {
    #[default]
    Unchanged,
    Applied,
    MissingModel,
    MissingSavedEffort,
    Unavailable,
}

pub(super) fn scope_effort(
    rule: &Rule,
    wiring: &mut Wiring,
    words: &mut Vec<String>,
    cwd: Option<&Path>,
    environment: &BTreeMap<String, String>,
) -> Vec<String> {
    let grammar = &rule.arguments;
    let [model, Some(effort)] = rule.choices.values_in(grammar, words) else {
        return Vec::new();
    };
    let flags = ["--effort", "--reasoning-effort"].map(|flag| grammar.found(words, flag));
    let config = grammar.overrides(words).unwrap_or_default();
    *words = without(
        words,
        flags.iter().flat_map(|given| spans(given)).chain(
            config
                .iter()
                .filter(|given| matches!(given.key.as_str(), EFFORT | MODEL_EFFORTS))
                .map(|given| (given.index, given.span)),
        ),
    );
    let previous = config.iter().rev().find(|given| given.key == MODEL_EFFORTS);
    let prepare = || {
        let settings = cwd
            .and_then(|cwd| user_settings(cwd, environment))
            .ok_or(MuseEffort::Unavailable)?;
        let model = model
            .as_deref()
            .or_else(|| settings.get("model")?.as_str())
            .filter(|model| !model.trim().is_empty() && !model.contains('$'))
            .ok_or(MuseEffort::MissingModel)?;
        // Without an effort in its own settings, Muse reselects the native default after startup,
        // even when it initially accepted the temporary overrides.
        let has_saved_effort = settings.get(EFFORT).is_some_and(is_effort)
            || settings[MODEL_EFFORTS]
                .as_object()
                .is_some_and(|efforts| efforts.values().any(is_effort));
        if !has_saved_effort {
            return Err(MuseEffort::MissingSavedEffort);
        }
        let mut efforts: BTreeMap<String, String> = if let Some(given) = previous {
            let value = given.value.as_deref().ok_or(MuseEffort::Unavailable)?;
            serde_json::from_str(value).map_err(|_| MuseEffort::Unavailable)?
        } else {
            match settings.get(MODEL_EFFORTS) {
                None | Some(Value::Null) => BTreeMap::new(),
                Some(value) => {
                    serde_json::from_value(value.clone()).map_err(|_| MuseEffort::Unavailable)?
                }
            }
        };
        let general = format!("{EFFORT}={}", json!(effort));
        efforts.insert(model.into(), effort);
        Ok(vec![
            "-c".into(),
            general,
            "-c".into(),
            format!("{MODEL_EFFORTS}={}", json!(efforts)),
        ])
    };
    match prepare() {
        Ok(args) => {
            wiring.muse_effort = MuseEffort::Applied;
            args
        }
        Err(why) => {
            wiring.muse_effort = why;
            Vec::new()
        }
    }
}

fn is_effort(value: &Value) -> bool {
    matches!(
        value.as_str(),
        Some("none" | "minimal" | "low" | "medium" | "high" | "xhigh" | "max" | "ultra")
    )
}

fn user_settings(cwd: &Path, environment: &BTreeMap<String, String>) -> Option<Value> {
    let Some(file) = muse_settings_file(environment) else {
        return Some(json!({}));
    };
    match std::fs::read_to_string(cwd.join(file)) {
        Ok(text) => parse_jsonc(&text).ok().filter(Value::is_object),
        Err(error) if error.kind() == ErrorKind::NotFound => Some(json!({})),
        Err(_) => None,
    }
}
