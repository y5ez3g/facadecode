//! Each built-in CLI has a rule file and a driver in the same folder. Facade Framework embeds the
//! rule file in the program and validates it on first use. The rule describes which program to run,
//! how the CLI interprets arguments, how it reports and resumes sessions, and how to type text into
//! it. It also describes how to read the CLI's state and dialogs from its screen and reports and
//! how to configure Facade Framework's tools and hooks. The driver implements behavior specific to
//! that CLI.
//!
//! A rule's exact name, such as `claude`, selects that rule. Any other word, a path such as
//! `/opt/bin/claude` included, is a program without a rule.

use facade_kernel::rules::catalog::{Catalog, Registration};

// SET-6. Each CLI's module, and REGISTRATIONS in display order.
include!(concat!(env!("OUT_DIR"), "/catalog.rs"));

/// Every built-in CLI.
pub fn catalog() -> &'static Catalog {
    static CATALOG: Catalog = Catalog::new(REGISTRATIONS);
    &CATALOG
}

#[cfg(any(test, feature = "test-support"))]
pub mod test_support;

#[cfg(test)]
mod tests {
    use facade_kernel::rules::arguments::replayable;
    use facade_kernel::rules::session::resume_args;
    use facade_kernel::rules::typing;

    use serde_json::{Value, json};

    use super::*;
    use crate::test_support::{built_in, edited, recorded, registration};

    #[test]
    fn a_rule_file_that_cannot_be_used_is_refused() {
        for (path, value, problem) in [
            ("/reading/glyph/working", json!([]), "reading.glyph"),
            ("/reading/glyph/working", json!(["", "◑"]), "reading.glyph"),
            ("/reading/glyph/resting", json!(""), "reading.glyph"),
            ("/reading/glyph/frame_ms", json!(0), "positive frame_ms"),
            ("/program/programme", json!("claude"), "unknown field"),
            (
                "/reading/composer",
                json!({ "boundary": "^─+$" }),
                "unknown field",
            ),
            (
                "/reading/state",
                json!({ "mechanism": "window" }),
                "unknown field",
            ),
            ("/session/capture", json!("session_end"), "unknown variant"),
            ("/catalog/cli", json!("codex"), "must match the file name"),
            ("/program/name", json!("/usr/bin/claude"), "file name"),
            ("/launch/args", json!(["a\0b"]), "without NUL"),
            (
                "/launch/args",
                json!(["--session=${session_id}"]),
                "literal",
            ),
            (
                "/launch/yolo/work",
                json!({ "args": ["${session_id}"] }),
                "only ${folder}",
            ),
            (
                "/launch/yolo/work",
                json!({ "settings": [1] }),
                "invalid type",
            ),
            (
                "/launch/choices/model",
                json!(["--model"]),
                "exactly one placeholder",
            ),
            (
                "/launch/choices/model",
                json!(["${value}", "${value_json}"]),
                "exactly one placeholder",
            ),
            (
                "/launch/choices/model",
                json!(["${value}", "${session_id}"]),
                "Use ${value}, ${value_toml} or ${value_json}",
            ),
            (
                "/launch/choices/spelling",
                json!({}),
                "how the CLI selects the model",
            ),
            // START-64: a prompt option is written as an option.
            (
                "/session/prompt",
                json!({ "options": ["prompt"] }),
                "Include the leading dash",
            ),
        ] {
            let refused = edited("claude", path, Some(value)).unwrap_err();
            assert!(refused.contains(problem), "{path}: {refused}");
        }
        let path = "/typing/windows/line_break";
        let refused = edited("codex", path, Some(json!("meta_enter"))).unwrap_err();
        assert!(refused.contains("unknown variant"), "{path}: {refused}");
    }

    /// Every field of an `own` section is there, or the JSON is refused.
    #[test]
    fn an_own_section_that_misses_a_field_is_refused() {
        // The fields that a driver can do without.
        let optional: [(&str, &str); 0] = [];
        let with_own = test_support::names(|rule| rule.get("own").is_some());
        assert!(with_own.iter().any(|cli| cli == "codex"));
        for cli in with_own {
            let cli: &'static str = cli.leak();
            let own = test_support::rule_file(cli)["own"]
                .as_object()
                .unwrap()
                .clone();
            for field in own.keys() {
                // The only field of a section goes with it, as an empty section is refused.
                let read = match own.len() {
                    1 => edited(cli, "/own", None),
                    _ => edited(cli, &format!("/own/{field}"), None),
                };
                if optional.contains(&(cli, field)) {
                    assert!(read.is_ok(), "{cli}: {field}");
                    continue;
                }
                let refused = read.unwrap_err();
                let problem = format!("own: missing field `{field}`");
                assert!(refused.contains(&problem), "{cli}: {refused}");
            }
        }
    }

    /// Every driver rejects unknown fields in the `own` section of its CLI's rule file.
    #[test]
    fn an_own_section_with_an_unknown_field_is_refused() {
        for cli in test_support::names(|_| true) {
            let cli: &'static str = cli.leak();
            let mut own = test_support::rule_file(cli)["own"].clone();
            if own.is_null() {
                own = json!({});
            }
            own["unknown"] = json!(true);
            let refused = edited(cli, "/own", Some(own)).unwrap_err();
            let problem = "own.unknown: unknown field `unknown`";
            assert!(refused.contains(problem), "{cli}: {refused}");
        }
    }

    #[test]
    fn a_console_cli_whose_rule_names_no_line_break_keeps_the_carriage_return() {
        let without = edited("codex", "/typing/windows/line_break", None).unwrap();
        assert_eq!(typing::rule(without).windows.line_break, None);
        assert_eq!(
            typing::rule(without).windows.typing().unwrap().line_break,
            None
        );
    }

