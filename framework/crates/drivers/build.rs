//! SET-6. Discover built-ins at build time so listing and looking them up never touches disk.
use std::collections::BTreeMap;
use std::fmt::Write;
use std::fs;
use std::path::{Path, PathBuf};

const TEST_BUILD: &str = r#"any(debug_assertions, feature = "perf")"#;

/// The parts of the kernel's agent runtime whose tests call `agent_tests!`.
const PARTS: [&str; 8] = [
    "delivery",
    "end",
    "enter",
    "keys",
    "output",
    "readiness",
    "start",
    "state",
];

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
        let test = !dir.join("settings.jsonc").is_file();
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
    agent_tests(&catalog, &out);
}

/// Generates a module declaration and a registration for each CLI. Each CLI's `mod.rs` must define
/// `Driver`. A CLI without a `settings.jsonc` file is for tests, and only the builds for them have it.
fn registrations(catalog: &Catalog, out: &Path) {
    // The paths are absolute, as the generated file is not beside the files it names.
    let root = PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").unwrap()).join("src");
    let mut modules = String::new();
    let mut entries = String::new();
    for (id, test) in catalog.values() {
        let folder = root.join(id);
        let rule = folder.join(format!("{id}.json"));
        let settings = folder.join("settings.jsonc");
        let (gate, settings) = if *test {
            (format!("#[cfg({TEST_BUILD})] "), String::new())
        } else {
            (
                String::new(),
                format!(".settings(include_str!({settings:?}))"),
            )
        };
        let (file, module) = (folder.join("mod.rs"), module_name(id));
        writeln!(modules, "{gate}#[path = {file:?}] mod {module};").unwrap();
        writeln!(
            entries,
            "{gate}Registration::new::<{module}::Driver>({id:?}, include_str!({rule:?})){settings},"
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

/// Generates `agent_tests!`, which declares, inside the tests of one part of the kernel's agent
/// runtime, every CLI's own tests for that part. They are in `<cli>/tests/<part>.rs`.
fn agent_tests(catalog: &Catalog, out: &Path) {
    let root = PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").unwrap()).join("src");
    let mut parts = PARTS.map(|part| (part, String::new()));
    for (id, _) in catalog.values() {
        // Most CLIs have no such folder.
        for entry in fs::read_dir(root.join(id).join("tests"))
            .into_iter()
            .flatten()
        {
            let file = entry.unwrap().path();
            if file.extension().is_none_or(|extension| extension != "rs") {
                continue;
            }
            let (_, modules) = parts
                .iter_mut()
                .find(|(part, _)| file.file_stem().unwrap() == *part)
                .unwrap_or_else(|| panic!("{}: expected one of {PARTS:?}", file.display()));
            writeln!(modules, "#[path = {file:?}] mod {};", module_name(id)).unwrap();
        }
    }
    let arms: String = parts
        .iter()
        .map(|(part, modules)| format!("({part}) => {{ {modules} }};\n"))
        .collect();
    let text = format!(
        "/// Declares every CLI's own tests for one part of the kernel's agent runtime.\n\
         #[macro_export] macro_rules! agent_tests {{ {arms} }}\n"
    );
    fs::write(out.join("agent_tests.rs"), text).unwrap();
}

/// The name of a CLI's module. The prefix keeps a CLI named like a keyword or another module apart.
fn module_name(id: &str) -> String {
    format!("program_{}", id.replace('-', "_"))
}
