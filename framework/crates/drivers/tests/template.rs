//! Every CLI's folder has the same shape, so that one CLI's code is found where any other's is.
//! The folders are read from the disk: one the build passes over is found here.

mod recorded;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use facade_kernel::catalog::PROGRAM_TYPE;
use regex::Regex;
use serde_json::Value;

/// The kernel's traits whose `impl` may need a file of its own beside `mod.rs`.
const PARTS: [(&str, &str); 2] = [("Launch", "launch"), ("Session", "session")];

/// The kernel's traits whose `impl` is in `mod.rs`.
const IN_MODULE: [&str; 3] = ["Program", "Project", "Reading"];

/// The CLIs' folders: every folder of `src`.
fn folders() -> Vec<PathBuf> {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut found = entries(&src);
    found.retain(|path| path.is_dir());
    assert!(!found.is_empty());
    found
}

fn entries(folder: &Path) -> Vec<PathBuf> {
    let mut found: Vec<_> = (fs::read_dir(folder).unwrap())
        .map(|entry| entry.unwrap().path())
        .collect();
    found.sort();
    found
}

fn name(path: &Path) -> &str {
    path.file_name().unwrap().to_str().unwrap()
}

/// The Rust files under `folder`.
fn rust_files(folder: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    for path in entries(folder) {
        if path.is_dir() {
            files.extend(rust_files(&path));
        } else if name(&path).ends_with(".rs") {
            files.push(path);
        }
    }
    files
}

/// What is wrong with `id` as a CLI's name.
fn bad_id(id: &str) -> Option<&'static str> {
    static ID: LazyLock<Regex> = LazyLock::new(|| Regex::new("^[a-z][a-z0-9-]*$").unwrap());
    if !ID.is_match(id) {
        return Some(
            "the CLI ID must start with a lowercase ASCII letter and contain only lowercase ASCII \
             letters, digits and hyphens",
        );
    }
    (id == PROGRAM_TYPE)
        .then_some("the name 'custom' is reserved for programs without a built-in rule")
}

/// What is wrong with the text of a CLI's `mod.rs`, whichever line ends the checkout gave it.
/// `parts` are the files beside it.
fn module_problems(module: &str, display_name: &str, parts: &[&str]) -> Vec<String> {
    let lines: Vec<&str> = module.lines().collect();
    let mut problems = Vec::new();
    let title = format!("//! {display_name}.");
    if lines.first() != Some(&title.as_str()) {
        problems.push(format!("mod.rs does not start with {title:?}"));
    }
    let implements = |name: &str| {
        let start = format!("impl {name} for Driver {{");
        lines.iter().any(|line| line.starts_with(&start))
    };
    for name in IN_MODULE {
        if !implements(name) {
            problems.push(format!("mod.rs has no impl {name} for Driver"));
        }
    }
    for (name, part) in PARTS {
        if parts.contains(&part) {
            if !lines.contains(&format!("mod {part};").as_str()) {
                problems.push(format!("mod.rs has no private mod {part}"));
            }
        } else if !lines.contains(&format!("impl {name} for Driver {{}}").as_str()) {
            problems.push(format!(
                "there is no {part}.rs, and mod.rs has no empty impl {name} for Driver"
            ));
        }
    }
    // What a driver does not know in its JSON is an error only with this attribute.
    let refuses = |at: &[&str]| {
        at[..2] == ["#[derive(Deserialize)]", "#[serde(deny_unknown_fields)]"]
            && at[2].starts_with("struct Driver {")
    };
    if !lines.windows(3).any(refuses) {
        problems.push("mod.rs has no private Driver that refuses unknown fields".into());
    }
    problems
}

/// Whether `source`, one of the files of [`PARTS`], names the part `other` beside it.
fn names_part(source: &str, other: &str) -> bool {
    let path = format!(r"\bsuper::(?:{other}\b|\{{[^;]*\b{other}\b)");
    Regex::new(&path).unwrap().is_match(source)
}

