//! What a CLI's grammar of arguments refuses and reads.

use facade_kernel::arguments::{Refused, check_managed_options};
use facade_kernel::catalog::Cli;

use crate::catalog;

/// The arguments `args` that `cli`'s grammar refuses, each as `index:option`, `index:key` or
/// `index:positional`.
pub fn refused(cli: &str, args: &[&str]) -> Vec<String> {
    let grammar = find(cli).profile().arguments();
    grammar
        .refused(&words(args))
        .into_iter()
        .map(|refused| match refused {
            Refused::Option { index, option } | Refused::Standalone { index, option } => {
                format!("{index}:{option}")
            }
            Refused::Key { index, key } => format!("{index}:{key}"),
            Refused::Positional { index } => format!("{index}:positional"),
        })
        .collect()
}

/// What `cli`'s grammar refuses when each of `options` is given two values, `<option> a b`, each
/// as `<option> index:positional`.
pub fn second_values_refused(cli: &str, options: &[&str]) -> Vec<String> {
    options
        .iter()
        .flat_map(|&option| {
            let said = refused(cli, &[option, "a", "b"]);
            said.into_iter().map(move |each| format!("{option} {each}"))
        })
        .collect()
}

/// What an entry's `args` of `args` say is wrong for `cli`.
pub fn problems(cli: &str, args: &[&str]) -> Vec<String> {
    let grammar = find(cli).profile().arguments();
    grammar.problems(&words(args), &format!("clis.{cli}.args"))
}

/// Whether a managed run of `cli` takes `args`, else why it does not.
pub fn check(cli: &str, args: &[&str]) -> Result<(), String> {
    check_managed_options(find(cli), &words(args))
}

/// The arguments that give `cli` a model and an effort (SET-12).
pub fn choice_args(cli: &str, model: Option<&str>, effort: Option<&str>) -> Vec<String> {
    find(cli).profile().choices().args(model, effort)
}

/// Whether a start's own words choose a model, and an effort, as `cli` reads them (SET-12).
pub fn chosen(cli: &str, line: &[&str]) -> (bool, bool) {
    let profile = find(cli).profile();
    let words = words(line);
    profile.choices().chosen_in(profile.arguments(), &words)
}

fn find(cli: &str) -> &'static Cli {
    catalog().get(cli).unwrap().unwrap()
}

fn words(line: &[&str]) -> Vec<String> {
    line.iter().map(|word| word.to_string()).collect()
}
