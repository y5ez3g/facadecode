//! The catalog pairs each built-in CLI's validated [`Profile`] with its driver. The drivers crate
//! registers each CLI's JSON file and driver type. The catalog loads each registration on first
//! use and caches the result.
//!
//! Other crates can read the eight required sections through [`Cli::profile`]. Only the kernel
//! can access the driver through [`Cli`]. The [`Program`] trait lets drivers identify the native
//! command behind a launcher script and check the CLI's version.

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Component, Path};
use std::sync::OnceLock;

use facade_base::programs;
use facade_base::system::{SYSTEM, System};
use schemars::JsonSchema;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::value::RawValue;
use serde_json::{Map, Value};

use crate::rules::arguments::{ArgsGrammar, Choices};
use crate::rules::environment::EnvironmentRule;
use crate::rules::rule_text::Wrong;
use crate::rules::{launch, mcp, project, reading, session, typing};

/// The `type` of a bare program: Facade Framework runs it in a terminal and adds only the
/// environment every run gets (SET-6, START-1, START-24).
pub const PROGRAM_TYPE: &str = "custom";

/// The program's catalog, once `main` has installed it.
static INSTALLED: OnceLock<&'static Catalog> = OnceLock::new();

/// The version of the rule file format that this build reads. It goes up with each change to the
/// format that would make an earlier build refuse or misread a file (SET-19).
const FORMAT: u64 = 1;

/// An environment: each variable and its value.
pub type Env = BTreeMap<String, String>;

/// The one key of a CLI's JSON file that every version of the format has.
#[derive(Deserialize)]
struct FormatOf {
    #[serde(default, deserialize_with = "given")]
    format: Option<Value>,
}

/// One CLI's JSON file. Every section but `own` is written, an empty one as `{}`, in this order.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct CliFile {
    /// The format version, currently `1`. This build rejects any other version. Increment the
    /// version whenever a change would cause an earlier build to reject or misinterpret a rule
    /// file.
    #[serde(rename = "format")]
    _format: u64,
    /// Which CLI this is.
    catalog: CatalogRule,
    /// Which program the CLI is.
    program: ProgramRule,
    /// How the CLI starts.
    launch: launch::LaunchRule,
    /// What the runs in one project share.
    project: project::ProjectRule,
    /// What the CLI's MCP client does.
    mcp: mcp::McpRule,
    /// How the CLI's session is reported and resumed.
    session: session::SessionRule,
    /// How to type into the CLI.
    typing: typing::Typing,
    /// How the CLI's screen and reports are read.
    reading: reading::ReadingRule,
    /// Fields specific to this CLI. The `Driver` struct in
    /// `framework/crates/drivers/src/<cli>/mod.rs` defines and documents them. The driver rejects
    /// unknown fields and reports missing required fields.
    #[serde(default, deserialize_with = "given")]
    #[schemars(with = "Map<String, Value>")]
    own: Option<Box<RawValue>>,
}

/// The sections of a CLI's JSON file that every CLI has, read and checked.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Profile {
    /// Which CLI this is.
    pub catalog: CatalogRule,
    /// Which program the CLI is.
    pub program: ProgramRule,
    /// How the CLI starts.
    pub launch: launch::LaunchRule,
    /// What the runs in one project share.
    pub project: project::ProjectRule,
    /// What the CLI's MCP client does.
    pub mcp: mcp::McpRule,
    /// How the CLI's session is reported and resumed.
    pub session: session::SessionRule,
    /// How to type into the CLI.
    pub typing: typing::Typing,
    /// How the CLI's screen and reports are read.
    pub reading: reading::ReadingRule,
}

impl Profile {
    /// Reads the text of a CLI's JSON file and checks it, all but `own`, which comes as it is
    /// written.
    fn read(json: &str) -> Result<(Profile, Option<Box<RawValue>>), Wrong> {
        check_format(json)?;
        let file: CliFile = serde_json::from_str(json).map_err(unread(""))?;
        let profile = Profile {
            catalog: file.catalog,
            program: file.program,
            launch: file.launch,
            project: file.project,
            mcp: file.mcp,
            session: file.session,
            typing: file.typing,
            reading: file.reading,
        };
        profile.check()?;
        Ok((profile, file.own))
    }

    /// The environment variables the CLI reads or a run sets (`launch.env`).
    pub fn variables(&self) -> &EnvironmentRule {
        &self.launch.env
    }

    /// How the CLI reads its arguments (`launch.arguments`).
    pub fn arguments(&self) -> &ArgsGrammar {
        &self.launch.arguments
    }

    /// How the CLI accepts model and effort choices (`launch.choices`).
    pub fn choices(&self) -> &Choices {
        &self.launch.choices
    }

    fn check(&self) -> Result<(), Wrong> {
        self.catalog.check()?;
        self.program.check()?;
        self.launch.check()?;
        self.project.check()?;
        self.mcp.check()?;
        self.session.check()?;
        self.typing.check()?;
        self.reading.check()?;
        self.mcp.check_evidence(self.variables())
    }
}

/// Which CLI this is.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CatalogRule {
    /// The CLI's name: a lowercase letter, then lowercase letters, digits and hyphens. `custom` is
    /// no CLI's: it is the type of an entry in `facade.json` for a program without a rule.
    pub cli: String,
    /// The name people know the CLI by.
    pub(crate) display_name: String,
    /// The CLI's place in lists.
    pub(crate) order: u64,
    /// Whether only debug and measurement builds have the CLI.
    #[serde(default)]
    pub test_only: bool,
    /// Whether an entry in `facade.json` from before entries had types can name the CLI.
    #[serde(default)]
    pub(crate) legacy_entry: bool,
}

