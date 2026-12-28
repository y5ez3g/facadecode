//! Parses options, values and positional arguments according to the CLI's `launch.arguments`
//! rules. [`launch`](crate::interface::launch) asks the CLI's driver what an option sets.
//!
//! For built-in CLIs, Facade Framework rejects reserved options and configuration keys, options
//! that require a standalone launch or cause an early exit, positional arguments and `--` in an
//! entry's `args` (SET-11). It passes a `custom` entry's arguments through unchanged.
//!
//! The `launch.choices` rules describe how to pass the model and effort to the CLI and how to
//! recognize choices already present in its arguments (SET-12).

use std::collections::BTreeMap;
use std::path::Path;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::interface::rule_text::{Wrong, given, is_literal};
use crate::interface::{Cli, Profile};

/// The placeholder for a model or reasoning effort in `launch.choices`.
const VALUE: &str = "${value}";

/// How the CLI reads its arguments (SET-11). Options are written as the CLI takes them.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ArgsGrammar {
    /// The options Facade Framework sets or decides itself, in all their spellings.
    pub(crate) reserved: Vec<String>,
    /// Options that take no value: the next argument is never theirs.
    #[serde(default)]
    pub(crate) flags: Vec<String>,
    /// Options only a standalone launch takes.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "given"
    )]
    #[schemars(with = "Standalone")]
    pub(crate) standalone: Option<Standalone>,
    /// Options the CLI looks for before its others, wherever they stand, to print and exit.
    #[serde(default)]
    pub(crate) exits: Vec<String>,
    /// Reserved short options that take a value glued on.
    #[serde(default)]
    pub(crate) attached: Vec<String>,
    /// Options that take values up to the next option.
    #[serde(default)]
    pub(crate) variadic: Vec<String>,
    /// Whether one dash starts a long option, as in Go; there are no short-option runs.
    #[serde(default)]
    pub(crate) single_dash: bool,
    /// For a CLI that reads `-cp` as `-c -p`: the short options that take a value.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "given"
    )]
    #[schemars(with = "Vec<String>")]
    pub(crate) clusters: Option<Vec<String>>,
    /// Options that take the next argument even when it starts with `-`.
    #[serde(default)]
    pub(crate) required: Vec<String>,
    /// Whether `--name=value` gives `--name` a value.
    #[serde(default = "yes")]
    pub(crate) equals_value: bool,
}

/// Options that only a standalone launch takes, as a managed run needs what they turn off.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Standalone {
    /// The options.
    pub(crate) options: Vec<String>,
    /// What the managed run needs that they turn off.
    pub(crate) needs: String,
}

/// The arguments that give the CLI a model and an effort (SET-12).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Choices {
    /// Arguments for passing the model to the CLI, with exactly one `${value}` placeholder. If this
    /// field is absent, Facade Framework cannot pass a model to the CLI.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "given"
    )]
    #[schemars(with = "Vec<String>")]
    pub(crate) model: Option<Vec<String>>,
    /// Passes the effort, as `model` does the model.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "given"
    )]
    #[schemars(with = "Vec<String>")]
    pub(crate) effort: Option<Vec<String>>,
    /// How the person's own words already pick a model or an effort.
    #[serde(default)]
    pub(crate) spelling: Spelling,
}

/// The CLI options that select a model or reasoning effort directly. The driver recognizes choices
/// embedded in option values, such as `-c model=…`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Spelling {
    /// The options that pick the model.
    #[serde(default)]
    pub(crate) model: Vec<String>,
    /// The options that pick the effort.
    #[serde(default)]
    pub(crate) effort: Vec<String>,
}

/// An option found among a CLI's arguments: where it is, how many arguments it spans, and its
/// value where it has one.
#[derive(Debug, PartialEq)]
pub struct Found {
    /// The option name as written, without its value. For a group of short options, this is the
    /// name of the option that takes a value, or the whole group if none takes a value.
    pub name: String,
    /// How the option and its value are written.
    pub written: Written,
    /// The index of the option in the argument list.
    pub index: usize,
    /// The number of arguments the option spans, including its values.
    pub span: usize,
    /// The option's first value, if any.
    pub value: Option<String>,
}

