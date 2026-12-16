//! SET-6. Read the rule directory independently of the generated lists.

use std::path::Path;

use serde_json::Value;

pub fn names(include: impl Fn(&Value) -> bool) -> Vec<String> {
    let framework = Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .find(|dir| dir.join("crates/rules/Cargo.toml").is_file())
        .unwrap();
    let mut rules = Vec::new();
    for entry in std::fs::read_dir(framework.join("rules")).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|ext| ext != "json") || !path.is_file() {
            continue;
        }
        let rule: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(rule["cli"], path.file_stem().unwrap().to_str().unwrap());
        if include(&rule) {
            let test = rule["test_only"] == true;
            let order = rule["order"].as_u64().unwrap();
            rules.push((test, order, rule["cli"].as_str().unwrap().to_owned()));
        }
    }
    rules.sort();
    rules.into_iter().map(|(_, _, name)| name).collect()
}
