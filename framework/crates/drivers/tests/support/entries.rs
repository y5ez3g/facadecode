//! The entries of a `facade.json` written in a test, and what is wrong with them.
#![allow(dead_code, reason = "each user reads some of the entries")]

use facade_kernel::entries::{Entry, find, read};

use crate::catalog;

/// `text` as a JSON string literal.
fn quoted(text: &str) -> String {
    serde_json::to_string(text).unwrap()
}

pub const FILE: &str = "~/.facade/facade.json";

/// The entries of a settings file holding `text`.
pub fn entries(text: &str) -> Vec<Entry> {
    read(
        catalog(),
        &facade_base::settings::parse(text, FILE).expect("the file reads as a whole"),
    )
}

/// The entry `name` of a settings file whose `clis` is `clis`.
pub fn entry(name: &str, clis: &str) -> Entry {
    let entries = entries(&format!("{{\"clis\": {clis}}}"));
    find(&entries, name).expect("the entry is there").clone()
}

/// What is wrong with the entry `name`, `value` in a file of it alone.
pub fn problems(name: &str, value: &str) -> Vec<String> {
    entry(name, &format!("{{{}: {value}}}", quoted(name))).problems
}

pub fn at(column: usize, problem: &str) -> String {
    format!("{FILE}:1:{column}: {problem}")
}