/// For each option in `found`, returns its starting index and the number of arguments it spans.
/// [`without_spans`] uses these pairs to remove the options and their values.
pub fn spans(found: &[Found]) -> impl Iterator<Item = (usize, usize)> + Clone + '_ {
    found.iter().map(|found| (found.index, found.span))
}

/// `words` without the arguments `taken` gives, each its index and the number of words it spans.
pub fn without_spans(
    words: &[String],
    taken: impl Iterator<Item = (usize, usize)> + Clone,
) -> Vec<String> {
    let is_taken = |at: usize| {
        taken
            .clone()
            .any(|(index, span)| (index..index + span).contains(&at))
    };
    let kept = words.iter().enumerate().filter(|(at, _)| !is_taken(*at));
    kept.map(|(_, word)| word.clone()).collect()
}

/// What the launch notes can disclose about an argument added by Facade Framework (SEC-23).
pub(crate) enum Added {
    /// The option name and, if the rules allow it, its value.
    Option { name: String, value: Option<String> },
    /// The option name and the configuration key that its value sets.
    Key { name: String, key: String },
    /// A subcommand that Facade Framework selected for the run.
    Subcommand(String),
}

impl ArgsGrammar {
    /// Lists the problems the rule alone detects in `args`, with the index of each offending
    /// argument. It parses `args` as the CLI does. It rejects `--` and everything after it because
    /// Facade Framework inserts its own `--` before the task.
    pub(crate) fn problems(&self, args: &[String]) -> Vec<(usize, String)> {
        let managed = |option: &str| {
            format!("is {option}, which Facade Framework manages. Remove this argument")
        };
        let problem = |Piece { index, kind, .. }: Piece| {
            let option = match kind {
                Kind::End => return Some((index, managed("--"))),
                Kind::Positional => {
                    let problem = "is not an option. Facade Framework supplies the task and \
                                   working folder; args accepts only options and their values";
                    return Some((index, problem.to_owned()));
                }
                Kind::Option { .. } => &args[index],
            };
            if let Some(option) = self.named_in(option, &self.reserved) {
                return Some((index, managed(&option)));
            }
            let Standalone { options, needs } = self.standalone.as_ref()?;
            let option = self.named_in(option, options)?;
            let problem = format!(
                "is {option}, which is for a standalone launch. A managed run requires {needs}. \
                 Remove this argument"
            );
            Some((index, problem))
        };
        self.read(args).filter_map(problem).collect()
    }

    /// Returns the options in `args` in order, stopping at `--`.
    pub fn options<'a>(&'a self, args: &'a [String]) -> impl Iterator<Item = Found> + 'a {
        self.read(args).filter_map(|piece| match piece.kind {
            Kind::Option {
                name,
                written,
                values,
            } => Some(Found {
                name,
                written,
                index: piece.index,
                span: piece.span,
                value: values.into_iter().next(),
            }),
            Kind::Positional | Kind::End => None,
        })
    }

    /// Every `option` in `args`, in each spelling the CLI reads it by itself (its value apart,
    /// after `=`, or none), with its value (SET-11). Text that only looks like the option, as
    /// another option's value or after the end of the options, is not it.
    pub fn found(&self, args: &[String], option: &str) -> Vec<Found> {
        self.options(args)
            .filter(|found| found.stands_alone() && self.is_option(&found.name, option))
            .collect()
    }

