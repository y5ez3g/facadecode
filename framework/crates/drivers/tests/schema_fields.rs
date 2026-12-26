//! ARCH-6. A field of the kernel's schema is for any CLI. One that a single CLI's code reads belongs
//! in the `own` section of that CLI's JSON, which its driver declares.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde_json::Value;

#[path = "../../../tests/support/catalog.rs"]
mod catalog;

/// The fields that fewer than two CLIs' JSON writes, and what shared code does with each for any
/// CLI. An entry stands for the fields inside it too, and stays when a second CLI writes its field.
const SHARED: &[(&str, &str)] = &[
    (
        "catalog.test_only",
        "the catalog leaves the CLI out of a release",
    ),
    (
        "launch.arguments.equals_value",
        "the argument reader takes a value after `=`",
    ),
    (
        "launch.arguments.exits",
        "the argument reader finds an option that makes the CLI print and exit",
    ),
    (
        "launch.arguments.single_dash",
        "the argument reader takes long options after one dash",
    ),
    (
        "launch.choices.spelling.config.values",
        "a chosen effort is spelled as the CLI takes it",
    ),
    (
        "launch.env.variables[].conditional",
        "a run sets the value where its tools need it",
    ),
    (
        "launch.env.variables[].set",
        "every start and resume sets the value",
    ),
    (
        "launch.env.variables[].startup",
        "a start that answers for the person sets it; none does by default",
    ),
    (
        "launch.env.variables[].work",
        "a run with YOLO on sets it; none does by default",
    ),
    (
        "launch.notes.argument_tail",
        "launch notes describe only the last settings arguments",
    ),
    (
        "launch.notes.arguments",
        "launch notes explain the CLI's fixed arguments",
    ),
    (
        "launch.notes.configured_tools",
        "launch notes say how the tools were configured",
    ),
    (
        "launch.notes.new_session",
        "launch notes say that the run's session was picked",
    ),
    (
        "launch.notes.precedence",
        "launch notes say which server wins",
    ),
    (
        "launch.notes.tools",
        "launch notes say what the tools added",
    ),
    (
        "launch.notes.tools_settings",
        "launch notes say what the tools' settings added",
    ),
    (
        "launch.windows.folder_case",
        "a folder is written as the CLI compares it",
    ),
    (
        "program.home_paths",
        "the program is looked for in the home folder too",
    ),
    ("reading.glyph", "the terminal's title shows the state"),
    (
        "reading.startup.tools",
        "a start opens and closes the panel of MCP servers (START-47)",
    ),
    (
        "reading.windows.narrow_selector",
        "the screen takes a width the CLI draws (TERM-45)",
    ),
    (
        "session.id[].prefixed_uuid",
        "a session ID is checked against its form",
    ),
    (
        "session.id[].prefixed_word",
        "a session ID is checked against its form",
    ),
    (
        "session.needs_id",
        "a start may hold the option only with a session ID (LIFE-48)",
    ),
    (
        "session.new",
        "a start picks the session and names it to the CLI",
    ),
    (
        "session.report.parent_is_program",
        "a shared hook finds its run by the process that started it (LIFE-48)",
    ),
    (
        "session.windows.events",
        "a hook's command is written for the shell that runs it",
    ),
    (
        "project.entry_args",
        "a run whose project entry cannot be added starts without them",
    ),
    (
        "mcp.deferred_tool_list",
        "a relay's agent shows its tools before it lists them",
    ),
    (
        "mcp.native_relay_chain[].executable",
        "a relay is known by the processes over it",
    ),
    (
        "mcp.reconnect_command",
        "a refused relay's answer names the command",
    ),
    (
        "mcp.truncation_mark",
        "a message cut by the CLI is recognized",
    ),
    (
        "project.project_guest",
        "another CLI's session may use this CLI's project server",
    ),
    (
        "project.serve_guest",
        "a run is served by the person's own entry",
    ),
    (
        "typing.line_ms",
        "Enter waits longer for each line typed; not at all by default",
    ),
    (
        "typing.windows.after_paste",
        "a key ends a paste burst before Enter (MSG-34)",
    ),
];

