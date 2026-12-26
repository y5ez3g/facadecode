//! SET-6. Read the CLI folders independently of the generated lists.

use std::path::Path;

use serde_json::Value;

pub fn names(include: impl Fn(&Value) -> bool) -> Vec<String> {
    let framework = Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .find(|dir| dir.join("crates/drivers/Cargo.toml").is_file())
        .unwrap();
    let mut rules = Vec::new();
    for entry in std::fs::read_dir(framework.join("crates/drivers/src")).unwrap() {
        let entry = entry.unwrap();
        let name = entry.file_name().into_string().unwrap();
        let path = entry.path().join(format!("{name}.json"));
        if !path.is_file() {
            continue;
        }
        let rule: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        let catalog = &rule["catalog"];
        assert_eq!(catalog["cli"], name.as_str());
        if include(&rule) {
            let test = catalog["test_only"] == true;
            let order = catalog["order"].as_u64().unwrap();
            rules.push((test, order, name));
        }
    }
    rules.sort();
    rules.into_iter().map(|(_, _, name)| name).collect()
}