impl CatalogRule {
    fn check(&self) -> Result<(), Wrong> {
        let mut chars = self.cli.chars();
        let named = chars.next().is_some_and(|first| first.is_ascii_lowercase())
            && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
        if !named {
            let problem = format!(
                "catalog.cli {:?} must start with a lowercase ASCII letter and contain only \
                 lowercase ASCII letters, digits and hyphens",
                self.cli
            );
            return Err(Wrong::value("catalog.cli", problem));
        }
        if self.cli == PROGRAM_TYPE {
            let problem = format!(
                "catalog.cli cannot be {PROGRAM_TYPE:?}, the type of an entry for a program \
                 without a rule"
            );
            return Err(Wrong::value("catalog.cli", problem));
        }
        if self.display_name.is_empty() {
            return Err(Wrong::value(
                "catalog.display_name",
                "catalog.display_name is empty",
            ));
        }
        Ok(())
    }
}

/// Which program the CLI is.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProgramRule {
    /// The program's file name, found on the `PATH` the CLI starts with.
    pub name: String,
    /// Where else to look, relative to the person's home folder, in order.
    #[serde(default)]
    pub(crate) home_paths: Vec<String>,
}

impl ProgramRule {
    fn check(&self) -> Result<(), Wrong> {
        if !is_inside(&self.name) || self.name.contains('/') {
            let problem = format!(
                "program.name {:?} must be a program file name without a path",
                self.name
            );
            return Err(Wrong::value("program.name", problem));
        }
        match self.home_paths.iter().position(|path| !is_inside(path)) {
            Some(index) => Err(Wrong::value(
                format!("program.home_paths[{index}]"),
                format!(
                    "program.home_paths contains {:?}. Use a relative path within the home folder",
                    self.home_paths[index]
                ),
            )),
            None => Ok(()),
        }
    }
}

/// What a CLI needs beyond the data that every CLI has. Every method but
/// [`Launch::prepare`](launch::Launch::prepare) has a default, so a driver writes only what its CLI
/// does in its own way. The driver is the `own` section of the CLI's JSON, so `self` holds the data
/// that only it reads, and a method that takes a [`Profile`] gets the CLI's other sections.
pub trait Driver:
    Program
    + launch::Launch
    + project::Project
    + session::Session
    + reading::Reading
    + Send
    + Sync
    + 'static
{
}

impl<T> Driver for T where
    T: Program
        + launch::Launch
        + project::Project
        + session::Session
        + reading::Reading
        + Send
        + Sync
        + 'static
{
}

/// What a CLI's driver knows of its program.
pub trait Program {
    /// The native command that the launcher script `file` runs, where the CLI can start without
    /// the script.
    fn native_command(&self, _file: &Path, _env: &Env, _cwd: &Path) -> Option<Vec<String>> {
        None
    }

    /// The command that tells the version, where a launch of `command` with `args` needs to know it.
    /// `command` starts the program itself, never a wrapper ([`direct_command`]). An error refuses the
    /// launch.
    fn version_probe(
        &self,
        _profile: &Profile,
        _command: &[String],
        _args: &[String],
    ) -> Result<Option<Vec<String>>, String> {
        Ok(None)
    }

    /// Checks what the command of `version_probe` wrote. An error refuses the launch.
    fn check_version(&self, _output: &str) -> Result<(), String> {
        Ok(())
    }
}

/// The catalog of built-in CLIs. It reads and validates each embedded rule once, on first use. A
/// lookup by name loads only the requested rule. An invalid rule prevents the catalog from loading
/// that CLI but leaves other CLIs available.
pub struct Catalog {
    registrations: &'static [Registration],
    /// Each registration's CLI, in the same order.
    read: OnceLock<Box<[ReadOnce]>>,
    all: OnceLock<All>,
}

type ReadOnce = OnceLock<Result<&'static Cli, CatalogError>>;

/// The CLIs and validation errors collected from all registrations.
struct All {
    /// The CLIs, in display order.
    clis: Box<[&'static Cli]>,
    broken: Box<[CatalogError]>,
}

/// The program's catalog, as [`Catalog::installed`] gives it.
pub fn catalog() -> &'static Catalog {
    Catalog::installed()
}

/// The CLI with this rule name in the program's catalog. None for a program without a rule, and for
/// a rule this build does not have. A rule that cannot be read counts as none here too, which only
/// a broken build has.
pub fn cli(rule: Option<&str>) -> Option<&'static Cli> {
    catalog().get(rule?).ok().flatten()
}

impl Catalog {
    /// Creates a catalog that loads each registration on first use.
    pub const fn new(registrations: &'static [Registration]) -> Self {
        Self {
            registrations,
            read: OnceLock::new(),
            all: OnceLock::new(),
        }
    }

    /// Makes this the program's catalog. The first one installed stays.
    pub fn install(&'static self) {
        INSTALLED.get_or_init(|| self);
    }