    /// Each option of `exits` in `args`, with its index. The CLI looks for them before it reads its
    /// other arguments, so each argument counts as written, in an option's value or after `--` too.
    /// An option listed with a final `=` also counts with any value after it.
    pub(crate) fn exits_at<'a>(
        &'a self,
        args: &'a [String],
    ) -> impl Iterator<Item = (usize, &'a str)> {
        args.iter().enumerate().filter_map(move |(index, arg)| {
            let option = self
                .exits
                .iter()
                .find_map(|option| match option.strip_suffix('=') {
                    Some(name) => arg.starts_with(option.as_str()).then_some(name),
                    None => (arg == option).then_some(option.as_str()),
                })?;
            Some((index, option))
        })
    }

    /// `args` without the CLI's own choice of a session and without its start prompt, read as the
    /// CLI reads them (START-64). Removes each option listed in `options` or `prompt` along with
    /// its value, in any form the CLI accepts. If a group of short options includes one of them, it
    /// removes the whole group. Where the first argument that is no option's is one of
    /// `subcommands`, it goes too, with the next argument that is no option's. An option this
    /// grammar does not describe reads the next argument as its value; where that argument is one
    /// of `subcommands`, the CLI reads the option alone and the argument as the subcommand, so the
    /// option stays and the subcommand goes.
    ///
    /// If `prompt` is absent, it also removes all positional arguments, `--` and everything after
    /// it. If `prompt` is present, it keeps the remaining positional arguments. It removes `--` and
    /// everything after it only if `prompt` lists `--`.
    fn without(
        &self,
        args: &[String],
        options: &[String],
        subcommands: &[String],
        prompt: Option<&[String]>,
    ) -> Vec<String> {
        let prompt_options = prompt.unwrap_or_default();
        let options: Vec<String> = options.iter().chain(prompt_options).cloned().collect();
        let options = options.as_slice();
        let mut kept = Vec::new();
        let mut first = true;
        let mut names_session = false;
        for Piece { index, span, kind } in self.read(args) {
            let left_out = match kind {
                Kind::Option {
                    written: Written::Run,
                    ..
                } => self.named_in_run(&args[index], options).is_some(),
                Kind::Option { name, .. } if self.is_one_of(&name, options) => true,
                Kind::Option {
                    name,
                    written: Written::Apart,
                    values,
                } if first
                    && !self.describes(&name)
                    && values
                        .first()
                        .is_some_and(|value| subcommands.contains(value)) =>
                {
                    kept.push(args[index].clone());
                    first = false;
                    names_session = true;
                    true
                }
                Kind::Option { .. } => false,
                Kind::Positional if names_session => {
                    names_session = false;
                    true
                }
                Kind::Positional if first => {
                    first = false;
                    names_session = subcommands.contains(&args[index]);
                    names_session || prompt.is_none()
                }
                Kind::Positional => prompt.is_none(),
                Kind::End => {
                    if prompt.is_some() && !prompt_options.iter().any(|option| option == "--") {
                        kept.extend_from_slice(&args[index..]);
                    }
                    break;
                }
            };
            if !left_out {
                kept.extend_from_slice(&args[index..index + span]);
            }
        }
        kept
    }

    /// The index of the `--` that ends the options of `args`, else their length.
    pub(crate) fn end_of_options(&self, args: &[String]) -> usize {
        let end = self.read(args).find(|piece| piece.kind == Kind::End);
        end.map_or(args.len(), |piece| piece.index)
    }

    /// Describes added arguments for the launch notes without exposing arbitrary values (SEC-23).
    /// Only the first value of an option can appear, and only if `shown_values` lists it for that
    /// option. `key` returns the configuration key set by an option's value if the launch notes may
    /// show that key. Only positional arguments listed in `subcommands` appear in the notes.
    pub(crate) fn describe_added(
        &self,
        args: &[String],
        shown_values: &BTreeMap<String, Vec<String>>,
        key: impl Fn(&str, &str) -> Option<String>,
        subcommands: &[&str],
    ) -> Vec<Added> {
        self.read(args)
            .filter_map(|part| match part.kind {
                Kind::Option { name, values, .. } => {
                    let value = values.into_iter().next();
                    if let Some(key) = value.as_deref().and_then(|value| key(&name, value)) {
                        return Some(Added::Key { name, key });
                    }
                    let shown = shown_values.get(&name);
                    let value =
                        value.filter(|value| shown.is_some_and(|shown| shown.contains(value)));
                    let plain = name
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'));
                    (value.is_some() || plain).then_some(Added::Option { name, value })
                }
                Kind::Positional if subcommands.contains(&args[part.index].as_str()) => {
                    Some(Added::Subcommand(args[part.index].clone()))
                }
                Kind::Positional | Kind::End => None,
            })
            .collect()
    }

    /// Whether the last of `args` is a value of an option that takes every value up to the next
    /// option, so that it would take what follows as its own too.
    pub(crate) fn takes_what_follows(&self, args: &[String]) -> bool {
        self.read(args)
            .last()
            .is_some_and(|piece| match piece.kind {
                Kind::Option { name, written, .. } => {
                    matches!(written, Written::Alone | Written::Apart)
                        && self.is_one_of(&name, &self.variadic)
                }
                _ => false,
            })
    }

    fn read<'a>(&'a self, args: &'a [String]) -> Reader<'a> {
        Reader {
            grammar: self,
            args,
            at: 0,
            ended: false,
        }
    }

    /// The option at `at`, an argument that starts with `-`: its span with the arguments that are
    /// its value, and its kind.
    fn read_option(&self, args: &[String], at: usize) -> (usize, Kind) {
        let arg = &args[at];
        let chars: Vec<char> = arg.chars().collect();
        let long = arg.starts_with("--")
            || (self.single_dash && chars.len() > 2 && chars[1] != '-' && chars[2] != '-');
        let equals = chars.iter().position(|&c| c == '=');
        let run = !long && self.clusters.is_some() && chars.len() != 2 && equals != Some(2);
        if run {
            return self.read_run(args, at, &chars);
        }
        if self.equals_value
            && let Some(sign) = equals.filter(|&sign| sign > 1)
        {
            let name = chars[..sign].iter().collect();
            let value = chars[sign + 1..].iter().collect();
            return (1, option(name, Written::Equals, vec![value]));
        }
        let glued = (!long)
            .then(|| {
                self.attached
                    .iter()
                    .find(|short| arg.len() > short.len() && arg.starts_with(short.as_str()))
            })
            .flatten();
        if let Some(short) = glued {
            let value = arg[short.len()..].to_string();
            return (1, option(short.clone(), Written::Attached, vec![value]));
        }
        self.read_apart(args, at, arg)
    }

    /// A run of short options at `at`, `-cp`: each letter is an option up to the first that takes
    /// a value, which takes the rest of the run, or else the next argument. The piece names the
    /// option that takes the value, or the whole run if none is known to take one.
    fn read_run(&self, args: &[String], at: usize, chars: &[char]) -> (usize, Kind) {
        let arg = &args[at];
        let takes_value = self.clusters.as_deref().unwrap_or_default();
        let letters = chars.iter().enumerate().skip(1);
        let valued = letters
            .take_while(|(_, letter)| letter.is_ascii_alphanumeric())
            .find(|(_, letter)| takes_value.contains(&format!("-{letter}")));
        let as_run = |(span, kind): (usize, Kind)| match kind {
            Kind::Option { name, values, .. } => (span, option(name, Written::Run, values)),
            kind => (span, kind),
        };
        let Some((place, letter)) = valued else {
            // The last option in the run may still take the next argument as its value.
            return as_run(self.read_apart(args, at, arg));
        };
        let short = format!("-{letter}");
        let rest: String = chars[place + 1..].iter().collect();
        match (rest.is_empty(), place) {
            (true, _) => as_run(self.read_apart(args, at, &short)),
            (false, 1) => (1, option(short, Written::Attached, vec![rest])),
            (false, _) => (1, option(short, Written::Run, vec![rest])),
        }
    }

    /// `name`, alone in the argument at `at`, with the arguments after it that are its value: none
    /// for a flag, the next one whatever it is for an option that takes any, then those that are
    /// no option, one at most unless the option is variadic.
    fn read_apart(&self, args: &[String], at: usize, name: &str) -> (usize, Kind) {
        if self.is_one_of(name, &self.flags) {
            return (1, option(name.to_string(), Written::Alone, Vec::new()));
        }
        let limit = if self.is_one_of(name, &self.variadic) {
            usize::MAX
        } else {
            1
        };
        let mut rest = args[at + 1..].iter().peekable();
        let mut values: Vec<String> = Vec::new();
        if self.is_one_of(name, &self.required)
            && let Some(value) = rest.next()
        {
            values.push(value.clone());
        }
        while values.len() < limit
            && let Some(value) = rest.next_if(|value| !value.starts_with('-'))
        {
            values.push(value.clone());
        }
        let written = if values.is_empty() {
            Written::Alone
        } else {
            Written::Apart
        };
        (1 + values.len(), option(name.to_string(), written, values))
    }

    /// The option of `options` that the argument `arg` names in any spelling the CLI reads: by
    /// itself, `--x=value`, a short option with its value glued on, a long option after one dash,
    /// or a letter of a run of short options.
    fn named_in(&self, arg: &str, options: &[String]) -> Option<String> {
        self.named_whole(arg, options)
            .or_else(|| self.named_glued(arg, options))
            .or_else(|| self.named_in_run(arg, options))
    }

    fn named_whole(&self, arg: &str, options: &[String]) -> Option<String> {
        let names = |option: &&String| match arg.strip_prefix(option.as_str()) {
            _ if self.single_dash => self.is_option(arg, option),
            Some(rest) => rest.is_empty() || rest.starts_with('='),
            None => false,
        };
        options.iter().find(names).cloned()
    }

    fn named_glued(&self, arg: &str, options: &[String]) -> Option<String> {
        if arg.starts_with("--") {
            return None;
        }
        let glued = |short: &&String| {
            options.contains(short) && arg.len() > short.len() && arg.starts_with(short.as_str())
        };
        self.attached.iter().find(glued).cloned()
    }

    /// A letter of `options` in the run `arg`, before the first letter that takes a value.
    fn named_in_run(&self, arg: &str, options: &[String]) -> Option<String> {
        let takes_value = self.clusters.as_ref()?;
        if arg.starts_with("--") {
            return None;
        }
        for letter in arg.chars().skip(1) {
            let short = format!("-{letter}");
            if options.contains(&short) {
                return Some(short);
            }
            if takes_value.contains(&short) || !letter.is_ascii_alphanumeric() {
                break;
            }
        }
        None
    }

    /// Whether `written` names `option`. A CLI that reads one dash and two alike names an option
    /// without its dashes and any `=value`: `-p`, `--p` and `-p=true` are all `p`.
    fn is_option(&self, written: &str, option: &str) -> bool {
        if !self.single_dash {
            return written == option;
        }
        let bare = |name: &'_ str| -> String {
            let name = name
                .strip_prefix("--")
                .or_else(|| name.strip_prefix('-'))
                .unwrap_or(name);
            name.split('=').next().unwrap_or(name).to_string()
        };
        bare(written) == bare(option)
    }

    /// Whether `written` names one of `options`.
    pub(crate) fn is_one_of(&self, written: &str, options: &[String]) -> bool {
        options.iter().any(|option| self.is_option(written, option))
    }

    /// Whether this grammar says how `option` takes a value: none, the next argument whatever it
    /// is, several, or one glued on.
    fn describes(&self, option: &str) -> bool {
        [&self.flags, &self.required, &self.variadic, &self.attached]
            .iter()
            .any(|options| self.is_one_of(option, options))
    }
}

