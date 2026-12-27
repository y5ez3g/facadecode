//! SET-6. Discover built-ins at build time so listing and looking them up never touches disk.
use std::collections::BTreeMap;
use std::fmt::Write;
use std::fs;
use std::path::{Path, PathBuf};

const TEST_BUILD: &str = r#"any(debug_assertions, feature = "perf")"#;

type Catalog = BTreeMap<u64, (String, bool)>;

fn main() {
    let folder = "src";
    println!("cargo:rerun-if-changed={folder}");
    let mut catalog = Catalog::new();
    // The CLI that has each program name.
    let mut programs = BTreeMap::<String, String>::new();
    for entry in fs::read_dir(folder).unwrap() {
        // A folder of `src` that holds a rule file of its own name is a CLI's.
        let dir = entry.unwrap().path();
        let mut path = dir.join(dir.file_name().unwrap());
        path.as_mut_os_string().push(".json");
        if !path.is_file() {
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
        // Validate the file stem before using it to generate a Rust module name.
        // In facade.json, the type "custom" selects a program without a built-in rule.
        let plain = id.starts_with(|c: char| c.is_ascii_lowercase())
            && id
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
        assert!(
            plain && id != "custom",
            "{file}: the CLI ID must start with a lowercase ASCII letter and contain only lowercase \
             ASCII letters, digits and hyphens. The name 'custom' is reserved for programs without \
             a built-in rule"
        );
        let entry = &rule["catalog"];
        assert_eq!(
            entry["cli"], id,
            "{file}: catalog.cli must match the file name"
        );
        let order = entry["order"]
            .as_u64()
            .unwrap_or_else(|| panic!("{file}: catalog.order must be a non-negative integer"));
        let test = entry.get("test_only").is_some_and(|value| {
            value
                .as_bool()
                .unwrap_or_else(|| panic!("{file}: catalog.test_only must be a boolean"))
        });
        let program = &rule["program"]["name"];
        if !program.is_null()
            && let Some(other) = programs.insert(program.to_string(), id.to_owned())
        {
            panic!("{file} and the rule of {other} share program.name {program}");
        }
        if let Some((other, _)) = catalog.insert(order, (id.to_owned(), test)) {
            panic!("{file} and the rule of {other} share catalog.order {order}");
        }
    }

    let out = PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    registrations(&catalog, &out);
}

/// Generates a registration for every CLI and a module declaration for each CLI with custom Rust
/// code.
fn registrations(catalog: &Catalog, out: &Path) {
    // The paths are absolute, as the generated file is not beside the files it names.
    let root = PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").unwrap()).join("src");
    let mut modules = String::new();
    let mut entries = String::new();
    for (id, test) in catalog.values() {
        let folder = root.join(id);
        let rule = folder.join(format!("{id}.json"));
        let gate = if *test {
            format!("#[cfg({TEST_BUILD})] ")
        } else {
            String::new()
        };
        let new = if has_code(&folder) {
            let (file, module) = (folder.join("mod.rs"), module_name(id));
            writeln!(modules, "{gate}#[path = {file:?}] mod {module};").unwrap();
            format!("new::<{module}::Driver>")
        } else {
            "rule_only".to_owned()
        };
        writeln!(
            entries,
            "{gate}Registration::{new}({id:?}, include_str!({rule:?})),"
        )
        .unwrap();
    }
    writeln!(
        modules,
        "static REGISTRATIONS: &[Registration] = &[{entries}];"
    )
    .unwrap();
    fs::write(out.join("catalog.rs"), modules).unwrap();
}

/// Whether `folder` contains a Rust source file at the top level. If it does, `mod.rs` must
/// define `Driver`.
fn has_code(folder: &Path) -> bool {
    let mut files = fs::read_dir(folder).unwrap();
    files.any(|file| {
        file.unwrap()
            .path()
            .extension()
            .is_some_and(|kind| kind == "rs")
    })
}

/// The name of a CLI's module. The prefix keeps a CLI named like a keyword or another module apart.
fn module_name(id: &str) -> String {
    format!("program_{}", id.replace('-', "_"))
}