    /// The program's catalog.
    ///
    /// # Panics
    ///
    /// Where the program has not installed one, which `main` does before anything else.
    pub fn installed() -> &'static Catalog {
        INSTALLED.get().expect("main installs the catalog")
    }

    /// The CLI with exactly this name. Any other word, a path included, names none. A registered
    /// name fails while its JSON cannot be read, so it never runs as a program without its rule.
    pub fn get(&self, cli: &str) -> Result<Option<&'static Cli>, CatalogError> {
        let at = self.registrations.iter().position(|known| known.cli == cli);
        at.map(|at| self.read(at)).transpose()
    }

    /// Returns the CLIs with valid rules in display order, with test CLIs last. See
    /// [`Self::broken`] for the errors that excluded other CLIs.
    pub fn clis(&self) -> &[&'static Cli] {
        &self.all().clis
    }

    /// Returns one error for each CLI whose rule failed validation.
    pub fn broken(&self) -> &[CatalogError] {
        &self.all().broken
    }

    fn all(&self) -> &All {
        self.all.get_or_init(|| {
            let (mut clis, mut broken) = (Vec::new(), Vec::new());
            for at in 0..self.registrations.len() {
                match self.read(at) {
                    Ok(cli) => clis.push(cli),
                    Err(error) => broken.push(error),
                }
            }
            clis.sort_by_key(|cli| (cli.profile.catalog.test_only, cli.order()));
            All {
                clis: clis.into(),
                broken: broken.into(),
            }
        })
    }

    /// SET-6. The names of the CLIs that every build has, in display order.
    pub fn shipping(&self) -> impl Iterator<Item = &str> {
        (self.clis().iter())
            .filter(|cli| !cli.profile.catalog.test_only)
            .map(|cli| cli.name())
    }

    /// Every CLI's driver.
    pub(crate) fn drivers(&self) -> impl Iterator<Item = &dyn Driver> {
        self.clis().iter().map(|cli| cli.driver())
    }

    /// The CLI of the registration at `at`. It lives as long as the program.
    fn read(&self, at: usize) -> Result<&'static Cli, CatalogError> {
        let read = self.read.get_or_init(|| {
            let cells = self.registrations.iter().map(|_| OnceLock::new());
            cells.collect()
        });
        let cli = read[at].get_or_init(|| {
            let cli = self.registrations[at].read()?;
            Ok(Box::leak(Box::new(cli)))
        });
        cli.clone()
    }
}

/// One built-in CLI. Its driver stays in this crate, whose functions take a `Cli`.
pub struct Cli {
    profile: Profile,
    driver: Box<dyn Driver>,
}

impl Cli {
    /// The CLI identifier used in settings.
    pub fn name(&self) -> &str {
        &self.profile.catalog.cli
    }

    /// The product name shown in CLI lists.
    pub fn display_name(&self) -> &str {
        &self.profile.catalog.display_name
    }

    /// The CLI's position in display order.
    pub fn order(&self) -> u64 {
        self.profile.catalog.order
    }

    /// Whether an entry in `facade.json` from before entries had types can name the CLI.
    pub fn legacy_entry(&self) -> bool {
        self.profile.catalog.legacy_entry
    }

    /// The CLI's data. A driver gets it as an argument: outside the kernel, only tests read it
    /// here.
    pub fn profile(&self) -> &Profile {
        &self.profile
    }

    pub(crate) fn driver(&self) -> &dyn Driver {
        &*self.driver
    }
}

impl fmt::Debug for Cli {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.debug_tuple("Cli").field(&self.name()).finish()
    }
}

/// One CLI as the drivers crate registers it: its name, its JSON and the type of its driver.
#[derive(Clone, Copy)]
pub struct Registration {
    cli: &'static str,
    json: &'static str,
    driver: ReadDriver,
}

/// Reads a driver from the `own` section, None where the JSON has none.
type ReadDriver = fn(Option<&RawValue>) -> Result<Box<dyn Driver>, Wrong>;

impl Registration {
    /// `D` is read from the JSON's `own` section, or from an empty one where the JSON has none, so
    /// its fields are that section's. A driver without data is a struct without fields.
    pub const fn new<D: Driver + DeserializeOwned>(cli: &'static str, json: &'static str) -> Self {
        Self {
            cli,
            json,
            driver: driver_of::<D>,
        }
    }

    /// The same driver, for JSON that a test has edited, under the name `cli`.
    pub const fn with(self, cli: &'static str, json: &'static str) -> Self {
        Self { cli, json, ..self }
    }

    /// The CLI's name.
    pub const fn cli(&self) -> &'static str {
        self.cli
    }

    /// Reads and checks the CLI's JSON. What CLIs may not share is checked as the drivers crate is
    /// built.
    fn read(&self) -> Result<Cli, CatalogError> {
        let fail = |wrong: Wrong| CatalogError {
            cli: self.cli.into(),
            problem: wrong.said(&format!("{}.json", self.cli), self.json),
        };
        let (profile, own) = Profile::read(self.json).map_err(fail)?;
        if profile.catalog.cli != self.cli {
            let problem = format!(
                "catalog.cli is {:?} but must match the file name without the .json extension \
                 ({:?})",
                profile.catalog.cli, self.cli
            );
            return Err(fail(Wrong::value("catalog.cli", problem)));
        }
        let driver = (self.driver)(own.as_deref()).map_err(fail)?;
        Ok(Cli { profile, driver })
    }
}

/// Identifies a CLI whose built-in rule failed validation and explains why.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CatalogError {
    /// The identifier of the CLI whose rule failed validation.
    pub cli: String,
    /// The first problem found in that rule, after the file's name and the problem's line, column
    /// and key (SET-9).
    pub problem: String,
}

/// Formats the error as a clause that can appear verbatim in a message to the person.
impl fmt::Display for CatalogError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self { cli, problem } = self;
        write!(f, "the built-in rule for {cli} is invalid: {problem}")
    }
}

impl std::error::Error for CatalogError {}

/// The command that starts `file` without passing its arguments through cmd.exe: on Windows, what
/// the driver of `cli` finds in a `.cmd` file ([`Program::native_command`]), and otherwise what
/// any program starts with.
pub fn direct_command(cli: Option<&Cli>, file: &Path, env: &Env, cwd: &Path) -> Vec<String> {
    cli.filter(|_| SYSTEM == System::Windows && is_cmd_file(file))
        .and_then(|cli| cli.driver().native_command(file, env, cwd))
        .unwrap_or_else(|| programs::direct_command(file, env, cwd))
}

