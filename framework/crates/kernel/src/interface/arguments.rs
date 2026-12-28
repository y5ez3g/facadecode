//! Parses options, values, configuration overrides and positional arguments according to the
//! CLI's `launch.arguments` rules.
//!
//! For built-in CLIs, Facade Framework rejects reserved options and configuration keys, options
//! that require a standalone launch or cause an early exit, positional arguments and `--` in an
//! entry's `args` (SET-11). It passes a `custom` entry's arguments through unchanged.
//!
//! The `launch.choices` rules describe how to pass the model and effort to the CLI and how to
//! recognize choices already present in its arguments (SET-12).

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::LazyLock;

use regex::{Captures, Regex};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::interface::catalog::{Cli, Profile, given, is_literal};
use crate::interface::config::toml_string;
use crate::interface::rule_text::Wrong;
use crate::interface::session::{Prompt, PromptWords};

/// Where a choice goes: `${value}` as given, `${value_toml}` and `${value_json}` quoted.
static VALUE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\$\{value(_toml|_json)?\}").expect("the value pattern is valid"));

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
    /// Options that override the CLI's configuration, and the keys Facade Framework owns.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "given"
    )]
    #[schemars(with = "ConfigGrammar")]
    pub(crate) config: Option<ConfigGrammar>,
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

/// Options that override the CLI's configuration.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ConfigGrammar {
    /// The options.
    pub(crate) options: Vec<String>,
    /// The keys Facade Framework sets, each covering the keys above and below it.
    pub(crate) reserved: Vec<String>,
}

/// The arguments that give the CLI a model and an effort (SET-12).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Choices {
    /// Passes the model, with one `${value}`, `${value_toml}` or `${value_json}`. Without it
    /// the CLI takes no model from Facade Framework.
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

/// The CLI's own ways to pick a model and an effort.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Spelling {
    /// The options that pick the model.
    #[serde(default)]
    pub(crate) model: Vec<String>,
    /// The options that pick the effort.
    #[serde(default)]
    pub(crate) effort: Vec<String>,
    /// The configuration overrides that pick them.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "given"
    )]
    #[schemars(with = "ChoiceKeys")]
    pub(crate) config: Option<ChoiceKeys>,
}

/// The configuration keys that pick the model and the effort.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ChoiceKeys {
    /// The model's key.
    pub(crate) model: String,
    /// The effort's key.
    pub(crate) effort: String,
    /// How the CLI reads an override's value.
    #[serde(default)]
    pub(crate) values: OverrideValues,
}

/// How the CLI reads the value of a configuration override.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum OverrideValues {
    /// As JSON.
    #[default]
    Json,
    /// As TOML, or as a plain word where it is not valid TOML.
    TomlOrWord,
}

/// An option found among a CLI's arguments: where it is, how many arguments it spans, and its
/// value where it has one.
#[derive(Debug, PartialEq)]
pub struct Found {
    /// The index of the option in the argument list.
    pub index: usize,
    /// The number of arguments the option spans, including its values.
    pub span: usize,
    /// The option's first value, if any.
    pub value: Option<String>,
}