impl Found {
    /// Whether the option stands alone. Its value, if any, follows `=` or appears as a separate
    /// argument.
    pub fn stands_alone(&self) -> bool {
        !matches!(self.written, Written::Attached | Written::Run)
    }
}

impl Choices {
    /// The arguments passing `model` and `effort` to the CLI. A choice that is None, or that the
    /// CLI does not accept, adds nothing.
    pub fn args(&self, model: Option<&str>, effort: Option<&str>) -> Vec<String> {
        let wanted = [(&self.model, model), (&self.effort, effort)].into_iter();
        let given = wanted.filter_map(|(args, value)| Some((args.as_ref()?, value?)));
        given
            .flat_map(|(args, value)| args.iter().map(move |arg| arg.replace(VALUE, value)))
            .collect()
    }

    /// Whether the CLI accepts `choice` (`model` or `effort`) from Facade Framework.
    pub(crate) fn takes(&self, choice: &str) -> bool {
        match choice {
            "model" => self.model.is_some(),
            "effort" => self.effort.is_some(),
            _ => false,
        }
    }

    pub(crate) fn check(&self) -> Result<(), Wrong> {
        for (name, args) in [("model", &self.model), ("effort", &self.effort)] {
            let Some(args) = args else {
                continue;
            };
            let at = |problem: String| Wrong::value(format!("launch.choices.{name}"), problem);
            if args.iter().any(|arg| arg.contains('\0')) {
                return Err(at(format!(
                    "launch.choices.{name} contains a NUL character. Remove all NUL characters"
                )));
            }
            let named: usize = args.iter().map(|arg| arg.matches(VALUE).count()).sum();
            let literal = args.iter().all(|arg| is_literal(&arg.replace(VALUE, "")));
            if named != 1 || !literal {
                return Err(at(format!(
                    "launch.choices.{name} must contain exactly one placeholder. Use {VALUE}"
                )));
            }
        }
        Ok(())
    }
}