/// See [`Program::version_probe`]. The caller runs the command.
pub(crate) fn version_probe(
    cli: &Cli,
    command: &[String],
    args: &[String],
) -> Result<Option<Vec<String>>, String> {
    cli.driver().version_probe(cli.profile(), command, args)
}

/// See [`Program::check_version`].
pub(crate) fn check_version(cli: &Cli, output: &str) -> Result<(), String> {
    cli.driver().check_version(output)
}

/// Text used as it is: no NUL, and nothing to fill in.
pub(crate) fn is_literal(text: &str) -> bool {
    !text.contains('\0') && !text.contains("${")
}

/// Checks that the path stays within its starting folder on every platform. Rejects backslashes and
/// drive prefixes even on Unix.
fn is_inside(path: &str) -> bool {
    !path.is_empty()
        && !path.contains(['\0', '\\', ':'])
        && Path::new(path)
            .components()
            .all(|part| matches!(part, Component::Normal(_)))
}

/// 32 hex digits in groups of 8, 4, 4, 4 and 12, joined by hyphens.
pub(crate) fn is_uuid(text: &str) -> bool {
    text.len() == 36
        && text.bytes().enumerate().all(|(at, b)| match at {
            8 | 13 | 18 | 23 => b == b'-',
            _ => b.is_ascii_hexdigit(),
        })
}

/// Reads an optional field that is there. Its value cannot be `null`: a field without a value is
/// left out.
pub(crate) fn given<'de, T: Deserialize<'de>, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<T>, D::Error> {
    T::deserialize(deserializer).map(Some)
}

/// Reads the driver from the text of the JSON's `own` section, not from a parsed value, so that a
/// field written twice is refused.
fn driver_of<D: Driver + DeserializeOwned>(
    own: Option<&RawValue>,
) -> Result<Box<dyn Driver>, Wrong> {
    let text = own.map(RawValue::get);
    if let Some(text) = text {
        // A type also reads its fields from a list, and one without fields from an empty one.
        let Some(fields) = text.strip_prefix('{') else {
            return Err(Wrong::value("own", "own must be an object"));
        };
        if fields.trim_start() == "}" {
            return Err(Wrong::value(
                "own",
                "own cannot be empty. Omit it if the driver has no fields",
            ));
        }
    }
    let driver: D = serde_json::from_str(text.unwrap_or("{}")).map_err(unread("own"))?;
    Ok(Box::new(driver))
}

/// SET-19. Checks the version of the format before anything else is read, so that a file in another
/// version is refused for its version alone.
fn check_format(json: &str) -> Result<(), Wrong> {
    let file: FormatOf = serde_json::from_str(json).map_err(unread(""))?;
    let problem = match file.format {
        Some(version) if version == FORMAT => return Ok(()),
        Some(Value::Number(version)) => {
            format!("format {version} is not supported. This build requires format {FORMAT}")
        }
        Some(_) => "format must be a whole number".into(),
        None => format!("format is missing. This build requires format {FORMAT}"),
    };
    Err(Wrong::value("format", problem))
}

/// An error in the JSON of `section`, empty for the whole file.
fn unread(section: &'static str) -> impl Fn(serde_json::Error) -> Wrong {
    move |error| Wrong::Json { section, error }
}

/// Whether `file` is a `.cmd` file, by its name.
fn is_cmd_file(file: &Path) -> bool {
    file.extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("cmd"))
}

#[cfg(test)]
pub(crate) mod tests {
    use std::fmt::Write as _;

    use serde_json::json;

    use super::*;
    use crate::rules::entries;
    use crate::rules::mcp::truncation_marks;

    /// Implements [`Launch`](crate::rules::launch::Launch) for a test's driver that adds nothing to a
    /// launch.
    macro_rules! plain_launch {
        ($driver:ty) => {
            impl crate::rules::launch::Launch for $driver {
                fn prepare(
                    &self,
                    _: &crate::rules::launch::Run,
                    _: &mut crate::rules::launch::LaunchPlan,
                ) -> Result<(), facade_base::model::error::ErrorBody> {
                    Ok(())
                }
            }
        };
    }

    pub(crate) use plain_launch;

    /// A driver with nothing of its own.
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    pub(crate) struct Plain {}

    impl Program for Plain {}

    plain_launch!(Plain);

    impl project::Project for Plain {}

    impl session::Session for Plain {}

    impl reading::Reading for Plain {}

    /// The least JSON a CLI can have, with `more` merged into it.
    pub(crate) fn profile_json(cli: &str, more: &Value) -> Value {
        let mut profile = json!({
            "format": FORMAT,
            "catalog": { "cli": cli, "display_name": cli, "order": 1 },
            "program": { "name": cli },
            "launch": { "arguments": { "reserved": [] } },
            "project": {},
            "mcp": {},
            "session": { "capture": "none" },
            "typing": {},
            "reading": {},
        });
        merge(&mut profile, more);
        profile
    }

    fn merge(into: &mut Value, more: &Value) {
        match (into, more) {
            (Value::Object(into), Value::Object(more)) => {
                for (key, value) in more {
                    merge(into.entry(key).or_insert(Value::Null), value);
                }
            }
            (into, more) => *into = more.clone(),
        }
    }

