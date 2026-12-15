use serde_json::Value;
use std::path::Path;

pub fn read_json(dir: &Path, name: &str) -> Value {
    serde_json::from_slice(&std::fs::read(dir.join(name)).expect("read json")).expect("parse json")
}

pub fn event_content(dir: &Path, name: &str) -> Value {
    let event = read_json(dir, name);
    serde_json::from_str(event["content"].as_str().expect("content string")).expect("content json")
}
