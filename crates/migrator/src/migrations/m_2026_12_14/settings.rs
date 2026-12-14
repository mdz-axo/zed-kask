use anyhow::Result;
use serde_json::{Map, Value};

use crate::migrations::migrate_language_setting;

pub fn remove_closed_provider_settings(value: &mut Value) -> Result<()> {
    migrate_language_setting(value, migrate_one)
}

fn migrate_one(value: &mut Value, _path: &[&str]) -> Result<()> {
    let Some(settings) = value.as_object_mut() else {
        return Ok(());
    };

    settings.remove("copilot");

    if settings.get("base_keymap").and_then(Value::as_str) == Some("Cursor") {
        settings.insert("base_keymap".to_string(), Value::String("Zed".to_string()));
    }

    if let Some(edit_predictions) = settings
        .get_mut("edit_predictions")
        .and_then(Value::as_object_mut)
    {
        remove_closed_edit_prediction_settings(edit_predictions);
    }

    Ok(())
}

fn remove_closed_edit_prediction_settings(edit_predictions: &mut Map<String, Value>) {
    edit_predictions.remove("copilot");
    edit_predictions.remove("codestral");

    if matches!(
        edit_predictions.get("provider").and_then(Value::as_str),
        Some("copilot" | "codestral")
    ) {
        edit_predictions.insert("provider".to_string(), Value::String("none".to_string()));
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn removes_closed_provider_settings_in_every_scope() {
        let legacy = json!({
            "copilot": { "enterprise_uri": "https://example.com" },
            "base_keymap": "Cursor",
            "edit_predictions": {
                "provider": "copilot",
                "copilot": { "proxy": null },
                "codestral": { "model": "codestral-latest" },
                "mercury": { "prediction_debounce": 0 }
            }
        });
        let mut value = json!({
            "copilot": legacy["copilot"],
            "base_keymap": legacy["base_keymap"],
            "edit_predictions": legacy["edit_predictions"],
            "macos": legacy,
            "profiles": {
                "direct": legacy,
                "wrapped": { "settings": legacy }
            },
            "languages": {
                "Rust": {
                    "edit_predictions": {
                        "provider": "codestral",
                        "codestral": { "model": "codestral-latest" }
                    }
                }
            }
        });

        remove_closed_provider_settings(&mut value).expect("migration should succeed");

        for scope in [
            &value,
            &value["macos"],
            &value["profiles"]["direct"],
            &value["profiles"]["wrapped"]["settings"],
        ] {
            assert!(scope.get("copilot").is_none());
            assert_eq!(scope["base_keymap"], "Zed");
            let edit_predictions = &scope["edit_predictions"];
            assert!(edit_predictions.get("copilot").is_none());
            assert!(edit_predictions.get("codestral").is_none());
            assert_eq!(edit_predictions["provider"], "none");
            assert!(edit_predictions.get("mercury").is_some());
        }
        assert_eq!(
            value["languages"]["Rust"]["edit_predictions"]["provider"],
            "none"
        );
    }
}
