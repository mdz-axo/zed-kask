use anyhow::Result;
use serde_json::{Map, Value};

use crate::migrations::migrate_settings;

pub fn remove_external_agent_servers(value: &mut Value) -> Result<()> {
    migrate_settings(value, &mut migrate_one)
}

fn migrate_one(settings: &mut Map<String, Value>) -> Result<()> {
    settings.remove("agent_servers");
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn removes_agent_servers_in_every_settings_scope() {
        let legacy = json!({
            "agent_servers": {
                "claude": { "type": "registry" },
                "custom": { "type": "custom", "command": "agent" }
            }
        });
        let mut value = json!({
            "agent_servers": legacy["agent_servers"],
            "macos": legacy,
            "preview": legacy,
            "profiles": {
                "direct": legacy,
                "wrapped": { "settings": legacy }
            }
        });

        remove_external_agent_servers(&mut value).expect("migration should succeed");

        for scope in [
            &value,
            &value["macos"],
            &value["preview"],
            &value["profiles"]["direct"],
            &value["profiles"]["wrapped"]["settings"],
        ] {
            assert!(scope.get("agent_servers").is_none());
        }
    }
}