/// `source` up to its tests, whose names may begin with the CLI's.
fn before_tests(source: &str) -> &str {
    static TESTS: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?m)^#\[cfg\(test\)\]\r?\nmod tests \{").unwrap());
    TESTS
        .find(source)
        .map_or(source, |tests| &source[..tests.start()])
}

/// What a folder's files do that no CLI's may.
fn problems(folder: &Path) -> Vec<String> {
    let id = name(folder);
    let mut problems: Vec<String> = bad_id(id).map(String::from).into_iter().collect();
    let json = folder.join(format!("{id}.json"));
    let Ok(rule) = fs::read(&json) else {
        problems.push(format!("no {id}.json"));
        return problems;
    };
    let rule: Value = serde_json::from_slice(&rule).unwrap();
    let expected = [&format!("{id}.json"), "mod.rs", "launch.rs", "session.rs"];
    let known = |path: &PathBuf| expected.contains(&name(path));
    for path in entries(folder).iter().filter(|path| !known(path)) {
        problems.push(format!(
            "unexpected file or folder in the CLI directory: {}",
            name(path)
        ));
    }

    let module = fs::read_to_string(folder.join("mod.rs")).unwrap_or_default();
    let display_name = rule["catalog"]["display_name"].as_str().unwrap();
    let mut parts = Vec::new();
    for (name, part) in PARTS {
        let Ok(source) = fs::read_to_string(folder.join(format!("{part}.rs"))) else {
            continue;
        };
        parts.push(part);
        for (_, other) in PARTS {
            if other != part && names_part(&source, other) {
                problems.push(format!(
                    "{part}.rs uses {other}.rs. What both need belongs in mod.rs"
                ));
            }
        }
        let start = format!("impl {name} for Driver {{");
        match source.lines().find_map(|line| line.strip_prefix(&start)) {
            None => problems.push(format!("{part}.rs has no impl {name} for Driver")),
            Some("}") => problems.push(format!(
                "{part}.rs has an empty impl {name} for Driver, which belongs in mod.rs"
            )),
            Some(_) => {}
        }
    }
    problems.extend(module_problems(&module, display_name, &parts));

    let own = id.replace('-', "_");
    // The build names each folder's module so.
    let modules: Vec<String> = (folders().iter())
        .map(|folder| regex::escape(&name(folder).replace('-', "_")))
        .collect();
    let module_of_a_cli = Regex::new(&format!(r"\bprogram_({})\b", modules.join("|"))).unwrap();
    let prefixed = Regex::new(&format!(r"\bfn {}_\w*", regex::escape(&own))).unwrap();
    for path in rust_files(folder) {
        let file = path.strip_prefix(folder).unwrap().display().to_string();
        let source = fs::read_to_string(&path).unwrap();
        if !source.starts_with("//! ") {
            problems.push(format!("{file} must start with a //! module comment"));
        }
        for wide in ["pub(in ", "pub(crate)"] {
            if source.contains(wide) {
                problems.push(format!(
                    "{file} uses the forbidden visibility prefix {wide:?}"
                ));
            }
        }
        if let Some(found) = module_of_a_cli.find(&source) {
            problems.push(format!("{file} names the module {}", found.as_str()));
        }
        for found in prefixed.find_iter(before_tests(&source)) {
            problems.push(format!(
                "{file} repeats the CLI's name in {}",
                found.as_str()
            ));
        }
    }
    problems
}

#[test]
fn every_cli_s_folder_has_the_same_shape() {
    let mut wrong = Vec::new();
    for folder in folders() {
        let problems = problems(&folder);
        wrong.extend((problems.iter()).map(|problem| format!("{}: {problem}", name(&folder))));
    }
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}

