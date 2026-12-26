//! ARCH-6. Check names in shared production Rust, independent of how a choice is written.
use std::collections::HashSet;
use std::fs;
use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;

#[path = "../../../tests/support/catalog.rs"]
mod catalog;

// Tokenize comments, strings and identifiers. Count braces to skip each test item
// separately so a production item after a test module is still checked.
fn violation(source: &str, forbidden: impl Fn(&str) -> bool) -> Option<&str> {
    static TOKENS: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r##"(?s)//[^\n]*|/\*.*?\*/|r#+".*?"#+|"(?:\\.|[^"\\])*"|'(?:\\.|[^'\\])'|#\[cfg\((?:test|all\(test,[^\]]*\))\)\]|[{};]|\w+"##).unwrap()
    });
    let mut test = false;
    let mut depth = 0;
    for token in TOKENS.find_iter(source).map(|m| m.as_str()) {
        if token.starts_with("#[cfg(") {
            test = true;
        } else if test {
            match token {
                "{" => depth += 1,
                "}" => depth -= 1,
                _ => (),
            }
            test = depth != 0 || !matches!(token, "}" | ";");
        } else if !token.starts_with("//") && !token.starts_with("/*") {
            let name = token
                .strip_prefix("r#")
                .map_or(token, |r| r.trim_matches('#'));
            if forbidden(name) {
                return Some(token);
            }
        }
    }
    None
}

/// Whether `folder` is one CLI's: the one with its JSON.
fn belongs_to_a_cli(folder: &Path) -> bool {
    let mut json = folder.join(folder.file_name().unwrap());
    json.as_mut_os_string().push(".json");
    folder.is_dir() && json.is_file()
}

fn check(path: &Path, forbidden: &impl Fn(&str) -> bool) {
    if path.is_dir() {
        for entry in fs::read_dir(path).unwrap() {
            let child = entry.unwrap().path();
            if !belongs_to_a_cli(&child) && !child.ends_with("tests") {
                check(&child, forbidden);
            }
        }
        return;
    }
    let file = path.file_name().unwrap().to_str().unwrap();
    if !file.ends_with(".rs") || file.ends_with("_tests.rs") || file == "tests.rs" {
        return;
    }
    let source = fs::read_to_string(path).unwrap();
    if let Some(token) = violation(&source, forbidden) {
        panic!("{} directly names {token}", path.display());
    }
}

#[test]
fn arch_6_shared_code_leaves_cli_choices_to_the_drivers() {
    let forbidden: HashSet<String> = catalog::names(|_| true)
        .into_iter()
        .flat_map(|name| {
            [
                format!("{name:?}"),
                format!("program_{}", name.replace('-', "_")),
            ]
        })
        .collect();
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let forbidden = |name: &str| forbidden.contains(name);
    check(&root.join("build.rs"), &forbidden);
    check(&root.join("src"), &forbidden);
}

/// The CLIs whose name is a word the code also uses for other things. Only a string that is just
/// the name, or the CLI's module, names one of these.
const ORDINARY: [&str; 0] = [];

/// The names of the CLIs that ship: each one's own, and the one people know it by.
fn cli_names() -> Names {
    let shipping = catalog::names(|rule| rule["catalog"]["test_only"] != true);
    let known = facade_drivers::catalog();
    let names = shipping.iter().flat_map(|name| {
        let shown = known.get(name).unwrap().unwrap().display_name();
        [name.as_str(), shown]
    });
    Names::new(names, &ORDINARY)
}

/// Names to look for in the tokens of a source.
struct Names {
    /// Each as the words it is made of.
    words: Vec<Vec<String>>,
    /// The tokens that name one whose name is an ordinary word.
    exact: HashSet<String>,
}

impl Names {
    fn new<'a>(names: impl IntoIterator<Item = &'a str>, ordinary: &[&str]) -> Self {
        let (exact, whole): (Vec<_>, Vec<_>) =
            (names.into_iter()).partition(|name| ordinary.contains(name));
        let exact = (exact.into_iter())
            .flat_map(|name| [format!("{name:?}"), format!("program_{name}")])
            .collect();
        // An identifier writes `OpenCode` as one word or two.
        let words = (whole.into_iter())
            .flat_map(|name| [words(name, false), words(name, true)])
            .collect();
        Names { words, exact }
    }

    /// Whether `token` names one: in whole words of a string, or in whole parts of an identifier.
    fn in_token(&self, token: &str) -> bool {
        let found = words(token, !token.contains('"'));
        self.exact.contains(token)
            || (self.words.iter()).any(|name| found.windows(name.len()).any(|at| at == name))
    }
}

/// The words of `text` in lowercase, split where a character is no letter or digit, and with `cases`
/// also where an identifier's next word starts with a capital: `PiCommand`, `MCPServer`.
fn words(text: &str, cases: bool) -> Vec<String> {
    static CASES: LazyLock<Regex> =
        LazyLock::new(|| Regex::new("([a-z0-9])([A-Z])|([A-Z])([A-Z][a-z])").unwrap());
    let text = match cases {
        true => CASES.replace_all(text, "$1$3 $2$4"),
        false => text.into(),
    };
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_lowercase)
        .collect()
}