/// The schema's fields by path, and the CLIs whose JSON writes each.
struct Fields<'a> {
    definitions: &'a Value,
    writers: BTreeMap<String, BTreeSet<String>>,
}

impl<'a> Fields<'a> {
    /// `schema` and each schema it stands for or chooses from.
    fn choices(&self, schema: &'a Value) -> Vec<&'a Value> {
        let mut found = vec![schema];
        if let Some(name) = schema["$ref"].as_str() {
            let name = name.rsplit('/').next().unwrap();
            found.extend(self.choices(&self.definitions[name]));
        }
        for key in ["anyOf", "oneOf", "allOf"] {
            for choice in schema[key].as_array().into_iter().flatten() {
                found.extend(self.choices(choice));
            }
        }
        found
    }

    fn declare(&mut self, schema: &'a Value, at: &str) {
        for choice in self.choices(schema) {
            for (name, field) in choice["properties"].as_object().into_iter().flatten() {
                let path = inside(at, name);
                if !self.writers.contains_key(&path) {
                    self.writers.insert(path.clone(), BTreeSet::new());
                    self.declare(field, &path);
                }
            }
            for (key, mark) in [("items", "[]"), ("additionalProperties", "{}")] {
                if choice[key].is_object() {
                    self.declare(&choice[key], &format!("{at}{mark}"));
                }
            }
        }
    }

    fn write(&mut self, cli: &str, schema: &'a Value, value: &Value, at: &str) {
        for choice in self.choices(schema) {
            for (name, value) in value.as_object().into_iter().flatten() {
                if let Some(field) = choice["properties"].get(name) {
                    let path = inside(at, name);
                    self.writers.get_mut(&path).unwrap().insert(cli.to_owned());
                    self.write(cli, field, value, &path);
                } else if choice["additionalProperties"].is_object() {
                    let each = &choice["additionalProperties"];
                    self.write(cli, each, value, &format!("{at}{{}}"));
                }
            }
            if choice["items"].is_object() {
                for value in value.as_array().into_iter().flatten() {
                    self.write(cli, &choice["items"], value, &format!("{at}[]"));
                }
            }
        }
    }
}

fn inside(at: &str, name: &str) -> String {
    match at {
        "" => name.to_owned(),
        at => format!("{at}.{name}"),
    }
}

#[test]
fn arch_6_the_schema_has_no_field_for_one_cli_alone() {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let read = |path: &str| -> Value {
        serde_json::from_slice(&std::fs::read(crates.join(path)).unwrap()).unwrap()
    };
    let schema = read("kernel/schema.json");
    let mut fields = Fields {
        definitions: &schema["$defs"],
        writers: BTreeMap::new(),
    };
    fields.declare(&schema, "");
    // A field that only a CLI for tests writes is not in use.
    let clis = catalog::names(|rule| rule["catalog"]["test_only"] != true);
    assert!(clis.len() > 1, "{clis:?}");
    for cli in &clis {
        let json = read(&format!("drivers/src/{cli}/{cli}.json"));
        fields.write(cli, &schema, &json, "");
    }
    let few: BTreeMap<_, _> = (fields.writers.iter())
        .filter(|(path, clis)| clis.len() < 2 && path.split('.').next() != Some("own"))
        .collect();
    let covers = |entry: &str, path: &str| {
        path.strip_prefix(entry)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with(['.', '[', '{']))
    };
    // A section whose every field is listed needs no entry of its own.
    let listed = |path: &str| {
        SHARED
            .iter()
            .any(|(entry, _)| covers(entry, path) || covers(path, entry))
    };
    let unlisted: Vec<_> = few.iter().filter(|(path, _)| !listed(path)).collect();
    assert!(
        unlisted.is_empty(),
        "fewer than two non-test CLIs use these fields. Move CLI-specific fields to own, remove \
         unused fields or explain their shared use in SHARED: {unlisted:#?}"
    );
    let stale: Vec<_> = (SHARED.iter())
        .filter(|(entry, _)| !fields.writers.contains_key(*entry))
        .collect();
    assert!(
        stale.is_empty(),
        "SHARED lists fields the schema does not have; remove them: {stale:#?}"
    );
}
