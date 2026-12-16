//! SET-6. Discover built-ins at build time so listing and looking them up never touches disk.
use std::collections::BTreeMap;
use std::fmt::Write;
use std::fs;
use std::path::PathBuf;

fn main() {
    let folder = "../../rules";
    println!("cargo:rerun-if-changed={folder}");
    let mut catalog = BTreeMap::new();
    for entry in fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|ext| ext != "json") || !path.is_file() {
            continue;
        }
        let file = path.display();
        let bytes = fs::read(&path).unwrap_or_else(|err| panic!("{file}: {err}"));
        let rule: serde_json::Value =
            serde_json::from_slice(&bytes).unwrap_or_else(|err| panic!("{file}: {err}"));
        let id = path
            .file_stem()
            .unwrap()
            .to_str()
            .unwrap_or_else(|| panic!("{file}: expected a UTF-8 rule name"));
        assert_eq!(rule["cli"], id, "{file}: cli must match the file name");
        let order = rule["order"]
            .as_u64()
            .unwrap_or_else(|| panic!("{file}: order must be a non-negative integer"));
        let test = rule.get("test_only").is_some_and(|value| {
            value
                .as_bool()
                .unwrap_or_else(|| panic!("{file}: test_only must be a boolean"))
        });
        if let Some((other, _)) = catalog.insert(order, (id.to_owned(), test)) {
            panic!("{file} and {folder}/{other}.json share order {order}");
        }
    }

    let mut source = String::new();
    for (name, test) in [("FILES", false), ("TEST_FILES", true)] {
        if test {
            source.push_str("#[cfg(any(debug_assertions, feature = \"perf\"))]\n");
        }
        let files = catalog.values().filter(|(_, only)| *only == test);
        let count = files.clone().count();
        writeln!(source, "const {name}: [(&str, &str); {count}] = [").unwrap();
        for (id, _) in files {
            let path = format!("/../../rules/{id}.json");
            writeln!(
                source,
                r#"({id:?}, include_str!(concat!(env!("CARGO_MANIFEST_DIR"), {path:?}))),"#
            )
            .unwrap();
        }
        source.push_str("];\n");
    }
    source.push_str("#[cfg(not(any(debug_assertions, feature = \"perf\")))] const TEST_FILES: [(&str, &str); 0] = [];\n");
    let out = PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    fs::write(out.join("catalog.rs"), source).unwrap();
}