impl Cli {
    /// The words of a start that a resume can replay: `words` without the CLI's own choice of a
    /// session, which a resume makes with `session.resume`, and without the start prompt, which the
    /// session already holds (START-64).
    pub fn replayable(&self, words: &[String]) -> Vec<String> {
        let profile = self.profile();
        let session = &profile.session;
        profile.arguments().without(
            words,
            &session.options,
            &session.subcommands,
            session.prompt.as_deref(),
        )
    }
}

/// Whether `words` choose the CLI's session with one of `session.options` or
/// `session.subcommands`, whether or not they name it.
pub(crate) fn chooses_session(profile: &Profile, words: &[String]) -> bool {
    let session = &profile.session;
    let grammar = profile.arguments();
    grammar.without(words, &session.options, &session.subcommands, Some(&[])) != words
}

/// `path` as one argument.
pub fn path_argument(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

/// One piece of a CLI's arguments as its parser reads it: where it starts, how many arguments it
/// takes up, and what it is.
#[derive(Debug, PartialEq)]
struct Piece {
    index: usize,
    span: usize,
    kind: Kind,
}

#[derive(Debug, PartialEq)]
enum Kind {
    /// An option: its name as written (before `=` or a glued value; a whole run of short options
    /// for [`Written::Run`]), how its value is written, and its values.
    Option {
        name: String,
        written: Written,
        values: Vec<String>,
    },
    /// An argument that is no option's.
    Positional,
    /// `--`, the end of the options.
    End,
}

/// How an option and its value are written.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Written {
    /// `--name=value`.
    Equals,
    /// Glued to a short option, `-mgpt-5`.
    Attached,
    /// In the arguments that follow.
    Apart,
    /// No value.
    Alone,
    /// Inside a run of short options, `-cp`.
    Run,
}