/// The values of the options `found` gives, all of them, or None where one has no value.
pub fn values(found: &[Found]) -> Option<Vec<&str>> {
    found.iter().map(|found| found.value.as_deref()).collect()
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

/// A configuration override found among a CLI's arguments: where it is, how many arguments it
/// spans, its key, and its value where its text holds `=`.
#[derive(Debug, PartialEq)]
pub struct Override {
    /// The index of the override in the argument list.
    pub index: usize,
    /// The number of arguments the override spans.
    pub span: usize,
    /// The configuration key with leading and trailing whitespace removed.
    pub key: String,
    /// The text after the first `=`, or `None` if the override contains no `=`.
    pub value: Option<String>,
}

/// The value of a CLI choice, as a literal option argument or as a configuration value.
pub enum ChoiceValue {
    /// The value of a CLI option.
    Option(String),
    /// The value of a configuration override, exactly as written.
    Override(String),
}

/// An argument Facade Framework refuses in an entry's `args`.
pub enum Refused {
    /// An option reserved for Facade Framework or the `--` marker that ends the list of options.
    Option {
        /// The argument's index.
        index: usize,
        /// The option name as written in the grammar, or `--`.
        option: String,
    },
    /// An option the CLI accepts only in a standalone launch.
    Standalone {
        /// The argument's index.
        index: usize,
        /// The option name as written in the grammar.
        option: String,
    },
    /// A configuration key Facade Framework sets itself.
    Key {
        /// The argument's index.
        index: usize,
        /// The configuration key.
        key: String,
    },
    /// An argument that is no option's value.
    Positional {
        /// The argument's index.
        index: usize,
    },
}

/// What the launch notes can disclose about an argument added by Facade Framework (SEC-23).
pub(crate) enum Added {
    /// The option name and, if the rules allow it, its value.
    Option { name: String, value: Option<String> },
    /// The override flag and, if the rules allow it, the configuration key.
    Override { flag: String, key: Option<String> },
    /// A subcommand that Facade Framework selected for the run.
    Subcommand(String),
}

impl ArgsGrammar {
    /// What is wrong with `args`, the entry's `args` at `setting` (SET-11, SET-5, SET-9, SET-13,
    /// SET-17, SEC-45). Each problem names the place and the option or key, never a value, which
    /// may be a secret.
    pub fn problems(&self, args: &[String], setting: &str) -> Vec<String> {
        self.problems_at(args, setting)
            .into_iter()
            .map(|(_, message)| message)
            .collect()
    }

    /// The problems that [`problems`](Self::problems) returns, each with the index of its argument.
    pub fn problems_at(&self, args: &[String], setting: &str) -> Vec<(usize, String)> {
        let needs = self
            .standalone
            .as_ref()
            .map_or("", |them| them.needs.as_str());
        let say = |refused: Refused| match refused {
            Refused::Option { index, option } => (
                index,
                format!(
                    "{setting}[{index}] is {option}, which Facade Framework manages. Remove this \
                     argument"
                ),
            ),
            Refused::Standalone { index, option } => (
                index,
                format!(
                    "{setting}[{index}] is {option}, which is for a standalone launch. A managed \
                     run requires {needs}. Remove this argument"
                ),
            ),
            Refused::Key { index, key } => (
                index,
                format!(
                    "{setting}[{index}] sets {key}, which Facade Framework manages. Remove this \
                     argument"
                ),
            ),
            Refused::Positional { index } => (
                index,
                format!(
                    "{setting}[{index}] is not an option. Facade Framework supplies the task and \
                     working folder; args accepts only options and their values"
                ),
            ),
        };
        self.refused(args).into_iter().map(say).collect()
    }

    /// The arguments Facade Framework refuses, read as the CLI reads them. After `--` every
    /// argument is refused, since Facade Framework places the end of the options itself, before the
    /// task it gives.
    pub fn refused(&self, args: &[String]) -> Vec<Refused> {
        let standalone = self
            .standalone
            .as_ref()
            .map_or(&[][..], |them| &them.options);
        let reserved_key = |key: &str| {
            !key.is_empty()
                && self.config.as_ref().is_some_and(|config| {
                    config.reserved.iter().any(|own| same_or_nested(own, key))
                })
        };
        self.read(args)
            .filter_map(|Piece { index, kind, .. }| match kind {
                Kind::End => Some(Refused::Option {
                    index,
                    option: "--".into(),
                }),
                Kind::Positional => Some(Refused::Positional { index }),
                Kind::Override { text } => {
                    let (key, _) = key_and_value(text.as_deref().unwrap_or(""));
                    reserved_key(key).then(|| Refused::Key {
                        index,
                        key: key.to_string(),
                    })
                }
                Kind::Option { .. } => self
                    .named_in(&args[index], &self.reserved)
                    .map(|option| Refused::Option { index, option })
                    .or_else(|| {
                        self.named_in(&args[index], standalone)
                            .map(|option| Refused::Standalone { index, option })
                    }),
            })
            .collect()
    }

    /// Every `option` in `args`, in each spelling the CLI reads it by itself (its value apart,
    /// after `=`, or none), with its value (SET-11). Text that only looks like the option, as
    /// another option's value or after the end of the options, is not it.
    pub fn found(&self, args: &[String], option: &str) -> Vec<Found> {
        let mut found = Vec::new();
        for Piece { index, span, kind } in self.read(args) {
            let Kind::Option {
                name,
                written,
                values,
            } = kind
            else {
                continue;
            };
            let by_itself = !matches!(written, Written::Attached | Written::Run);
            if by_itself && self.is_option(&name, option) {
                let value = values.into_iter().next();
                found.push(Found { index, span, value });
            }
        }
        found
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

    /// The configuration overrides in `args`, in order, with their keys and values (SET-11), as
    /// a CLI reads `-c key=value`. None where one has no text, as a `-c` at the end.
    pub fn overrides(&self, args: &[String]) -> Option<Vec<Override>> {
        let mut overrides = Vec::new();
        for Piece { index, span, kind } in self.read(args) {
            if let Kind::Override { text } = kind {
                let text = text?;
                let (key, value) = key_and_value(&text);
                overrides.push(Override {
                    index,
                    span,
                    key: key.to_string(),
                    value: value.map(str::to_string),
                });
            }
        }
        Some(overrides)
    }

    /// Whether `args`, before the end of their options, hold one of `options` in a spelling the
    /// CLI reads, or an override of `key`. For some CLIs `--model=x` is a flag of its own, and a run
    /// of short options holds each letter up to one that takes a value.
    pub fn holds(&self, args: &[String], options: &[String], key: Option<&str>) -> bool {
        let names = |piece: &Piece| match &piece.kind {
            Kind::Option {
                written: Written::Run,
                ..
            } => self.named_in(&args[piece.index], options).is_some(),
            Kind::Option { name, .. } => self.is_one_of(name, options),
            Kind::Override { text } => match (key, text) {
                (Some(key), Some(text)) => key_and_value(text).0 == key,
                _ => false,
            },
            Kind::Positional | Kind::End => false,
        };
        self.read(args)
            .take_while(|piece| piece.kind != Kind::End)
            .any(|piece| names(&piece))
    }

    /// The last value given for a choice. A CLI option takes precedence over a configuration
    /// override. An option that appeared without a value still takes precedence.
    pub fn choice_value(
        &self,
        args: &[String],
        options: &[String],
        key: Option<&str>,
    ) -> Option<ChoiceValue> {
        let mut option = None;
        let mut config = None;
        for piece in self.read(args).take_while(|piece| piece.kind != Kind::End) {
            match piece.kind {
                Kind::Option { name, values, .. } if self.is_one_of(&name, options) => {
                    option = Some(values.into_iter().next().map(ChoiceValue::Option));
                }
                Kind::Override { text: Some(text) } => {
                    let (found, value) = key_and_value(&text);
                    if key == Some(found) {
                        config = value.map(|value| ChoiceValue::Override(value.to_string()));
                    }
                }
                _ => {}
            }
        }
        option.unwrap_or(config)
    }

    /// `args` without the CLI's own choice of a session and without its start prompt, read as the
    /// CLI reads them (START-64). Each of `options` and of `prompt.options` goes with its value, in
    /// every spelling the CLI reads, and so does a run of short options that holds one. Where the
    /// first argument that is no option's is one of `subcommands`, it goes too, with the next
    /// argument that is no option's. An option this grammar does not describe reads the next
    /// argument as its value; where that argument is one of `subcommands`, the CLI reads the option
    /// alone and the argument as the subcommand, so the option stays and the subcommand goes. The
    /// arguments that are no option's that `prompt.words` names go too. Where those after the end
    /// of the options are among them, the end goes with them; otherwise nothing after it goes.
    fn without(
        &self,
        args: &[String],
        options: &[String],
        subcommands: &[String],
        prompt: &Prompt,
    ) -> Vec<String> {
        let options: Vec<String> = options.iter().chain(&prompt.options).cloned().collect();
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
                    names_session || prompt.words == PromptWords::All
                }
                Kind::Positional => prompt.words == PromptWords::All,
                Kind::End => {
                    if prompt.words == PromptWords::None {
                        kept.extend_from_slice(&args[index..]);
                    }
                    break;
                }
                Kind::Override { .. } => false,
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
    /// Only the first value of an option can appear, and only if `shown_values` lists it for
    /// that option. An override can show a key listed in `keys`, a reserved key or a key nested
    /// under a reserved key. The key may contain only ASCII letters, digits, dots, hyphens and
    /// underscores. Only positional arguments listed in `subcommands` appear in the notes.
    pub(crate) fn describe_added(
        &self,
        args: &[String],
        shown_values: &BTreeMap<String, Vec<String>>,
        keys: &[String],
        subcommands: &[&str],
    ) -> Vec<Added> {
        self.read(args)
            .filter_map(|part| match part.kind {
                Kind::Option { name, values, .. } => {
                    let shown = shown_values.get(&name);
                    let value = (values.into_iter().next())
                        .filter(|value| shown.is_some_and(|shown| shown.contains(value)));
                    let plain = name
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'));
                    (value.is_some() || plain).then_some(Added::Option { name, value })
                }
                Kind::Override { text } => {
                    let names = self.config.as_ref()?;
                    let flag = self.named_in(&args[part.index], &names.options)?;
                    let (key, _) = key_and_value(text.as_deref()?);
                    let generated = keys.iter().any(|shown| shown == key)
                        || names.reserved.iter().any(|reserved| {
                            key == reserved
                                || key
                                    .strip_prefix(reserved)
                                    .is_some_and(|rest| rest.starts_with('.'))
                        });
                    let plain = key
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'-'));
                    let key = (generated && plain).then(|| key.to_owned());
                    Some(Added::Override { flag, key })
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

    /// An override at `at`, `-c key=value`, `--config=key=value` or `-ckey=value`: its span and
    /// kind. None where the argument is no override option.
    fn read_override(&self, args: &[String], at: usize) -> Option<(usize, Kind)> {
        let arg = args[at].as_str();
        let config = self.config.as_ref()?;
        for option in &config.options {
            if arg == option {
                // If the next argument starts with `-`, treat it as the override text only if
                // `required` lists this option.
                let text = args.get(at + 1).filter(|next| {
                    self.is_one_of(option, &self.required) || !next.starts_with('-')
                });
                let span = if text.is_some() { 2 } else { 1 };
                let text = text.cloned();
                return Some((span, Kind::Override { text }));
            }
            let Some(rest) = arg.strip_prefix(option.as_str()) else {
                continue;
            };
            let glued = is_short(option).then_some(rest);
            if let Some(text) = rest.strip_prefix('=').or(glued) {
                let text = Some(text.to_owned());
                return Some((1, Kind::Override { text }));
            }
        }
        None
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
    fn is_one_of(&self, written: &str, options: &[String]) -> bool {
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

impl Choices {
    /// The arguments passing `model` and `effort` to the CLI. A choice that is None, or that the
    /// CLI does not accept, adds nothing.
    pub fn args(&self, model: Option<&str>, effort: Option<&str>) -> Vec<String> {
        let wanted = self.both().into_iter().zip([model, effort]);
        let given = wanted.filter_map(|(choice, value)| Some((choice.args?, value?)));
        given
            .flat_map(|(args, value)| args.iter().map(move |arg| with_value(arg, value)))
            .collect()
    }

    /// Whether the person's own `words` for the CLI, parsed with `grammar`, already pick the model
    /// and the effort (SET-12). What they pick belongs to the start, so an entry's choice is not
    /// added on top.
    pub fn chosen_in(&self, grammar: &ArgsGrammar, words: &[String]) -> (bool, bool) {
        let [model, effort] = self
            .both()
            .map(|choice| grammar.holds(words, choice.options, choice.key));
        (model, effort)
    }

    /// The choices known from the actual CLI words, before adding managed run options.
    pub fn values_in(&self, grammar: &ArgsGrammar, words: &[String]) -> [Option<String>; 2] {
        self.both().map(|choice| {
            let value = match grammar.choice_value(words, choice.options, choice.key)? {
                ChoiceValue::Option(value) => value,
                ChoiceValue::Override(value) => self.override_string(&value)?,
            };
            (!value.trim().is_empty()).then_some(value)
        })
    }

    /// Whether the CLI accepts `choice` (`model` or `effort`) from Facade Framework.
    pub(crate) fn takes(&self, choice: &str) -> bool {
        self.both()
            .iter()
            .any(|known| known.name == choice && known.args.is_some())
    }

    pub(crate) fn check(&self) -> Result<(), Wrong> {
        let keyed = self.spelling.config.is_some();
        for (name, args, options) in [
            ("model", &self.model, &self.spelling.model),
            ("effort", &self.effort, &self.spelling.effort),
        ] {
            let Some(args) = args else {
                continue;
            };
            let at = |problem: String| Wrong::value(format!("launch.choices.{name}"), problem);
            if args.iter().any(|arg| arg.contains('\0')) {
                return Err(at(format!(
                    "launch.choices.{name} contains a NUL character. Remove all NUL characters"
                )));
            }
            let named: usize = args.iter().map(|arg| VALUE.find_iter(arg).count()).sum();
            let literal = args
                .iter()
                .all(|arg| is_literal(&VALUE.replace_all(arg, "")));
            if named != 1 || !literal {
                return Err(at(format!(
                    "launch.choices.{name} must contain exactly one placeholder. Use \
                     ${{value}}, ${{value_toml}} or ${{value_json}}"
                )));
            }
            if options.is_empty() && !keyed {
                let problem =
                    format!("launch.choices.spelling must specify how the CLI selects the {name}");
                return Err(Wrong::value("launch.choices.spelling", problem));
            }
        }
        Ok(())
    }

    /// Model first, then effort.
    fn both(&self) -> [Choice<'_>; 2] {
        let keys = self.spelling.config.as_ref();
        [
            Choice {
                name: "model",
                args: self.model.as_deref(),
                options: &self.spelling.model,
                key: keys.map(|keys| keys.model.as_str()),
            },
            Choice {
                name: "effort",
                args: self.effort.as_deref(),
                options: &self.spelling.effort,
                key: keys.map(|keys| keys.effort.as_str()),
            },
        ]
    }

    /// Decodes the value of a native configuration override, as `spelling.config.values` says.
    fn override_string(&self, value: &str) -> Option<String> {
        match self.spelling.config.as_ref()?.values {
            OverrideValues::TomlOrWord => {
                match toml::from_str::<toml::Table>(&format!("value={value}")) {
                    Ok(table) => table.get("value")?.as_str().map(str::to_owned),
                    Err(_) => {
                        // Plain words that TOML wants quoted are accepted too.
                        let value = value.trim();
                        value
                            .chars()
                            .all(|c| c.is_ascii_alphanumeric() || "_.:/@+-".contains(c))
                            .then(|| value.to_owned())
                    }
                }
            }
            OverrideValues::Json => serde_json::from_str(value).ok(),
        }
    }
}

/// Refuses an option of the rule's `launch.arguments.standalone` among the words of a start, its
/// entry's and its own, or the saved words a resume replays: a managed run needs what the
/// option turns off, such as the extension that gives it Facade Framework's tools or reports
/// its session.
pub fn check_managed_options(cli: &Cli, args: &[String]) -> Result<(), String> {
    let grammar = cli.profile().arguments();
    let Some(standalone) = &grammar.standalone else {
        return Ok(());
    };
    let mut options = standalone.options.iter();
    match options.find(|option| !grammar.found(args, option).is_empty()) {
        Some(option) => Err(format!(
            "{option} is for a standalone launch. A managed {} run requires {}. Run {} directly \
             with this option.",
            cli.display_name(),
            standalone.needs,
            cli.profile().program.name
        )),
        None => Ok(()),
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
            &session.prompt,
        )
    }
}

/// The arguments that pass a resumed agent's saved `model` and `effort`. Its saved `words` carry
/// a choice they already make (SET-12).
pub fn replay_choices(
    cli: &Cli,
    model: Option<&str>,
    effort: Option<&str>,
    words: &[String],
) -> Vec<String> {
    let profile = cli.profile();
    let (has_model, has_effort) = profile.choices().chosen_in(profile.arguments(), words);
    profile
        .choices()
        .args(model.filter(|_| !has_model), effort.filter(|_| !has_effort))
}

/// The first option of `session.needs_id` in `words` without a session ID in one of the CLI's own
/// forms as its value, as written: Facade Framework could not tell which session the CLI opens
/// (LIFE-48).
pub(crate) fn untold_session<'a>(profile: &'a Profile, words: &[String]) -> Option<&'a str> {
    given_options(profile, &profile.session.needs_id, words)
        .filter(|(_, found)| {
            let id = found.value.as_deref();
            id.and_then(|id| profile.session.canonical_id(id)).is_none()
        })
        .min_by_key(|(_, found)| found.index)
        .map(|(option, _)| option)
}

/// The session `words` name with a value given to one of `session.options`, the last one
/// given, such as `--resume <id>` or `-s <id>`, in its one spelling where it is an ID of the
/// CLI's. The words keep the value as written (LIFE-48).
pub(crate) fn named_session(profile: &Profile, words: &[String]) -> Option<String> {
    let given = given_options(profile, &profile.session.options, words)
        .filter_map(|(_, found)| Some((found.index, found.value?)));
    let (_, id) = given.max_by_key(|(index, _)| *index)?;
    Some(profile.session.canonical_id(&id).unwrap_or(id))
}

/// Whether `words` choose the CLI's session with one of `session.options` or
/// `session.subcommands`, whether or not they name it.
pub(crate) fn chooses_session(profile: &Profile, words: &[String]) -> bool {
    let session = &profile.session;
    let grammar = profile.arguments();
    let kept = grammar.without(
        words,
        &session.options,
        &session.subcommands,
        &Prompt::default(),
    );
    kept != words
}

/// The parts of a configuration key: `mcp_servers."a.b".command` is `mcp_servers`, `a.b`,
/// `command`.
pub fn key_parts(key: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut part = String::new();
    let mut quote = None;
    for char in key.trim().chars() {
        match quote {
            Some(open) if char == open => quote = None,
            Some(_) => part.push(char),
            None if char == '"' || char == '\'' => quote = Some(char),
            None if char == '.' => parts.push(std::mem::take(&mut part).trim().to_string()),
            None => part.push(char),
        }
    }
    parts.push(part.trim().to_string());
    parts
}

/// `path` as one argument.
pub fn path_argument(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

/// For each match in `words`, yields the option's listed name and where it was found. Results
/// follow the order of `options`.
fn given_options<'a>(
    profile: &'a Profile,
    options: &'a [String],
    words: &[String],
) -> impl Iterator<Item = (&'a str, Found)> {
    options.iter().flat_map(move |option| {
        let found = profile.arguments().found(words, option);
        found.into_iter().map(move |found| (option.as_str(), found))
    })
}

/// One of the two choices, with everything the section says about it.
struct Choice<'a> {
    name: &'static str,
    args: Option<&'a [String]>,
    options: &'a [String],
    key: Option<&'a str>,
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
    /// A configuration override, with its `key=value` text where it has one.
    Override { text: Option<String> },
    /// An argument that is no option's.
    Positional,
    /// `--`, the end of the options.
    End,
}

/// How an option's value is written.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Written {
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
        } else if let Some(read) = self.grammar.read_override(self.args, self.at) {
            read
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

/// Splits an override at the first `=`. Returns the trimmed key and the value, if any.
fn key_and_value(text: &str) -> (&str, Option<&str>) {
    match text.split_once('=') {
        Some((key, value)) => (key.trim(), Some(value)),
        None => (text.trim(), None),
    }
}

/// Whether `option` is one dash and one character other than a dash.
fn is_short(option: &str) -> bool {
    let mut chars = option.chars();
    chars.next() == Some('-')
        && chars.next().is_some_and(|char| char != '-')
        && chars.next().is_none()
}

/// Whether keys `a` and `b` are the same or one lies below the other, so setting either sets the
/// other.
fn same_or_nested(a: &str, b: &str) -> bool {
    key_parts(a)
        .iter()
        .zip(key_parts(b))
        .all(|(left, right)| *left == right)
}

/// `arg` with its placeholder replaced by `value`, quoted as the placeholder asks.
fn with_value(arg: &str, value: &str) -> String {
    let quote = |found: &Captures| match found.get(1).map(|suffix| suffix.as_str()) {
        None => value.to_string(),
        Some("_toml") => toml_string(value),
        Some(_) => serde_json::to_string(value).expect("a string is JSON"),
    };
    VALUE.replace_all(arg, quote).into_owned()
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