    /// A catalog of CLIs, each its name and what its JSON has beyond the least.
    pub(crate) fn catalog(clis: &[(&'static str, Value)]) -> Catalog {
        let registrations: Vec<_> = clis
            .iter()
            .map(|(cli, more)| {
                let json = profile_json(cli, more).to_string().leak();
                Registration::new::<Plain>(cli, json)
            })
            .collect();
        Catalog::new(registrations.leak())
    }

    fn read(json: &str) -> Result<Profile, String> {
        let read = Profile::read(json).map(|(profile, _)| profile);
        read.map_err(|wrong| wrong.said("sample.json", json))
    }

    fn parse(more: Value) -> Result<Profile, String> {
        read(&profile_json("sample", &more).to_string())
    }

    fn problem(clis: &[(&'static str, Value)]) -> String {
        catalog(clis).broken()[0].problem.clone()
    }

    #[test]
    fn a_profile_with_only_the_required_fields_has_every_default() {
        let profile = parse(json!({})).unwrap();
        assert!(profile.arguments().equals_value);
        assert_eq!(profile.typing, typing::Typing::default());
        assert_eq!(profile.reading, reading::ReadingRule::default());
        let mut written = json!({ "format": FORMAT });
        merge(&mut written, &serde_json::to_value(&profile).unwrap());
        assert_eq!(read(&written.to_string()).unwrap(), profile);
    }

    #[test]
    fn every_section_is_required_and_neither_null_nor_an_unknown_field_is_read() {
        let whole = profile_json("sample", &json!({}));
        for section in whole.as_object().unwrap().keys().skip(1) {
            let mut without = whole.clone();
            without.as_object_mut().unwrap().remove(section);
            let error = read(&without.to_string()).unwrap_err();
            assert!(
                error.contains(&format!("missing field `{section}`")),
                "{error}"
            );
        }
        for more in [
            json!({ "program": { "home_paths": null } }),
            json!({ "session": { "resume": null } }),
            json!({ "reading": { "composer": null } }),
            json!({ "launch": { "yolo": { "work": { "settings": null } } } }),
            json!({ "typing": { "odd": 1 } }),
            json!({ "reading": { "composer": { "framed": true, "mechanism": "x" } } }),
        ] {
            assert!(parse(more.clone()).is_err(), "{more}");
        }
    }

    #[test]
    fn each_section_refuses_what_it_could_not_use() {
        let variables =
            |variables: Value| json!({ "launch": { "env": { "variables": variables } } });
        let name = |name: &str| json!({ "program": { "name": name } });
        for (more, problem) in [
            (name("bin/sample"), "file name"),
            (name("/bin/sample"), "file name"),
            (name(r"bin\sample.exe"), "file name"),
            (name(r"C:\bin\sample.exe"), "file name"),
            (name("C:sample.exe"), "file name"),
            (name(".."), "file name"),
            (
                json!({ "program": { "home_paths": ["C:/bin/sample.exe"] } }),
                "within the home folder",
            ),
            (
                json!({ "program": { "home_paths": ["../sample"] } }),
                "within the home folder",
            ),
            (
                json!({ "launch": { "args": ["${folder}"] } }),
                "literal text",
            ),
            (
                json!({ "launch": { "yolo": { "work": { "args": ["${session_id}"] } } } }),
                "use only ${folder} or ${folder_toml}",
            ),
            (
                json!({ "launch": { "choices": { "model": ["--model"] } } }),
                "exactly one placeholder",
            ),
            (
                json!({ "launch": { "choices": { "model": ["${value}"] } } }),
                "spelling",
            ),
            (
                variables(json!([{ "name": "A" }])),
                "needs a role, a value or a note",
            ),
            (
                variables(json!([{ "name": "A", "set": "1" }, { "name": "A", "set": "2" }])),
                "listed twice",
            ),
            (
                variables(json!([{ "name": "A", "roles": ["run", "run"] }])),
                "the same role more than once",
            ),
            (
                variables(json!([{ "name": "A", "roles": ["relay_session"] }])),
                "needs the session role when it has the relay_session role",
            ),
            (
                json!({ "mcp": { "evidence": "metadata_uuid" } }),
                "session_meta_key",
            ),
            (
                json!({ "mcp": { "evidence": "environment_uuid" } }),
                "relay_session",
            ),
            (
                json!({ "session": { "resume": ["${session_id}"] } }),
                "needs a captured session",
            ),
            (
                json!({ "session": { "capture": "launch" } }),
                "needs session.new",
            ),
            (
                json!({ "session": {
                    "capture": "launch", "id": [{ "prefixed_word": "w_" }],
                    "new": ["-s", "${session_id}"], "resume": ["--resume", "${session_id}"]
                } }),
                "the ID Facade Framework picks is a UUID",
            ),
            (
                json!({ "session": { "capture": "session_start" } }),
                "needs session.resume",
            ),
            (
                json!({ "session": { "capture": "session_start", "resume": ["resume"] } }),
                "exactly one placeholder",
            ),
            (
                json!({ "session": { "capture": "session_start", "resume": ["${session_id}\0"] } }),
                "session.resume contains a NUL character",
            ),
            (
                json!({ "launch": { "choices": { "model": ["${value}\0"] } } }),
                "launch.choices.model contains a NUL character",
            ),
            (
                json!({ "session": { "prompt": { "options": ["prompt"] } } }),
                "Include the leading dash",
            ),
            (
                json!({ "typing": { "windows": { "per_char_ms": 1 } } }),
                "require console mode",
            ),
            (
                json!({ "reading": { "startup": { "tools": {
                    "text": "", "typed": "x", "ready": "x", "opened": "x", "close": "esc",
                } } } }),
                "an empty key or empty text",
            ),
            (
                json!({ "reading": { "startup": { "trust": {
                    "shown": "x", "answer": "x", "selected": "x", "confirm": "enter",
                } } } }),
                "missing field `keys`",
            ),
            (
                json!({ "reading": { "composer": { "starting": "(" } } }),
                "not a valid regular expression",
            ),
            (
                json!({ "reading": { "glyph": { "working": ["*"], "resting": "-", "frame_ms": 0 } } }),
                "positive frame_ms",
            ),
            (
                json!({ "reading": { "dialogs": { "menus": [{ "selected": "x", "wait_kind": "unknown" }] } } }),
                "unknown variant",
            ),
        ] {
            let error = parse(more.clone()).expect_err(&more.to_string());
            assert!(error.contains(problem), "{more}: {error}");
        }
    }

    #[test]
    fn a_catalog_lists_its_clis_by_order_with_the_test_clis_last() {
        let catalog = catalog(&[
            (
                "fixture",
                json!({ "catalog": { "order": 1, "test_only": true } }),
            ),
            ("late", json!({ "catalog": { "order": 30 } })),
            (
                "early",
                json!({ "catalog": { "order": 20, "legacy_entry": true } }),
            ),
        ]);
        let names: Vec<_> = catalog.clis().iter().map(|cli| cli.name()).collect();
        assert_eq!(names, ["early", "late", "fixture"]);
        assert_eq!(catalog.broken(), []);
        assert_eq!(catalog.shipping().collect::<Vec<_>>(), ["early", "late"]);
        assert!(catalog.get("early").unwrap().unwrap().legacy_entry());
        for word in ["Early", "/bin/early", ""] {
            assert!(catalog.get(word).unwrap().is_none(), "{word}");
        }
    }

    #[test]
    fn a_name_whose_json_cannot_be_read_fails_and_the_other_names_stay() {
        let broken = catalog(&[
            ("one", json!({})),
            ("two", json!({ "typing": { "odd": 1 } })),
        ]);
        let error = broken.get("two").unwrap_err();
        assert_eq!(error.cli, "two");
        assert!(error.problem.contains("unknown field `odd`"), "{error}");
        assert_eq!(broken.get("one").unwrap().unwrap().name(), "one");
        assert!(broken.get("three").unwrap().is_none());
    }

    /// SET-9. The built-in entry and any added entry of the same type report the same rule error.
    /// Other CLIs remain available, and the list of truncation marks excludes the invalid rule.
    #[test]
    fn set_9_a_rule_that_cannot_be_read_takes_out_its_own_cli_alone() {
        let catalog: &'static Catalog = Box::leak(Box::new(catalog(&[
            ("one", json!({ "mcp": { "truncation_mark": "[cut]" } })),
            ("two", json!({ "typing": { "odd": 1 } })),
        ])));
        let settings = r#"{"clis": {"two": {"model": "m"}, "mine": {"type": "two"}}}"#;
        let settings = facade_base::settings::parse(settings, "facade.json").unwrap();
        let entries = entries::read(catalog, &settings);
        let listed: Vec<_> = entries
            .iter()
            .map(|entry| (entry.name.as_str(), entry.built_in, entry.cli().is_some()))
            .collect();
        assert_eq!(
            listed,
            [
                ("one", true, true),
                ("two", true, false),
                ("mine", false, false)
            ]
        );
        assert_eq!(entries[0].problems, [""; 0]);
        let problem = "the built-in rule for two is invalid: two.json:1:193: typing.odd: unknown \
                       field `odd`";
        for (entry, place) in [(&entries[1], ""), (&entries[2], "facade.json:1:51: ")] {
            let [said] = &entry.problems[..] else {
                panic!("{:?}", entry.problems)
            };
            assert!(said.starts_with(&format!("{place}{problem}")), "{said}");
        }
        assert_eq!(truncation_marks(catalog).collect::<Vec<_>>(), ["[cut]"]);
    }