/// Walks a CLI's arguments one piece at a time, as the CLI's own parser does. An argument taken
/// as a value is never read again; after `--` each argument is its own positional piece.
struct Reader<'a> {
    grammar: &'a ArgsGrammar,
    args: &'a [String],
    at: usize,
    ended: bool,
}

impl Iterator for Reader<'_> {
    type Item = Piece;

    fn next(&mut self) -> Option<Piece> {
        let arg = self.args.get(self.at)?;
        let (span, kind) = if self.ended || arg == "-" || !arg.starts_with('-') {
            (1, Kind::Positional)
        } else if arg == "--" {
            self.ended = true;
            (1, Kind::End)
        } else {
            self.grammar.read_option(self.args, self.at)
        };
        let piece = Piece {
            index: self.at,
            span,
            kind,
        };
        self.at += span;
        Some(piece)
    }
}

fn option(name: String, written: Written, values: Vec<String>) -> Kind {
    Kind::Option {
        name,
        written,
        values,
    }
}

/// Supplies the default value `true` for an omitted field.
fn yes() -> bool {
    true
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn only_an_option_with_values_of_its_own_takes_what_follows() {
        let grammar = json!({ "reserved": [], "variadic": ["--allow"], "flags": ["-v"] });
        let grammar: ArgsGrammar = serde_json::from_value(grammar).unwrap();
        for (line, takes) in [
            ("--config a --allow tools", true),
            ("--allow", true),
            ("--allow=tools", false),
            ("--allow tools --config a", false),
            ("--allow tools -v", false),
            ("--other", false),
            ("", false),
        ] {
            let args: Vec<String> = line.split_whitespace().map(str::to_owned).collect();
            assert_eq!(grammar.takes_what_follows(&args), takes, "{line}");
        }
    }
}