    /// START-64: a rule without `session.prompt` keeps the start prompt in the words a resume
    /// replays.
    #[test]
    fn a_rule_without_a_start_prompt_keeps_it() {
        let without = edited("codex", "/session/prompt", None).unwrap();
        let words = ["-m", "gpt-5", "Fix the bug"].map(String::from);
        assert_eq!(replayable(without, &words), words);
        assert_eq!(replayable(built_in("codex"), &words), ["-m", "gpt-5"]);
    }

    /// Every folder is a CLI of the catalog, so none is passed over. A CLI for tests is only in the
    /// builds for them.
    #[test]
    fn every_folder_is_registered() {
        let mut registered: Vec<&str> = catalog().clis().iter().map(|cli| cli.name()).collect();
        registered.sort_unstable();
        let built = |rule: &Value| recorded::TEST_BUILD || rule["catalog"]["test_only"] != true;
        assert_eq!(registered, test_support::folders(built));
    }

    #[test]
    fn every_rule_file_reads_with_its_name_and_a_unique_program() {
        let shipping = test_support::names(|rule| rule["catalog"]["test_only"] != true);
        let tests = test_support::names(|rule| rule["catalog"]["test_only"] == true);
        assert_eq!(super::catalog().shipping().collect::<Vec<_>>(), shipping);
        let test_build = cfg!(any(debug_assertions, feature = "perf"));
        assert!(tests.iter().any(|id| id == "fake"));
        assert_eq!(super::catalog().broken(), []);
        // SET-19. The version comes first.
        test_support::names(|rule| {
            assert_eq!(rule.as_object().unwrap().keys().next().unwrap(), "format");
            true
        });
        let enabled = if test_build { tests.as_slice() } else { &[] };
        let every: Vec<_> = (super::catalog().clis().iter())
            .map(|cli| cli.name())
            .collect();
        assert_eq!(every[shipping.len()..], *enabled);
        assert_eq!(
            every,
            test_support::names(|r| test_build || r["catalog"]["test_only"] != true)
        );
        // START-35. The former command remains available as a custom entry.
        assert!(super::catalog().get("agent").unwrap().is_none());
        assert!(shipping.iter().any(|id| id == "grok"));
        assert_eq!(
            super::catalog()
                .get("fake")
                .unwrap()
                .map(|cli| cli.profile().program.name.as_str()),
            test_build.then_some("facade-fakecli")
        );
        for raw in [
            "/opt/bin/claude",
            "./claude",
            "Claude",
            "facade-fakecli",
            "sh",
        ] {
            assert!(
                super::catalog().get(raw).unwrap().is_none(),
                "{raw} is a program without a rule"
            );
        }
    }

    #[test]
    fn resume_arguments_name_the_session_once_as_literal_text() {
        assert_eq!(
            resume_args(built_in("claude").profile(), "${session_id}$1").unwrap(),
            ["--resume", "${session_id}$1"],
            "the ID is filled in once, as text"
        );
    }

    #[test]
    fn msg_59_bad_menus_are_refused() {
        for (key, value, why) in [
            ("selected", json!("("), "regular expression"),
            ("selected", json!(7), "invalid type"),
            ("colour", json!(1), "unknown field"),
            ("wait_kind", json!("other"), "unknown variant"),
            ("hint", json!({ "pattern": "x", "within": 0 }), "nonzero"),
        ] {
            let path = format!("/reading/dialogs/menus/0/{key}");
            let refused = edited("claude", &path, Some(value)).unwrap_err();
            assert!(refused.contains(why), "{refused}");
        }
    }

    #[test]
    fn a_session_rule_resumes_exactly_when_it_is_captured() {
        for (session, problem) in [
            (
                json!({ "capture": "session_start" }),
                "needs session.resume",
            ),
            (
                json!({ "capture": "none", "resume": ["-r", "${session_id}"] }),
                "captured",
            ),
            (
                json!({ "capture": "session_start", "resume": ["--resume"] }),
                "exactly one placeholder",
            ),
            (
                json!({ "capture": "session_start", "resume": ["${session_id}", "${session_id}"] }),
                "exactly one placeholder",
            ),
            (
                json!({ "capture": "session_start", "resume": ["${session_id}", "${model}"] }),
                "exactly one placeholder",
            ),
            (
                json!({ "capture": "launch", "resume": ["${session_id}"] }),
                "needs session.new",
            ),
        ] {
            let refused = edited("claude", "/session", Some(session)).unwrap_err();
            assert!(refused.contains(problem), "{refused}");
        }
    }

    #[test]
    fn a_broken_catalog_never_runs_a_rule_s_name_as_a_program() {
        let agy = registration("agy", "agy", &test_support::rule_file("agy"));
        let broken = Catalog::new(vec![agy.with("agy", "{")].leak());
        assert!(
            broken.get("agy").is_err(),
            "a rule's name fails rather than running as a program"
        );
        assert!(
            broken.get("/bin/sh").unwrap().is_none(),
            "a program without a rule still starts"
        );
    }

    /// The CLIs that get their instructions from a hook are those whose rule says so.
    #[test]
    fn the_rule_says_whether_a_hook_gives_the_instructions() {
        let from_hook: Vec<&str> = (super::catalog().clis().iter())
            .filter(|cli| facade_kernel::rules::mcp::instructs_by_hook(cli))
            .map(|cli| cli.name())
            .collect();
        assert_eq!(
            from_hook,
            test_support::names(|r| r["mcp"]["managed_instructions_from_hook"] == true
                && (r["catalog"]["test_only"] != true
                    || cfg!(any(debug_assertions, feature = "perf"))))
        );
    }
}