    #[test]
    fn a_cli_is_read_alone_until_every_cli_is_asked_for() {
        let good = profile_json("one", &json!({})).to_string().leak();
        let clis = vec![
            Registration::new::<Plain>("one", good),
            Registration::new::<Plain>("two", "{"),
        ];
        let catalog = Catalog::new(clis.leak());
        let one = catalog.get("one").unwrap().unwrap();
        assert!(std::ptr::eq(one, catalog.get("one").unwrap().unwrap()));
        assert_eq!(catalog.get("two").unwrap_err().cli, "two");
        assert!(catalog.get("three").unwrap().is_none());
        assert!(std::ptr::eq(one, catalog.clis()[0]));
        assert_eq!(catalog.broken(), [catalog.get("two").unwrap_err()]);
    }

    #[test]
    fn a_registration_matches_its_json() {
        let named = json!({ "catalog": { "cli": "other" } });
        assert!(problem(&[("one", named)]).contains("must match the file name"));
    }

    #[test]
    fn a_driver_is_the_own_section_of_its_json() {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Marked {
            mark: String,
        }
        impl Program for Marked {
            fn check_version(&self, output: &str) -> Result<(), String> {
                Err(format!("{}{output}", self.mark))
            }
        }
        plain_launch!(Marked);
        impl project::Project for Marked {}
        impl session::Session for Marked {}
        impl reading::Reading for Marked {}

        fn read<D: Driver + DeserializeOwned>(more: Value) -> Result<String, String> {
            let json = profile_json("one", &more).to_string().leak();
            let catalog = Catalog::new(vec![Registration::new::<D>("one", json)].leak());
            let cli = catalog.get("one").map_err(|error| error.problem)?.unwrap();
            Ok(cli.driver().check_version("1").unwrap_err())
        }
        assert_eq!(
            read::<Marked>(json!({ "own": { "mark": ">" } })).unwrap(),
            ">1"
        );
        for (more, problem) in [
            (json!({}), ": own: missing field `mark`"),
            (json!({ "own": { "mark": 1 } }), ": own.mark: invalid type"),
            (
                json!({ "own": { "mark": ">", "odd": 1 } }),
                ": own.odd: unknown field `odd`",
            ),
        ] {
            let error = read::<Marked>(more).unwrap_err();
            assert!(error.contains(problem), "{error}");
        }
        for own in [json!(null), json!([]), json!([">"]), json!("mark")] {
            let error = read::<Marked>(json!({ "own": own })).unwrap_err();
            assert!(error.ends_with(": own must be an object"), "{error}");
        }
        let error = problem(&[("one", json!({ "own": {} }))]);
        assert!(error.contains(": own cannot be empty"), "{error}");
        // The text of the file, as a JSON value holds each field once.
        let once = profile_json("one", &json!({ "own": { "mark": ">" } })).to_string();
        let twice = once.replace(r#""mark":">""#, r#""mark":">","mark":"<""#);
        let registered = Registration::new::<Marked>("one", twice.leak());
        let catalog = Catalog::new(vec![registered].leak());
        let error = &catalog.broken()[0].problem;
        assert!(
            error.contains(": own.mark: duplicate field `mark`"),
            "{error}"
        );
        let error = problem(&[("one", json!({ "own": { "odd": 1 } }))]);
        assert!(error.contains(": own.odd: unknown field `odd`"), "{error}");
    }

    /// SET-19. The version is checked before anything else, so a file in another version is refused
    /// for its version alone.
    #[test]
    fn set_19_a_rule_file_in_another_format_is_refused_for_its_version() {
        for (format, problem) in [
            (
                "\"format\": 2,",
                "2:2: format 2 is not supported. This build requires format 1",
            ),
            (
                "\"format\": 1.5,",
                "2:2: format 1.5 is not supported. This build requires format 1",
            ),
            ("\"format\": \"1\",", "2:2: format must be a whole number"),
            ("\"format\": null,", "2:2: format must be a whole number"),
            ("", "1:1: format is missing. This build requires format 1"),
        ] {
            let json = format!("{{\n\t{format}\n\t\"new_section\": {{}}\n}}");
            assert_eq!(read(&json).unwrap_err(), format!("sample.json:{problem}"));
        }
        let twice = r#"{ "format": 1, "format": 1 }"#;
        let error = read(twice).unwrap_err();
        assert_eq!(error, "sample.json:1:3: format: duplicate field `format`");
    }

    /// SET-9. An error in a rule file names the file, the whole path of the key, and its line and
    /// column.
    #[test]
    fn set_9_an_error_in_a_rule_file_names_its_key_and_place() {
        let pretty = |more: Value| format!("{:#}", profile_json("sample", &more));
        let variables = json!([{ "name": "A", "set": "1" }, { "name": "", "set": "2" }]);
        for (more, at, key, problem) in [
            (
                json!({ "launch": { "args": ["-a", 1] } }),
                "1",
                "launch.args[1]: ",
                "invalid type: integer `1`, expected a string",
            ),
            (
                json!({ "launch": { "args": [["-a"]] } }),
                "[",
                "launch.args[0]: ",
                "invalid type: sequence, expected a string",
            ),
            (
                json!({ "session": { "resume": "--resume" } }),
                "\"resume\"",
                "session.resume: ",
                "invalid type: string \"--resume\", expected a sequence",
            ),
            (
                // The JSON reader places what a type refuses in an object's last field at the object.
                json!({ "reading": { "composer": { "starting": "(" } } }),
                "\"composer\"",
                "reading.composer: ",
                "",
            ),
            (
                json!({ "launch": { "env": { "variables": variables } } }),
                "{",
                "",
                "launch.env.variables: \"\" is not a valid variable name",
            ),
            (
                json!({ "session": { "capture": "session_start" } }),
                "\"capture\"",
                "",
                "a CLI whose session is captured needs session.resume",
            ),
        ] {
            let json = pretty(more);
            let error = read(&json).unwrap_err();
            let mut parts = error.splitn(4, ':');
            assert_eq!(parts.next(), Some("sample.json"), "{error}");
            let mut number = || parts.next().unwrap().parse::<usize>().unwrap();
            let (line, column) = (number(), number());
            let place = &json.lines().nth(line - 1).unwrap()[column - 1..];
            assert!(place.starts_with(at), "{error}: {place}");
            let said = parts.next().unwrap();
            assert!(said.starts_with(&format!(" {key}{problem}")), "{error}");
        }
        // Text that is not JSON is wrong where the reader stopped.
        let error = read("{\n\t\"format\": 1,\n\t\"catalog\": { \"cli\": ? }\n}").unwrap_err();
        assert_eq!(error, "sample.json:3:22: catalog.cli: expected value");
    }

    const SCHEMA: &str = "framework/crates/kernel/schema.json";

    const PAGE: &str = "docs/framework/spec/interfaces/cli-rule-format.md";

    #[test]
    fn the_schema_and_its_page_match_the_rust_types() {
        let mut schema = schemars::schema_for!(CliFile).to_value();
        if let Some(definitions) = schema.get_mut("$defs").and_then(Value::as_object_mut) {
            definitions.sort_keys();
        }
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .ancestors()
            .nth(3)
            .unwrap();
        for (name, expected) in [(SCHEMA, format!("{schema:#}\n")), (PAGE, page(&schema))] {
            if std::env::var_os("FACADE_REGENERATE").is_some() {
                std::fs::write(root.join(name), &expected).unwrap();
            }
            let kept = std::fs::read_to_string(root.join(name)).unwrap_or_default();
            assert!(
                kept.replace("\r\n", "\n") == expected,
                "{name} differs from the Rust types. Run \
                 FACADE_REGENERATE=1 cargo test -p facade-kernel --lib the_schema"
            );
        }
    }

    /// The page: a table of each section's fields, then one of the words each field takes.
    fn page(schema: &Value) -> String {
        let mut tables = Tables {
            definitions: schema["$defs"].as_object().unwrap(),
            rows: String::new(),
            words: Vec::new(),
        };
        let mut page = String::from(
            "<!-- Generated by framework/crates/kernel/src/rules/catalog.rs. Do not edit. -->\n\n\
             # CLI rule format\n\n\
             Each built-in CLI has one JSON rule file, \
             `framework/crates/drivers/src/<cli>/<cli>.json`. Start with `format`, then list the \
             eight required sections in the order shown below. Write an empty required section as \
             `{}`. Include the final section, `own`, only if the driver needs additional data. \
             Omit fields whose values match their defaults. Unknown fields and `null` values are \
             errors. The JSON Schema is in `framework/crates/kernel/schema.json`.\n",
        );
        for (section, value) in schema["properties"].as_object().unwrap() {
            tables.fields(section, value);
            let (meaning, rows) = (tables.text(value), std::mem::take(&mut tables.rows));
            write!(page, "\n## `{section}`\n\n{meaning}\n").unwrap();
            // The fields of `own` are each driver's.
            if !rows.is_empty() {
                write!(
                    page,
                    "\n| Field | Type | Default | Meaning |\n| --- | --- | --- | --- |\n{rows}"
                )
                .unwrap();
            }
        }
        page.push_str("\n## Words\n");
        for name in &tables.words {
            let definition = &tables.definitions[name];
            let meaning = tables.text(definition);
            write!(
                page,
                "\n### {name}\n\n{meaning}\n\n| Word | Meaning |\n| --- | --- |\n"
            )
            .unwrap();
            for choice in definition["oneOf"].as_array().unwrap() {
                let word = match (&choice["const"], choice["properties"].as_object()) {
                    (Value::String(word), _) => format!("`{word}`"),
                    (_, Some(fields)) => format!("`{{\"{}\": …}}`", fields.keys().next().unwrap()),
                    _ => panic!("{name} has a choice this page cannot show: {choice}"),
                };
                writeln!(page, "| {word} | {} |", tables.text(choice)).unwrap();
            }
        }
        page
    }

    struct Tables<'a> {
        definitions: &'a Map<String, Value>,
        /// The rows of the section being written.
        rows: String,
        /// The types, by name, whose values are words.
        words: Vec<String>,
    }