#[test]
fn a_module_reads_the_same_with_either_line_end() {
    const REFUSES: &str = "#[serde(deny_unknown_fields)]\n";
    let traits = IN_MODULE.map(|name| format!("impl {name} for Driver {{}}\n"));
    let module = format!(
        "//! One.\n\nmod launch;\n\n#[derive(Deserialize)]\n{REFUSES}struct Driver {{}}\n\n{}\
         impl Session for Driver {{}}\n",
        traits.concat()
    );
    let loose = module.replace(REFUSES, "");
    for ends in ["\n", "\r\n"] {
        let problems = |module: &str, parts: &[&str]| {
            module_problems(&module.replace('\n', ends), "One", parts)
        };
        assert_eq!(problems(&module, &["launch"]), [""; 0], "{ends:?}");
        assert_eq!(
            problems(&loose, &["launch"]),
            ["mod.rs has no private Driver that refuses unknown fields"],
            "{ends:?}"
        );
        assert_eq!(
            problems(&module, &["session"]),
            [
                "there is no launch.rs, and mod.rs has no empty impl Launch for Driver",
                "mod.rs has no private mod session",
            ],
            "{ends:?}"
        );
    }
}

#[test]
fn a_file_s_code_ends_where_its_tests_begin() {
    let code = "#[cfg(test)]\nconst ONE: u8 = 1;\n\nfn one() {}\n\n";
    let whole = format!("{code}#[cfg(test)]\nmod tests {{\n    fn one_s_test() {{}}\n}}\n");
    for ends in ["\n", "\r\n"] {
        let (code, whole) = (code.replace('\n', ends), whole.replace('\n', ends));
        assert_eq!(before_tests(&whole), code, "{ends:?}");
        assert_eq!(before_tests(&code), code, "no tests: {ends:?}");
    }
}

#[test]
fn a_part_that_names_the_other_is_found() {
    for source in [
        "use super::session::PROMPT_HOOK;",
        "use super::{\n    Driver,\n    session::{PROMPT_HOOK, saved},\n};",
        "    use super::super::session;",
        "super::session::saved(run)",
    ] {
        assert!(names_part(source, "session"), "{source}");
    }
    for source in [
        "use super::{Driver, session_ids};\nuse facade_kernel::session::Session;",
        "use super::session_ids;",
        "use facade_kernel::{launch, session};",
    ] {
        assert!(!names_part(source, "session"), "{source}");
    }
}

/// Every folder is a CLI of the catalog, so none is passed over. A CLI for tests is only in the
/// builds for them.
#[test]
fn every_folder_is_registered() {
    let mut folders = folders();
    folders.retain(|folder| {
        let rule = recorded::read_json(&folder.join(format!("{}.json", name(folder))));
        recorded::TEST_BUILD || rule["catalog"]["test_only"] != true
    });
    let folders: Vec<&str> = folders.iter().map(|folder| name(folder)).collect();
    let mut registered: Vec<&str> = (facade_drivers::catalog().clis().iter())
        .map(|cli| cli.name())
        .collect();
    registered.sort_unstable();
    assert_eq!(registered, folders);
}

/// Each folder of recordings is a CLI's, and each CLI but those for tests has one.
#[test]
fn every_cli_has_its_recordings_and_no_other_folder_does() {
    let cases = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/cases");
    let recordings = entries(&cases);
    let recordings: Vec<&str> = recordings.iter().map(|path| name(path)).collect();
    let mut folders = folders();
    folders.retain(|folder| {
        let rule = recorded::read_json(&folder.join(format!("{}.json", name(folder))));
        rule["catalog"]["test_only"] != true
    });
    let folders: Vec<&str> = folders.iter().map(|folder| name(folder)).collect();
    assert_eq!(recordings, folders);
}

#[test]
fn a_cli_s_name_is_plain_and_no_type_of_entry() {
    for id in ["new-cli", "x2"] {
        assert_eq!(bad_id(id), None, "{id}");
    }
    for id in ["", "New", "2x", "-x", "a_b", "a.b", "custom"] {
        assert!(bad_id(id).is_some(), "{id:?}");
    }
}