/// The long options that the CLIs' rule files hold, as string literals.
fn cli_options() -> HashSet<String> {
    fn add(value: &serde_json::Value, options: &mut HashSet<String>) {
        match value {
            serde_json::Value::String(text) if text.starts_with("--") => {
                let option = text.split('=').next().unwrap();
                options.insert(format!("{option:?}"));
            }
            serde_json::Value::Array(items) => items.iter().for_each(|item| add(item, options)),
            serde_json::Value::Object(fields) => {
                fields.values().for_each(|field| add(field, options));
            }
            _ => {}
        }
    }
    let mut options = HashSet::new();
    for cli in facade_drivers::catalog().clis() {
        let profile = cli.profile();
        add(
            &serde_json::to_value(&profile.launch).unwrap(),
            &mut options,
        );
        add(
            &serde_json::to_value(&profile.session).unwrap(),
            &mut options,
        );
        add(
            &serde_json::to_value(&profile.project.entry_args).unwrap(),
            &mut options,
        );
    }
    options
}

#[test]
fn arch_6_the_kernel_and_the_daemon_name_no_cli_and_no_option_of_one() {
    let names = cli_names();
    let options = cli_options();
    for option in ["--permission-mode", "--agent"] {
        assert!(options.contains(&format!("{option:?}")), "{option}");
    }
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    for name in ["kernel", "daemon"] {
        check(&crates.join(name).join("src"), &|token: &str| {
            token == "facade_drivers" || names.in_token(token) || options.contains(token)
        });
    }
}

/// The daemon and the `facade` program ask the kernel about a CLI and never read its JSON
/// themselves, so that the kernel alone decides what a field means.
#[test]
fn arch_6_only_the_kernel_and_the_drivers_read_a_cli_s_json() {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    for name in ["daemon", "facade"] {
        check(&crates.join(name).join("src"), &|token: &str| {
            matches!(token, "profile" | "Profile")
        });
    }
}

#[test]
fn a_name_is_matched_as_it_is_written() {
    let names = Names::new(
        ["a.b", "two-part", "Shown (Name)", "OneWord", "open"],
        &["open"],
    );
    for named in [
        "\"a.b\"",
        "two_part",
        "\"run Two Part now\"",
        "isolate_two_part_plugin",
        "TWO_PART_COMMAND",
        "TwoPartCommand",
        "\"Shown (Name) 2\"",
        "\"OneWord\"",
        "oneword_plugin",
        "OneWordPlugin",
        "\"open\"",
        "program_open",
        "program_two_part",
    ] {
        assert!(names.in_token(named), "{named}");
    }
    for other in [
        "\"axb\"",
        "twopart",
        "open",
        "Open",
        "open_file",
        "\"open it\"",
        "\"reopen\"",
        "program_opened",
    ] {
        assert!(!names.in_token(other), "{other}");
    }
}

#[test]
fn a_cli_is_named_by_whole_words() {
    let names = cli_names();
    for named in [
        r#""codex""#,
        r#""Qoder: /mcp reload""#,
        r#""Run Claude Code again""#,
        "isolate_agy_plugin",
        "PI_COMMAND",
        "PiCommand",
        "kiro_cli",
    ] {
        assert!(
            violation(named, |token| names.in_token(token)).is_some(),
            "{named}"
        );
    }
    for other in ["pid", "\"typing\"", "copilots", "// Codex", "\"grokking\""] {
        assert_eq!(
            violation(other, |token| names.in_token(token)),
            None,
            "{other}"
        );
    }
}

#[test]
fn a_cli_that_ships_is_known_by_either_name() {
    let names = cli_names();
    for cli in facade_drivers::catalog().clis() {
        if cli.profile().catalog.test_only {
            continue;
        }
        for name in [cli.name(), cli.display_name()] {
            let source = format!("cli.eq({name:?})");
            let found = violation(&source, |token| names.in_token(token));
            assert!(found.is_some(), "{source}");
            let comment = format!("// {name}");
            assert_eq!(violation(&comment, |token| names.in_token(token)), None);
        }
    }
}

#[test]
fn a_name_is_a_whole_literal_or_a_generated_module_identifier() {
    let names: HashSet<String> =
        HashSet::from([r#""pi""#.into(), r#""codex""#.into(), "program_pi".into()]);
    for source in [
        r#"match rule.map(|r| r.cli.as_str()) { Some("pi") => {} }"#,
        r#"cli.eq("codex")"#,
        r##"Some(r#"pi"#)"##,
        "use crate::program_pi as selected;",
        "#[cfg(test)] mod t { fn nested() {} } fn f() {program_pi::run()}",
    ] {
        assert!(
            violation(source, |name| names.contains(name)).is_some(),
            "{source}"
        );
    }
    for source in [
        r#""ready" == client.status"#,
        "program_name::is_valid()",
        "program_pi_extra()",
        r#"print("test pi"); // "pi""#,
        r#"#[cfg(test)] mod t { fn f() { cli.eq("pi") } }"#,
        r#"#[cfg(all(test, windows))] mod t { fn f() { cli.eq("pi") } }"#,
    ] {
        assert_eq!(
            violation(source, |name| names.contains(name)),
            None,
            "{source}"
        );
    }
}