    impl Tables<'_> {
        /// Adds a row for each field under `path`, each with its whole path.
        fn fields(&mut self, path: &str, schema: &Value) {
            let object = self.resolved(schema).clone();
            let Some(fields) = object["properties"].as_object() else {
                return;
            };
            for (field, value) in fields {
                let path = format!("{path}.{field}");
                let required = object["required"]
                    .as_array()
                    .is_some_and(|names| names.iter().any(|name| name == field));
                let default = match &value["default"] {
                    _ if required => "required".to_owned(),
                    Value::Null => "none".to_owned(),
                    Value::Object(_) => "`{}`".to_owned(),
                    default => format!("`{default}`"),
                };
                let (kind, meaning) = (self.kind(value), self.text(value));
                writeln!(self.rows, "| `{path}` | {kind} | {default} | {meaning} |").unwrap();
                // A list's words have their own table.
                match value["items"].as_object() {
                    Some(_) if self.is_words(&value["items"]) => {}
                    Some(_) => self.fields(&format!("{path}[]"), &value["items"]),
                    None => self.fields(&path, value),
                }
            }
        }

        /// The definition a schema names, or the schema itself.
        fn resolved<'s>(&'s self, schema: &'s Value) -> &'s Value {
            match name(schema) {
                Some(name) => &self.definitions[name],
                None => schema,
            }
        }

        fn is_words(&self, schema: &Value) -> bool {
            self.resolved(schema)["oneOf"].is_array()
        }

        fn kind(&mut self, schema: &Value) -> String {
            if self.is_words(schema) {
                let name = name(schema).expect("words have a type of their own");
                if !self.words.iter().any(|known| known == name) {
                    self.words.push(name.to_owned());
                }
                return format!("[{name}](#{})", name.to_ascii_lowercase());
            }
            let definition = self.resolved(schema).clone();
            match (definition["type"].as_str(), definition["format"].as_str()) {
                (Some("array"), _) => {
                    let item = self.kind(&definition["items"]);
                    // A link keeps the name of its type.
                    let plural = if item.starts_with('[') { "" } else { "s" };
                    format!("list of {item}{plural}")
                }
                (Some("string"), Some("regex")) => "regular expression".into(),
                (Some("integer"), _) => "whole number".into(),
                (Some(kind), _) => kind.into(),
                (None, _) => panic!("the page cannot show the type of {schema}"),
            }
        }

        /// What the Rust documentation says of a field, on one line.
        fn text(&self, schema: &Value) -> String {
            let own = schema["description"].as_str();
            let text = own.or_else(|| self.resolved(schema)["description"].as_str());
            let text = text.unwrap_or_else(|| panic!("{schema} has no description"));
            text.replace('\n', " ").replace('|', "\\|")
        }
    }

    fn name(schema: &Value) -> Option<&str> {
        schema["$ref"].as_str()?.strip_prefix("#/$defs/")
    }
}
