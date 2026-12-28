# Kernel

## Guide

How Facade Framework runs a coding CLI. The kernel defines the interface that each CLI's `Driver` implements. It also
provides shared algorithms and manages running agents. The shared algorithms find the program, compose its command and
environment, wire its tools, read its sessions, encode typed input and read its screen. The running agents are its
module [`runtime`](kernel-runs.md#runtime), the one interface through which the daemon runs a CLI. It has two private
parts with a page each: [runs](kernel-runs.md) starts and stops a CLI through the keeper, and [agent](kernel-agent.md)
holds its terminal and screen, types into it and says what it is doing. The kernel knows no CLI by name; the
[drivers](drivers.md) crate supplies the drivers, and `facade` installs their catalog when it starts. Crate
`facade-kernel`, folder `framework/crates/kernel/`. It is a library that the daemon and `facade` use.

```mermaid
flowchart LR
    R["drivers: one driver per built-in CLI"] --> CAT["catalog: Catalog, Cli"]
    I["facade: installs the catalog"] --> CAT
    CAT --> L["entries, launch, arguments, project, mcp, session, history, environment, config"]
    CAT --> RD["reading, input_box, typing"]
    L --> D["daemon: entries, command line, saved sessions"]
    L --> H["facade hook"]
    L --> RU["runs: keeper_link, preparation"]
    RD --> A["agent: screen, state, typist"]
    D <-->|Runtime, Agent, Events, Ledger| RT["runtime"]
    RT --> RU & A
```

### What it owns

- The kernel's [driver interface](../../../framework/crates/kernel/src/interface/catalog.rs) combines five traits in
  `catalog::Driver`. Each CLI's [private `Driver` struct](drivers.md#a-clis-driver) implements `Program`, `Launch`,
  `Project`, `Session` and `Reading`. Every method has a default implementation. `Registration::rule_only` registers a
  CLI that uses all the defaults.
- `CliFile` represents the entire JSON file. `Profile` contains the eight required sections (`catalog`, `program`,
  `launch`, `project`, `mcp`, `session`, `typing` and `reading`). The optional ninth section, `own`, holds data
  that only the driver's code reads. The schema test generates `crates/kernel/schema.json` from `CliFile` and the
  [CLI rule format](../spec/interfaces/cli-rule-format.md) from that schema.
- The rule file format version (`FORMAT` in `catalog.rs`). Increment `FORMAT` and update `format` in every
  rule file whenever a change would cause an earlier build to reject or misinterpret a file. This includes
  adding, removing or redefining a key (SET-19).
- The private `rule_text` module, which locates keys in a rule file. The kernel uses it to report the file
  name, line, column and full path to the key. If the JSON reader identifies only the containing object, the
  error gives the path to that object (SET-9).
- The catalog: `Catalog`, which reads and checks every registered CLI once, when it is first needed, and `Cli`, which
  answers for one CLI.
- The [child modules](#children) handle the `clis` table in `facade.json`, program discovery, launches, shared project
  entries, MCP connections, sessions and hooks, screen frames and their interpretation, and typing.
- The format of a run's session file ([sessions](#sessions)).
- The running agents: the keeper connection and each run's files ([runs](kernel-runs.md)), and each agent's terminal,
  screen and state ([agent](kernel-agent.md)). The daemon keeps their records, accepted stops and messages
  ([daemon](daemon.md#the-listed-record)).

The daemon and `facade` ask the kernel's functions about a CLI and never read its JSON themselves (ARCH-6).

### Boundaries

It never does these:

- Names a CLI, or holds an option that a CLI's file holds (ARCH-6, ENG-5).
- Touches the daemon's database, or decides who may reach an agent, what a message says or whom a notice goes to.
  `runtime` reports what has to be saved and holds an ended run until the daemon has saved its exit.
- Outside `runtime`: starts a program, holds runtime state, or writes a file other than a run's session file.
  The other modules build configuration in memory, and `runs` writes it.
- Outside `runtime::agent`, reads a screen itself: `agent` takes a
  [Frame](../../../framework/crates/kernel/src/interface/reading.rs) of it, and every reader of that frame is given the same one.

### Who it talks to

| Who | What it asks the kernel | Where |
| --- | --- | --- |
| `facade` | Installs the drivers crate's catalog when it starts; `facade hook` reads and answers a CLI's hooks | [sessions](#sessions), [wiring](#wiring) |
| The daemon | To start, stop and watch agents, type into them and deliver messages | [runtime](kernel-runs.md#runtime) |
| The daemon | The catalog's `Cli` for each agent: a start's or resume's command line, the `clis` entries and saved sessions | [Interface](#interface) |
| The keeper | To start, stop and hand over CLIs, over Keeper API v1 | [runs](kernel-runs.md#keeper_link) |
| The drivers crate | Each CLI's `Driver` implements five kernel traits. A `Registration` associates the CLI's name and rule file with its `Driver` type. A CLI without Rust code uses the default implementations instead. | [drivers](drivers.md#a-clis-driver) |
| Scenario tests | The shared names and tools, such as `session::run_folder`, `session::SESSION_FILE` and `reading::read_wait` | [sessions](#sessions) |

#### Depends on

- `facade-base`: `system`, `programs`, `files` and `paths` of the platform, `settings` for reading `facade.json`, the
  model's errors, `key_input` and `terminal` for typing, `start` for a launch's context, and `base64` for encoded
  PowerShell hooks.
- `facade-screen`: the screen a [Frame](../../../framework/crates/kernel/src/interface/reading.rs) is taken from.
- anyhow, memchr, regex, rusqlite, schemars, serde, serde_json, sha2, tokio, toml, toml_edit and unicode-width.
- The [drivers](drivers.md) crate, only in its tests of running agents (`tests/runtime.rs`).

### Children

The kernel defines `catalog` and each module in layers 1 to 6 in a separate file at
`framework/crates/kernel/src/interface/<child>.rs`. Other crates access their public items through
`facade_kernel::interface::<child>::<name>`. The `framework/crates/kernel/src/runtime/` folder contains separate folders
for `agent` and `runs`. Both modules are private to `runtime`. A module in a numbered layer may depend on `catalog` and
on modules in lower-numbered layers. For each module in a numbered layer, **Uses** lists its direct dependencies in
production code, excluding `catalog`.

| Layer | Child | Responsibility | Uses | Page |
| --- | --- | --- | --- | --- |
| Shared | `catalog` | Defines `Cli`, `Profile` and `Driver`, loads registered CLIs and handles launcher scripts and version checks | Rule types and driver traits only | [Interface](#interface), [drivers](drivers.md#a-clis-driver) |
| 1 | `config` | Locates and reads CLI configuration files, merges settings and quotes shell arguments | — | [wiring](#wiring) |
| 1 | `environment` | Filters inherited variables, sets up the run's environment and restores values for child runs | — | [sessions](#sessions), [wiring](#wiring) |
| 1 | `reading` | Captures screen frames and interprets the CLI's screen and reports to determine its state and detect waits | — | [dialogs](#dialogs), [state](#state) |
| 1 | `typing` | Encodes keys, pastes and parts of messages as terminal input | — | [Interface](#interface) |
| 2 | `history` | Defines `SavedSession` and provides shared functions for reading session files, transcripts and SQLite indexes | `config` | [sessions](#sessions) |
| 2 | `input_box` | Locates the input box where text appeared and reads its contents in later frames | `reading` | [input_box](#input_box) |
| 3 | `session` | Interprets session reports, maintains the run's session file and looks up saved sessions | `history` | [sessions](#sessions) |
| 4 | `arguments` | Parses CLI arguments and handles model and effort options | `config`, `session` | [command_line](#command_line) |
| 4 | `hooks` | Builds hook commands for a CLI, interprets hook input and prepares hook output | `config`, `environment`, `session` | [sessions](#sessions), [wiring](#wiring) |
| 4 | `mcp` | Builds MCP server entries and helps the daemon match relays to managed runs | `config`, `environment` | [wiring](#wiring) |
| 5 | `entries` | Reads the `clis` table in `facade.json` and resolves the program, arguments and environment for a launch | `arguments`, `session` | [command_line](#command_line) |
| 5 | `project` | Defines how to add, recognize and remove shared project entries, including entries from earlier versions | `config`, `environment`, `hooks`, `mcp` | [wiring](#wiring) |
| 6 | `launch` | Builds the command line, environment changes, files and notes for a start or resume | `arguments`, `config`, `environment`, `hooks`, `mcp`, `project`, `session` | [command_line](#command_line), [wiring](#wiring) |
| 7 | `runtime::runs` | Prepares a run's files, starts and stops it through the keeper and follows its session | `entries`, `environment`, `hooks`, `launch`, `mcp`, `project`, `session` | [runs](kernel-runs.md) |
| 8 | `runtime::agent` | Holds a running agent's terminal, screen and state, and types into it | `input_box`, `reading`, `runs`, `typing` | [agent](kernel-agent.md) |
| 9 | `runtime` | Joins the two parts, follows each run to its end and is what the daemon uses of them. Both `agent` and `runs` use the runtime's `RunId` and event stream. `agent` also uses the runtime's `Ledger` | `agent`, `history`, `launch`, `runs` | [runtime](kernel-runs.md#runtime) |

Each `Cli` pairs a validated `Profile` with the CLI's `Driver`. Two rules govern how the modules share these
definitions.

- `catalog` uses only rule types and driver traits from the other modules. It parses the CLI's JSON file, calls the
  validation methods on the rule types and builds the `Driver` from the optional `own` section. When a check spans
  sections, the module that needs the extra data performs the check. For example, `catalog` passes `launch.env` to
  `McpRule::check_evidence`, which checks for a variable with the `relay_session` role when the MCP rule requires one.
- Each module in a numbered layer may read only the parts of `Profile` that it owns or that its dependencies own.
  The shared `catalog` module owns both `catalog` and `program`. Three parts of the `launch` section belong to other
  modules. The `environment` module owns `launch.env`, and `arguments` owns `launch.arguments` and `launch.choices`.
  Callers read these fields through `Profile::variables`, `Profile::arguments` and `Profile::choices`, respectively.
  Only these methods and the checks in `LaunchRule` access the fields directly.

The table omits calls through `Cli::driver`. Two methods come from a later layer. `environment` calls
`Launch::leave_run` and `Launch::owns_wiring_value` even though `launch` is in layer 6. Only the driver knows which
changes it made to the CLI's environment and how to undo them for a child run.

### How it works

Each built-in CLI has a driver consisting of its rule file and any code needed to implement behavior the file cannot
describe. The drivers crate registers each CLI's name and rule file in the catalog. If the CLI has Rust code, it also
registers the CLI's `Driver` type.

The kernel parses the rule file as a `CliFile` and validates the eight required sections as a `Profile`. It builds
an instance of `Driver` from the optional `own` section, using an empty object if the section is absent. Each CLI's
`Driver` struct defines and stores those fields. The kernel needs no knowledge of the individual fields.

At startup, `facade` installs the catalog before doing any other work. The daemon and `facade hook` retrieve it with
`Catalog::installed()` and pass the resulting `Cli` to kernel functions. The kernel handles shared behavior and
delegates CLI-specific operations to methods on `Driver`.

## Reference

### Interface

- [`Catalog`, `Cli`, `Registration` and `CatalogError`](../../../framework/crates/kernel/src/interface/catalog.rs):
  `Catalog::install` makes a catalog the program's, and `Catalog::installed()` gives it back. `cli_if_valid(rule)` finds
  one CLI in it: none for an unknown name or an invalid rule. `get(name)` returns `Ok(None)` for an unknown name and an
  error for a registered CLI with an invalid rule. `clis()` returns the CLIs with valid rules in display order.
  `shipping()` returns their names, excluding test CLIs. `broken()` identifies each CLI
  with an invalid rule and explains why validation failed.
- [`Driver`, `Profile` and `Env`](../../../framework/crates/kernel/src/interface/catalog.rs),
  [`Frame`](../../../framework/crates/kernel/src/interface/reading.rs), and `Pattern`, `PatternSet` and `CapturePattern`, the
  regular expressions of a CLI's data.
- `Catalog::shipping()` lists the built-in IDs in display order, excluding test rules. Settings use these IDs for icons.
  Test fixtures use them to disable all shipping CLIs or substitute test programs.
- Methods on `Cli` answer questions about one CLI. Methods on `Catalog` query the catalog as a whole. Each child module
  defines the methods for its area of responsibility. For these methods and the functions the modules provide to the
  daemon, `runtime` and `facade`, see [command_line](#command_line), [dialogs](#dialogs), [input_box](#input_box),
  [state](#state), [sessions](#sessions) and [wiring](#wiring). The calls of each are:

**daemon**

- `arguments::check_managed_options` rejects arguments supplied at startup or replayed on resume if they include an
  option listed in `launch.arguments.standalone`. `Cli::replayable` returns the arguments to replay on resume,
  omitting the CLI's session selection and the initial prompt (START-64). `arguments::replay_choices` supplies
  arguments for the saved model and effort unless the replayed arguments already specify them (SET-12).
- `entries` reads `clis` in `facade.json`. `entries::select` checks the exact entry key.
  A `program`/`command` conflict names the entry's `program` field and asks to remove `command`,
  keeping `program`. Its existing source location precedes the field path when available.
  `Entry::resolve_program` uses its effective environment and working folder.
  `Entry::resolve_program_from_login_shell` takes what the login shell reads when that
  environment came from it, so a program not on its PATH says so and then that hint. Either one
  names the missing program in the error's `program_not_on_path`. `Entry::launch_options`
  returns the literal arguments to save and replay, with their model and effort when known. Those
  values are separate from what a run adds for YOLO, session reporting and MCP.
  `Entry::choice_refusal` names every unsupported choice in MCP or command-line wording.
- `Catalog::project_host(guest)` and `Cli::guest_warning(project, home)`: the managed CLI whose project relay can join
  as a Guest beside its run (Oh My Pi), and the warning the daemon logs for such a Guest.
- `Cli::instructs_by_hook()` identifies the CLIs whose managed runs get their instructions from a hook, extension or
  CLI-specific instructions file.

**runtime**

- `environment::build` prepares the run's environment from the variables it inherits at startup. `environment::apply`
  sets the run's own variables and records what changed. `environment::entry_changes` records which variables the CLI
  entry's `env` field set or removed. Before a new launch reuses that environment, `environment::restore_from`,
  `environment::remove_run_environment` and `environment::take_back_entry` undo those changes (SET-10, START-57).
  `environment::clean_inherited` drops an enclosing agent's identity and launch settings before another process starts.
- `launch::plan(run, installed) -> Result<CommandLine, ErrorBody>` builds the command line and prepares the environment
  changes and file contents for a start or resume. A request to resume a session fails if the CLI does not support
  resuming sessions. The driver configures the run through `Launch::prepare`. The kernel calls `installed` to check for
  `facade-mcp` only if the launch would provide tools. The result includes any shared project entries in `entries`.
  `GivenTools` records whether the run gets Facade Framework's tools and, if configuration fails, why. When
  `uses_run_credential` is true, `runtime` gives the daemon a digest of the run credential to save. The `notes` field
  describes the options, environment changes and configuration for the run. `runtime` adds its own file and environment
  changes and records confirmed startup answers. The Shell can display these notes without exposing credentials.
  `runtime` passes the resolved command to `launch::check` before writing the launch files or asking the keeper to start
  the program. On Windows, this calls the driver's `check_windows_command` method. On Unix, it returns success without
  calling the driver (ARCH-6, START-21, START-30).
- `catalog::direct_command(cli: Option<&Cli>, program, env, cwd) -> Vec<String>`: what starts `program`,
  the file a start's command resolved to. On Windows, Pi's and Muse Code's installers' wrappers
  start the CLI's own program; everything else is as base's `programs::direct_command` has it.
- `project::recover(cli, run, program, facade) -> RecoveredProject` identifies the shared entries a running agent uses
  after a daemon restart. It also reports whether the run still uses shared project files installed by an earlier
  version.
- `typing` and `reading`, which say what a rule file has for typing into the CLI and reading its screen:
  - `typing::console(cli, windows) -> Option<ConsoleTyping>`, for the typist: on Windows, for a CLI that reads
    console input records, the wait before submission for each UTF-16 code unit typed, whether
    characters above U+FFFF go as key-down records and the key a line break goes as.
  - `typing::key_records(cli, windows) -> Option<ConsoleTyping>`, for the typist: on Windows, for a CLI whose
    `typing.windows.mode` is `key_records`, the whole paste as key-down records, with no wait for each
    character; keys go as before (MSG-33).
  - `typing::drops_final_breaks(cli, windows) -> bool` tells the typist whether to remove all trailing whitespace from a
    message if that whitespace includes a line break. It returns `true` only on Windows and only if the CLI's rule
    enables `typing.windows.drop_final_breaks` (MSG-33).
  - `reading::narrow_selector(cli) -> bool`, for the agents' screens: whether the CLI, on Windows, draws an emoji with
    U+FE0F one column wide, as its `reading.windows` says (TERM-45).
  - `reading::glyph(cli)`, for the viewers' titles, and `reading::startup(cli)`, for readiness: the trust question and the panel of MCP
    servers, each as what the screen shows and what is typed.

**facade** (`facade hook …` and the environment the Shell sends with a start request)

- The `hooks` module interprets hook input and formats hook output for each CLI. `HookRules::session_start`,
  `HookRules::session_prompt` and `HookRules::title` each return a `SessionChange`. `hooks::save_session` applies that
  change to the run's session file. `Cli::run_start_output` and `Cli::approval_output` format what the hook prints.
- `Cli::needs_hook_process`, `Cli::is_hook_process`, `HookRules::background_job_variables`, `session::run_folder`,
  `session::SESSION_FILE`, `launch::INSTRUCTIONS_FILE` and `environment::RUN_FOLDER`.
- The Shell uses `environment::leave_runs` to prepare the environment it sends to the daemon with a start request.
- `environment::leave_runs(catalog, env)`: puts back the configuration folder that a Devin run an earlier build started
  replaced, in the environment a child launch from that run uses; runs now leave it as it is. It also removes a Copilot
  run's instructions directory for Shell child launches.

### Invariants

- No CLI name appears in the kernel's production code, nor any long option that a rule file's `launch` or `session`
  holds, nor `facade_drivers`; the [boundary test](../../../framework/crates/drivers/tests/boundary.rs) checks
  it (ARCH-6, ENG-5).
- The kernel checks a CLI's JSON file as it reads it. It rejects unknown fields and `null` values. It also rejects
  an `own` section that is empty, repeats a field or does not match the CLI's `Driver` struct. A CLI's file is read
  when the CLI is first asked for: `Catalog::get` reads only that file. `Catalog::clis` reads all the files and skips
  any CLI whose rule is invalid. Only a faulty build can contain such a rule. Each entry that uses it reports the
  problem (SET-9). A session hook that names a CLI consults only that CLI's rule file. For compatibility with older
  commands that omit the CLI name, the hook consults all built-in rule files to detect background jobs and sessions
  that belong to other runs. If any of those rules is invalid, the hook cannot verify ownership and does not save the
  session ID. The `instructions` and `approve` hooks each read one rule. The `build.rs` script in `drivers` checks that
  `program.name` and `catalog.order` are each unique.
- `schema.json` and the CLI rule format page match the Rust types: [`-p facade-kernel --lib
  the_schema`](../../../framework/crates/kernel/src/interface/catalog.rs) compares them.
- An error that answers a person's or an agent's request is an `ErrorBody`, which has the code and the words they get.
  Any other reason in words is a `String`, and its caller puts it in a launch note, a log or an `ErrorBody`.
- No `cfg` by system. What differs by system is data, chosen by `facade_base::system::SYSTEM` at run time.
- Every reader of a frame, of the message box, a wait, the CLI's state or a person's line, is given the same one, so no
  two of them can see different screens (MSG-29, MSG-30, MSG-60).

### command_line

The kernel's `arguments`, `entries` and `launch` modules handle the parts of a CLI's command line that come from its
rule and the person's settings. These include YOLO options, model and effort choices, and arguments from the `clis`
table in `facade.json`. For details on how a resume selects a session, see [sessions](#sessions).

- **Owns:** the rule file's `launch.yolo` and `launch.choices` (the kernel's `YoloRule` and `Choices`).
  `facade_base::settings` parses `facade.json`. The `entries` module converts the `clis` table into `Entry` values.
  It never writes to the file.
- **Keeps:**
  - YOLO enables `work` controls. `startup` controls require YOLO and an unattended launch.
    A rule can specify `off_args` to select its normal approval mode explicitly.
    Rule options interpolate `${folder}` and `${folder_toml}`. For
    `${folder_toml}`, the kernel uses the resolved folder path when available. On Windows, it lowercases
    ASCII letters only when `launch.windows.folder_case` is `ascii_lower`, as it is for Codex.
  - Kiro's trust-all-tools question can be recognized by its consent text when the title has
    scrolled out of view. The one-time acceptance must show as selected before confirmation.
    A terminal too narrow for the title or the consent text wraps them, as Kiro 3.8.2 does 40
    columns wide, so the first line of each counts cut after any of its words, from `running` in
    the title and from `confirm` in the consent text on (START-13).
  - Claude Code wraps its folder trust question the same way, as 2.1.339 does 40 columns wide, so
    the first line of "Quick safety check: Is this a project you created" counts cut after any of
    its words from `Is` on (START-13).
  - The rule's updater controls apply to unattended launches in either YOLO mode. They apply to MCP
    `start_agent`, Shell `start -d` and Shell `resume -d`. Muse Code sets
    `MUSE_LAUNCHER_INSTALL=0` together with `MUSE_NO_AUTO_UPDATE=1` for these launches.
    Reusing a run's environment restores the inputs its launch controls replaced, before the destination's
    entry settings apply. Later changes in the invoking shell take precedence.
  - `${env:NAME}` in an entry is read through `env_var`.
  - Each choice in `choices` holds exactly one `${value}`, `${value_toml}` or `${value_json}`.
    When the person's own words already pick a model or an effort, the entry's choice is not
    added.
  - Each `clis` entry is read on its own and takes nothing from another. A mistake makes only
    that entry unavailable, and its problem names the setting path and the value received. It
    shows a string only for a setting whose values are a fixed list, such as `type` or `icon`;
    any other string, which can be a key, shows as "a string".
  - A built-in keeps its `type`. Added entries have names distinct from the built-in IDs and display
    names, ignoring case. An existing entry with a newly added provider's name keeps its explicitly
    selected earlier type, including `custom`.
- **Never does:** touch Facade Framework's tools or session reports (wiring's job), read the screen, or
  write any file.
- **Interface:**
  - Within the kernel: `LaunchRule::check` validates the launch arguments and calls `Choices::check` and
    `RunOptions::check`. The latter checks the arguments in `launch.yolo.work` and `launch.yolo.startup`.
    `launch.rs` applies them with `RunOptions::args(folder, case)` and `RunOptions::settings(folder)`.
  - The daemon uses the `entries` module in `command_line.rs`, `resume.rs`, `records.rs` and `store/mod.rs` to read
    the CLI entries in `facade.json`.
    - `entries::read(catalog: &'static Catalog, settings: &Settings) -> Vec<Entry>` returns built-ins with valid rules
      in display order, followed by built-ins with invalid rules and then added CLIs in file order.
    - `entries::find(entries, name) -> Option<&Entry>` looks for an entry whose key matches `name` exactly.
    - `entries::select(entries, name, folder, env) -> Result<&Entry, ErrorBody>` selects the entry for a start request.
      It returns an error if the entry is unknown, invalid or disabled.

    The daemon reads the fields of an `Entry`, such as `name`, `enabled`, `program`, `args`, `env` and `problems`, and
    calls these methods:
    - `cli()`, which returns the built-in CLI for this entry, or `None` for a custom program;
    - `display_name()`;
    - `takes("model" | "effort")`;
    - `choice_refusal(model, effort, wording)`;
    - `launch_options(model, effort, args)`;
    - `environment(env)`, which fills each `${env:NAME}` from the start's environment;
    - `problems_with(env)`;
    - `resolve_program(folder, env)` and `resolve_program_from_login_shell(folder, env, login_shell)`.

    Before every start and resume, `runtime` finds the entry's program with the last two methods and checks the
    CLI's version with `launch_version_probe(command, launch_args)` and `check_launch_version(output)` (START-68).

    For a custom program, the `type` field has the value `"custom"`, defined by `catalog::PROGRAM_TYPE`.
  - To `runtime/agent/readiness.rs`: the `TrustQuestion`, through `reading::startup`. It is the screen question that a
    CLI with no other way to trust the folder shows, and Facade Framework answers it.

### dialogs

- `reading.dialogs` in each rule file lists the CLI's own dialog controls and notices.
  Each case-insensitive expression matches a whole visible row after trimming spaces.
- The kernel's [`read_wait`](../../../framework/crates/kernel/src/interface/reading.rs) reads every row of the screen. A specific wait takes precedence: its `sign_in` and `menus`,
  then a screen that its state reading reads as `Blocked` ([state](#state)), whether or not the CLI sends
  reports (MSG-30).
  A `sign_in` notice counts anywhere on the screen when no message input is visible. When the input
  is visible, the notice counts only next to it (MSG-59).
  Check `controls` and `notices` in the last six nonblank rows.
  Adjacent rows can form a single instruction, except across a visible input cursor.
  `Page::matched` joins rows when text wraps at word boundaries. The reader uses it to match sign-in and
  approval cues when determining the CLI's state and to check patterns in `menus`.
  Check `lists` on every row. Search results can push a list's keyboard instructions far up the screen. In a narrow
  terminal, the status line for a running shell command can also appear above the last six nonblank rows.
  If a list's keyboard instructions wrap across rows, they count only if they end in one of the last six nonblank rows.
  A program without a rule shows no wait. A verbatim copy in the transcript can also stop a send.
  The match holds delivery and can set the failure reason (MSG-30, MSG-59). It can also show
  Waiting for you (MSG-48) and pause the startup deadline (START-45). Native wait kinds take
  precedence. The patterns cannot choose a response or authorize a write.
- The recordings in `framework/crates/drivers/tests/cases/<cli>/dialogs/` include both dialogs and ordinary screens.
  See [Adding a CLI](../../../CONTRIBUTING.md#adding-a-cli).

### input_box

The [input box reader](../../../framework/crates/kernel/src/interface/input_box.rs) finds the message input by what the
message symbol showed of it when it first appeared, and reads what the input holds (MSG-29, MSG-33, MSG-35). It reads
screens only. The typist supplies the frames and decides what to write.

- `new_symbol` compares the frame just before a write with a later frame and returns the row and cell index of the new
  symbol, or `None` if it finds none. It skips rows whose text appeared anywhere in the earlier frame because output can
  scroll. It prefers a symbol immediately before the visible cursor unless the visible cursor already followed a symbol
  at the same row and column. Otherwise, it scans from bottom to top and from right to left, skipping symbols that could
  be old. A symbol at the same position may be the old one unless the text to its right contained a letter or digit
  before and contains none now. This can happen when a symbol replaces a hint or the box moves to the row of an earlier
  message. At different positions, two symbols can match if the text to their right contains a letter or digit in each
  frame and passes the same comparison that `Shape::find` uses for rows.
- `Shape::learn` keeps three texts from the frame that shows the symbol: the row's text before the symbol (the left
  text) and the rows right above and right below it.
- `Shape::typed` can learn the shape of the input box from the person's first keystroke if the typist has not already
  saved it while delivering a message. It compares the frame before the keystroke with a later frame. If the cursor is
  visible in the later frame, the text on its row must have changed. If the cursor is hidden, exactly one row must have
  changed (MSG-61).
- `Shape::find` searches upward for a row that starts with the stored prefix and has a matching row above it. The
  nearest matching row below it marks the end of the box. This lower row must be no more than five rows above the last
  row with text. The box can contain a multiline draft and excludes the footer. To compare two rows, the reader removes
  whitespace. The rows match if twice the length of their longest common subsequence is at least half the sum of their
  lengths. When every row of the box starts with the same nonblank prefix, a blank line in the text can look like an
  edge. `Shape::find` checks the consecutive rows with that prefix. The first row must match the stored upper edge. The
  last row that matches the stored lower edge marks the bottom of the box. A box whose upper row has scrolled away is
  not found.
- `Shape::content` reads the box. It holds text when the terminal's cursor shows in it past the end of the left text,
  even after spaces only. Otherwise it is empty when it shows no text and holds what may be a hint when it does: with
  the cursor right after the left text, hidden, or elsewhere. With the cursor hidden, spaces typed in the box do not
  show.
- `Shape::landing` places a new symbol by the stored box: outside when the box is not found or the symbol's row is
  not one of its rows. It is in an empty box when it stands on the box's first row right after the left text, where
  the cursor of an empty box stands, and nothing after it in the box has a letter or digit; else beside text. Marks
  or spaces before the symbol are a draft.
- `text_on_other_rows` checks for draft text on other rows of the box. It takes the row and column where the next
  character would appear. It returns `false` unless the first visible character on that row is a box-drawing or block
  character to the left of the given column. It follows that border up and down through consecutive rows with the same
  first visible character in the same column. The first change in background color to the right of the border on the
  starting row sets the right edge for all these rows. This excludes text in a sidebar. The function returns `true` if
  it finds text above the starting row inside the box. Below the starting row, the last row without text marks the lower
  edge. Text between those rows also makes the function return `true`, unless the starting row contains text at or
  beyond the given column. A hint there can wrap onto a second row.
- `plain_landing` determines where the symbol landed when no box is stored or the stored box cannot be found. It returns
  `Landing::Text` if the symbol's row contains a letter or digit, if the cell immediately before the symbol exists and
  is not blank, or if `text_on_other_rows` finds text. It also returns `Landing::Text` if the text from the cursor to
  the end of its row before the write contained a letter or digit and now appears by itself on the row immediately below
  the symbol. This comparison ignores spaces and border characters. The symbol may have pushed the first word of a draft
  onto the next row. If none of these checks finds text, `plain_landing` compares rows as `Shape::find` does, even if
  output moved the box. In this comparison, `plain_landing` also ignores braille characters (U+2800 to U+28FF). A CLI
  can draw moving dots around an empty box and clear them on the first keystroke. The row immediately above the symbol
  must match the row immediately above the cursor before the write. The row immediately below the symbol must match one
  of the rows that `hint_rows` counted before the write or the first row after them. If the count is zero, only the row
  immediately below the cursor qualifies. If the caller cannot find a previously stored box, the row immediately below
  the symbol must also be no more than five rows above the last row with text. `plain_landing` returns `Landing::Empty`
  if these checks pass and `Landing::Outside` otherwise.
- `hint_rows` counts the rows below the cursor's row that may be part of a wrapped hint. It returns zero unless the
  cursor's row contains a letter or digit at or to the right of the cursor. Starting with the next row, it counts
  consecutive rows that contain text. A status line can look like part of the hint, so `plain_landing` allows a match on
  any of the counted rows. The typist skips all the counted rows when checking whether the box reads empty again after a
  draft disappears.
- `restored` tells that a symbol taken back is gone: no symbol shows that the earlier frame did not, and the symbol's
  row shows again what that row, or the cursor's row, showed before.
- `Shape::cleared` returns false if the box is missing or `Shape::content` returns `Content::Text`. Otherwise it returns
  true if the box text matches the value saved by `Shape::hint` before the first symbol. If there is no match, it
  returns true only if the box contains neither the symbol nor eight consecutive visible characters from the message
  (MSG-35).
- `Shape::holds_only` returns true only if the box shows the entire message and nothing else. It compares the visible
  characters in order, ignoring whitespace and the text and emoji variation selectors. It returns false if the CLI folds
  the message into a paste label or the box shows only part of the message (MSG-39).
- `Shape::card_read` reads the person's line for the agent card. It omits the box's edges and faint text. It also omits
  colored text unless the cursor is visible past the stored prefix. It can read the box even if its first row has
  scrolled off the screen (MSG-58, MSG-60).

A box's own edges are not its text: the left text on its first row, and on every row the spaces and the left text's
characters that are neither letters nor digits at either end, as a right border repeats the left one. Spaces, line
feeds and presentation selectors are not visible characters. The
[tests](../../../framework/crates/drivers/tests/input_box.rs) replay recorded boxes across wraps, folds and scrolling.

### state

Reads a CLI's screen, or its reports' words, for evidence of its state. The kernel's `Reading` holds the default,
which reads around a composer, and `framework/crates/drivers/src/<cli>/mod.rs` what a CLI does in its own way.

- **Owns:** the mechanisms, the patterns in `reading.composer`, and the examples in
  `framework/crates/drivers/tests/cases/<cli>/state/`.
  The readers locate the text they need independently of delivery.
- **Keeps:** each reading uses logical lines. A soft wrap joins rows and a line break separates them.
  The message input and startup text can be found on a line that began above the screen.
  Its working, sign-in and permission cues require whole lines.
- **Never does:** keep anything between readings, read the CLI's own reports, or write terminal input.
- **Interface:** in `facade_kernel::interface::reading`, each function takes the catalog's `Cli` and asks its driver.
  - `reads_frame(cli, source, base) -> bool`: whether the evidence so far calls for a screen reading. `base` is the state
    before a correction, so that a corrected screen is read again.
  - `read_frame(cli, frame) -> FrameReading`: its state is a `ScreenState`, which is `Working`, `Idle`,
    `Blocked(BlockKind)` or `Error(words)`, or None when the screen shows nothing recognized. `Replace` makes the screen
    the source of the state, and `Correct` covers the reported one, or takes that back with None. The agent's state
    calls it on each complete frame that `reads_frame` asks for, and never while the CLI is drawing a synchronized
    update.
  - `read_wait(cli, frame)` uses the private helper `read_block` to detect a blocked state even when native reports
    supply the current state (MSG-30).
  - `still_starting(cli, frame)` returns `true` if the frame shows that the CLI is still starting. This blocks
    message delivery regardless of the state the CLI reports (MSG-28). Pi's driver returns `true` while the
    screen shows that Pi is downloading fd or ripgrep, even if Pi reports Idle.
  - `rewrite_report(cli, state, words)`: the state a report means. A report that withdraws the state is not given to it.
  - `answer_rows(cli, frame)` and `answers_ask(cli)`: the three rows that show an answered question's input frame
    again, and whether the CLI reports such questions (MSG-48). Both functions delegate to the driver's implementation of `Reading`.
  - `reading.composer.framed` says how the message input is found, so a CLI's JSON holds the words its screen shows and no drawing of its input.
  - Each reading uses the patterns of its own layout:
    - The default (Devin, Grok Build, Kiro and Qoder), for a CLI with `reading.composer`, first finds the input's edge, for state only (MSG-48). `input_edge` finds it the same way for every CLI. With `framed`, as Devin and Grok Build have it, it is the lowest line that shows a frame's upper or lower edge and nothing else (`Page::frame_edge`), so Grok Build's margin of one or two columns, its rounded or square corners and Devin's title in the upper rule make no difference. Without it, as for Kiro and Qoder, it is the line with a prompt sign (`Page::prompt_sign`) that the cursor stands right of, on that line or on one that goes on from it. Both hide the cursor and keep it in their input. Kiro's rows of rules frame its notice that all tools are trusted, not its input. A `starting` line anywhere means that no input shows yet: Grok Build's shortcut to resume a session and its session spinner, Kiro's input while it initializes, Qoder's `Resuming session...`. Neither does one show over a dialog control. A working line on the edge or anywhere above it reads as `Working`: Kiro says in its empty input that it works, also once its answer has taken the place of its `Thinking...` line, and Grok Build 1.0.104 draws its `Help improve Grok` notice and the messages it has queued between the two, and otherwise the screen reads as `Idle`. Where no input shows, a sign-in or approval cue anywhere on the screen reads as `Blocked`. Native reports take precedence once received.
    - OpenCode's, over its input box: when a turn's model call failed, the error stands just over that turn's summary. It reads as `Error` with the CLI's words. A turn that produced words shows a rate in its summary, so it never reads as an error.
    - Codex's, around its input prompt: reads `Idle` when, over the prompt, a dim footer counts the commands still running in the background, drawn exactly as the CLI draws it or cut off at the screen's right edge, and over that stands the dim summary of a finished turn. The agent's state uses this to correct Codex's `working` report regardless of the installed version.
    - Claude Code's, in a report's words: a `working` report whose words match `own.report_background` reads as `idle`.
    - Muse Code's, around its input frame: `Working` while the working line stands over the frame, with at most a usage warning or queued input between them. Right under the working line, Muse Code can hang a detail row that starts with `└`: a hook that runs, a running command's hint, or the start of the command's output, with indented rows of output under it. The working line still counts over that row; a `└` row under any other line, such as a tool's result row, does not make that line count. Muse Code can also hang indented rows right under its working line with no `└` over them, as the line that sums up what it is thinking about; the working line counts over those too (MSG-48). Where the screen is narrower than the working line, Muse Code cuts it at the right edge; a line cut after its time still counts. Where a running command's line is wider than the screen even with its words shortened, Muse Code squeezes out the mark at its start; the line still counts while it starts with a word, ends with its time in parentheses and `esc to interrupt)`, and reaches the screen's right edge. An answer starts with the same mark drawn bold, and never counts. A usage warning wider than the screen counts with every row the CLI wrapped it onto: each line under it that starts with the word that did not fit on the line above. Queued input is never such a row. `Idle` under the CLI's header, a question it answered, the end of an earlier conversation, or the bottom border of a card it printed into the conversation, as `/usage` does over a live input box (MSG-48). The reader skips indented text and blank paragraph breaks when it looks for the answer marker. An answer taller than the screen leaves only its indented lines over the frame, its marker scrolled away; with no working line over the frame, that reads as `Idle`. Where no frame is drawn, `Blocked(Auth)` while all of its sign-in choices show, and `Blocked(Permission)` while its question about trusting the workspace shows. Part of a frame on the screen reads as None. Muse Code reports an answer that asks the person something as a question, although its turn has ended. With `answers_ask`, the actor can settle that report when a complete later frame redraws the ordinary composer.
  - Codex's `own.background_footer` stands for that footer with `${count}` for the count and `${s}` for a plural's ending: it must contain `${count}` exactly once, and no placeholder other than these two.

### sessions

Which session a run is in, how a CLI reports it to MCP, and which saved sessions can continue from
a folder. The kernel's `session.rs` manages the lookup. The drivers read
the native stores with shared helpers from the kernel's `history.rs`.

- **Owns:** the format of a run's session file, `<run folder>/session`. It holds a session ID and a newline. For a CLI that says where it saves the session, a second line follows with that file's absolute path and a newline. An empty file means no session is selected. A file over 4 KiB is unreadable. The `session` module also owns the `${session_id}` placeholder in `session.resume`. The `environment` module defines the roles that `launch.env` can assign to variables. The `session` role identifies variables that name the CLI's session or thread, such as `CLAUDE_CODE_SESSION_ID` and `CODEX_THREAD_ID`. The `run` role identifies variables that mark a run of the CLI, such as `PI_SESSION_FILE`.
- **Keeps:**
  - The `session.resume` template contains `${session_id}` exactly once and has no other placeholders.
  - History readers use the selected CLI's effective configuration, environment and arguments.
    Grok Build's reader takes its sessions from `GROK_HOME` or `~/.grok` in either of its two layouts:
    `agent-host/sessions/<id>/` with the folder in `meta.json`, or `sessions/<folder>/<id>/` with the
    folder percent-encoded in the name. A Grok Build session counts as saved once a prompt was sent in
    it.
    They return sessions saved in the requested folder and read the CLI's stores without
    writing the session data.
  - `SavedSession.title` uses the saved native name when available and falls back to the existing
    conversation preview. The Claude Code and Pi readers find names between the transcript's
    head and tail windows, so later output does not hide a saved rename.
    Muse Code looks up an individual session's first prompt in its transcript when the index has
    no displayable title for it. The saved-session catalog reads the index.
  - A session ID uses the CLI's native spelling. The CLI's `session.id` gives its forms, a UUID by default. `Cli::canonical_session_id(text)` reads an ID of that CLI's; `Catalog::canonical_session_id(text)` reads one whose CLI is not known, in any CLI's form. UUIDs are lowercase. OpenCode uses `ses_` followed by 1 to 64 ASCII letters or digits. Kiro V3 uses `sess_` followed by a lowercase UUID. Devin accepts a UUID or two lowercase ASCII words joined by one hyphen, such as `pickled-fighter`. The word pair, including the hyphen, can contain at most 64 characters.
  - If the run's `session` file points to a path that does not yet exist, the kernel treats the session as unsaved. No CLI can reopen an unsaved session. For Claude Code, Copilot and Qoder, `renews_unsaved_session` returns true, so the daemon resumes the agent in a new session (LIFE-24).
  - A write goes to a temporary file that only its owner can read (base's `files::private_options`). The kernel calls `files::sync_to_disk` once on the temporary file and then renames it over the session file. Readers see either the complete old report or the complete new one. The kernel does not sync the containing folder, so the session file may still contain the previous report after a system crash or power failure.
  - On Windows a session variable's name is compared without case.
  - The run's folder is never created, so a late hook from a removed run writes nothing.
  - Only the kernel's `environment` module decides which variables to exclude from the environment a new agent inherits. `environment::build` and `environment::clean_inherited` exclude Facade Framework's own variables, the terminal and editor variables listed in the module, and any variable with the `session` or `run` role in a CLI's rule file. `environment::remove_run_environment` removes what the run added to its environment.
- **Never does:** create or remove run folders, or decide when a session is resumed.
- **Interface:**
  - Within the kernel: `SessionRule::check` validates the resume template, and `launch` calls `session::resume_args(profile, session)` to fill in the session ID.
  - `facade hook` (`hooks.rs`):
    - `HookRules::session_start(input) -> SessionChange` reads a `SessionStart` hook's `session_id` and `transcript_path`. `HookRules::title(input)` returns the first session change a driver recognizes. Antigravity's driver accepts `conversation_id` or `conversationId` when `product` is `antigravity`. `SessionChange::Set` carries the reported session. `SessionChange::Clear` means no session is selected. `SessionChange::Ignore` leaves the file unchanged.
    - For Qoder runs started by earlier versions, `HookRules::session_prompt(input) -> SessionChange` asks the driver to extract the main conversation's session ID and transcript path from the prompt submission event (`HookEvent::Prompt`). It returns a session only if the driver supplies a transcript path and the ID matches one of the CLI's accepted formats.
    - `save_session(rules, run, change, env)` applies the change to the session file. It records a session only if `Session::owns_session` confirms that the session belongs to the run.
    - `run_folder(runs, agent)` finds the agent's single run folder. `SESSION_FILE` names the session file in the run folder.
    - `environment::own_session_variable(cli)` returns the name of the variable that holds the CLI's current session ID. `Cli::run_start_output` reads that ID and passes it to the driver in `RunStart`.
    - `rules.background_job_variables()` returns the names of variables that identify background jobs. Hooks that run in background jobs do not report sessions.
  - The daemon and `runtime`:
    - Run preparation finds the file with `run_folder` and `SESSION_FILE`, and writes the session a resume continues with `write_session_file(path, Some(&Reported::saved(id)))`. `WriteFailure::NotWritten` fails the start; `NotDurable` is logged.
    - `runtime` reads the file with `read_session_file(catalog, path) -> SessionFile`. The possible results are `Session(id)`, `NoSession`, `Missing` and `Unreadable(why)`.
    - The store retains a session only if `Catalog::canonical_session_id(text)` returns its ID unchanged.
    - the kernel's `Cli::saved_sessions(folder: &Path, environment: &Env, arguments: &[String])
      -> Result<Vec<SavedSession>, ErrorBody>` reads the selected CLI's history.
      Each result has a session ID, folder and optional title and activity time. The daemon checks
      which sessions are in use and projects the resume targets for all entry points.
    - the kernel's `Cli::saved_session(folder: &Path, environment: &Env, arguments: &[String],
      id: &str, report: Option<&Path>) -> Result<Option<SavedSession>, ErrorBody>`
      finds the full canonical ID in the same native history. `runtime` calls it on the machine that holds the record,
      with the launch context the daemon gives it and the run's session report file, if there is one. A matching report
      can locate the original Claude Code, Codex, Pi, Qoder or Oh My Pi transcript. The same native eligibility checks
      apply, and the supplied launch context is used when the report cannot locate a session.
    - Copilot uses `--config-dir`, `COPILOT_HOME` or the default `.copilot` directory in that
      order. The session directory and `workspace.yaml` must agree on the exact UUID, the
      workspace must match the launch folder, and the journal must show a persisted visible
      primary user message. The session-start hook supplies the live ID.
    - the kernel's `Cli::relay_session_matches(recorded, meta, relay_env, live)` checks whether the relay's session
      matches the run's. If the CLI requires no session evidence, the check passes. Otherwise, the evidence in the
      call's `_meta` field or the relay's environment must match the recorded session ID. If no ID is recorded, only an
      ID from the relay's environment that passes the `live` check can match. The daemon verifies which current run the
      operating system's relay process belongs to before relying on that comparison.
  - The test package uses `environment::own_session_variable(cli)` in `tests/tests/guests.rs`.

### wiring

The kernel and the CLI's driver use `launch`, `project` and `mcp` to configure tools and session reporting for a
run. The kernel also defines the formats of Facade Framework's hooks.

- **Owns** the managed server arguments, credential handling, shared file formats and the order in
  which the driver supplies tool configuration, session reporting and launch settings.
- **Keeps:**
  - `Relay::entry` puts `--run-credential` with the token for that run into the run's MCP server arguments. `runtime`
    supplies the token. The debug output of a `Run`, its `Relay`, a `LaunchPlan` and a `CommandLine` omits the token,
    the command, the environment and file contents.
  - Muse Code's session hook (`Run::start_hook`) supplies the managed instructions and reports the session. Pi receives
    the instructions through its run extension. Antigravity includes the contents of the plugin's `rules/AGENTS.md` in
    the model prompt. Copilot reads them from a file
    in the run's private folder (START-5). Other managed clients
    receive instructions from the MCP server. The Pi run extension registers its tools with
    deferred exposure. The person's Pi configuration governs exposure for their own entries.
  - Facade Framework reads and changes only entries it wrote. A server is Facade Framework's when its program is
    `facade-mcp`, whatever its arguments; a hook when its command is `facade hook …` for that CLI; a whole file when it
    starts with Facade Framework's marker line. An Antigravity workspace plugin Facade Framework 0.0.1 placed has a
    private ownership record, by which `runtime` still removes it.
  - If a server named `facade` runs a different program, the kernel leaves it in place and returns
    `GivenTools::NotGiven(reason)`. Codex checks its base configuration, the selected profile, and
    the `.codex/config.toml` of each folder from the Git checkout's root down to the launch
    folder when the project is trusted, in that configuration or by the run's own startup trust.
    The files of a project that is untrusted, or not yet trusted, are not read. Codex merges
    overrides field by field, and the diagnostic names the file that supplied the effective
    conflicting field.
    Antigravity calls the run's plugin's server `facade_facade`, so it
    can load both servers. Muse Code can use a configured relay from this installation and pass the
    CLI's session evidence. Trusted project `.mcp.json` files take precedence over user settings in
    `$XDG_CONFIG_HOME/muse/settings.json`. Without an absolute `XDG_CONFIG_HOME`, the fallback is
    `~/.config/muse/settings.json` on Unix and `%USERPROFILE%\.config\muse\settings.json` on Windows.
    If a project server specifies both stdio and HTTP transports, Muse Code can open the
    workspace with MCP disabled. Facade Framework starts it without its own MCP override
    and reports the file that caused the conflict.
    If a user entry points to another installation, Facade Framework adds its managed relay under an available
    name and uses full registered Facade Framework tool names to approve its tools and reject calls to the
    foreign Facade Framework tools. Muse keeps its own approval flow for other tools.
    The session instructions identify the foreign server and give the model the exact managed tool
    names. The launch notes name the managed server and the user settings path. Pi prefers its
    `mcp.json` entries over extensions of the same name.
    When a hand-configured Facade Framework entry uses that name, the run's extension registers its
    managed server under a different name and gives the model the managed tool names. The
    hand-configured Pi relay joins as a Guest.
  - Oh My Pi can expose a project's `facade` server alongside the run's `facade-managed:facade`
    server. The project reply diagnostic uses the path of a matching Facade entry in the current
    project's `.omp/mcp.json`, `.omp/.mcp.json`, `.cursor/mcp.json`, `mcp.json`, `.mcp.json` or
    `.codex/config.toml`, and names the managed command. An entry without `FACADE_HOME` counts,
    because it uses the run's home. Oh My Pi reads that Codex file from the folder it starts in,
    which in the home folder is the person's own Codex configuration. Where the file names an
    enabled `facade` server that runs `facade-mcp`, the run's settings overlay sets
    `disabledExtensions` to `["mcp:facade"]`, so Oh My Pi does not start that relay, which has no
    run credential and would join as a Guest. Oh My Pi does not merge this list: the run's
    replaces a `disabledExtensions` list in the person's own settings, as the launch notes say.
  - OpenCode gives the managed run's `facade` server priority through `OPENCODE_CONFIG_CONTENT`.
    Its tool allowance follows the user's rules in the run's inline configuration, in `permissions`
    when that configuration uses OpenCode's native list or `permission` for the legacy map.
  - OpenCode's `OPENCODE_CLI_CONFIG_CONTENT` for a managed run sets `tabs.enabled` to `false` so the
    terminal shows the run's own session. It also sets `tabs.mode` to `off` if the inline settings,
    `cli.json`, or the `tui.json` used in its absence has a `tabs.mode` key. The overlay keeps the
    person's other inline settings and takes plugins in order from the inline settings, `cli.json`,
    or `tui.json`, then appends the run's session plugin. The CLI's child processes inherit this
    overlay with the environment. Facade Framework removes the run's session plugin when it uses that
    environment to start another agent.
  - Each Antigravity run reads its plugin, `facade`, from a private workspace root in the run's folder
    that `--add-dir` names, and uses the `facade_facade` MCP server: Antigravity reads MCP servers only
    from plugins and its global configuration, and names a plugin's server after the plugin. Facade
    Framework writes nothing in the workspace. Where the workspace has a `facade` plugin, such as one
    Facade Framework 0.0.1 placed or the Facade Extension's, the run's plugin is `facaderun`, with the
    `facaderun_facade` server and the run's `facade_facade` permission rules applied to it, and that
    root also holds a discovery manifest that excludes the workspace's.
  - Two kinds of server entry hold no run's identity, Antigravity's plugin and the project entry of
    Devin, Grok Build and Kiro. Their launcher and its credential follow SEC-21, SEC-42 and SEC-43 in
    [security](../spec/security.md). A process that inherits `FACADE_RUN_TOKEN` and starts the entry,
    as a CLI started from the run's own shell would, attaches to that run; Facade Framework takes the
    variable out of the environment it uses to start another agent.
  - Settings of the person's that Facade Framework cannot read stay as they are, for the CLI to report; Facade Framework then adds nothing
    to them, and the run reports no session that way.
  - `runtime` writes managed settings into the run's folder and deletes them once the run has ended (START-56).
    Under the plugin lock, it removes a workspace plugin Facade Framework 0.0.1 placed after the last run that uses it.
  - The kernel's `environment::remove_run_environment` takes the run's tools and session-reporting entries out of the
    environment Facade Framework uses to start another agent. It also removes Facade Framework's old OpenCode skill
    path from inherited inline configuration.
  - A run that replaces OpenCode's inline configuration saves the original value in its private run folder.
    `FACADE_LAUNCH_ENV` carries a short reference and a fingerprint for a child launch. A run without that record uses
    legacy cleanup, which removes the old tool allowance and leaves the native permission list intact. A child launch
    that cannot read the saved value keeps the inherited one for the same cleanup, and `runtime` logs it.
  - Codex's session-start hook is trusted under its synthetic session-flags layer: `/<session-flags>/config.toml`
    on Unix and `C:\<session-flags>\config.toml` on Windows, with a literal `C:` regardless of the run's drive.
    Hooks already in `hooks.json` keep Codex's one-time review.
  - Each hook command is written in a form its CLI hands intact to the program that runs it
    (the kernel's `hooks::hook_command`). The supported forms include encoded PowerShell for Codex and
    Muse Code, POSIX and cmd.exe, with either `facade` or `facade.exe` as the program.
  - Each hook command ends with `--home` and the run's Facade home (`Run::hook_host`, START-67).
  - Muse Code runs hooks without the run's environment. Facade Framework includes the run's
    `FACADE_AGENT` in its `session-start` and `approve` hooks.
  - On Windows, the person's own Antigravity title command, when enabled, goes into Facade Framework's
    encoded title command as one literal argument. A command with a double quote, CR or LF
    stays as it is. As with settings Facade Framework cannot read, Facade Framework adds nothing to the run's settings
    and the run reports no session that way. `facade hook title` runs a merged title command with
    Antigravity's title input through `/bin/sh -c` on Unix and `cmd.exe /d /s /c` on Windows.
  - On Windows Claude Code keys a project in `.claude.json` by its folder with forward slashes,
    and conflicts use the same spelling.
  - Grok Build's `.grok/hooks/facade.json` invokes `facade hook session-start --cli grok --home <home>`.
    The whole JSON entry names the Facade home and contains no run ID, session path or credential. `FACADE_AGENT` selects a
    candidate; the hook verifies the nearest Grok process against the active run's PID and birth
    before updating the existing session file (LIFE-48). The MCP and hook entries are held separately,
    so a conflict in one does not overwrite the other or the person's content.
  - No entry names the daemon's socket. The server finds it from its Facade home, which every entry
    names in `FACADE_HOME` (START-67). Muse Code resolves `${FACADE_HOME}` in the server entry using the value that
    Facade Framework sets in Muse Code's environment at launch.
- Drivers builds configuration in memory and locates the files it reads from the environment and
  folders the caller supplies.
- **Interface:**
  - `launch::plan` calls the driver's `Launch::prepare` to fill in a `LaunchPlan`. The driver groups arguments by
    purpose and supplies variables, files, shared entries and notes as needed. Without a relay,
    `LaunchPlan::give_tools` returns `None` without changing the plan. Otherwise it calls the driver's builder. On
    success, it marks the tools as available and returns the value the driver built. On failure, it records the reason
    and returns `None`. If the plan includes tools but `facade-mcp` is missing, `launch::plan` rebuilds the launch
    without the relay and records why (START-18). The driver sets `captures` when it configures session reporting. The
    kernel also sets it when the launch determines the new session's ID. `RunServer` says which
    server gives the run its tools. The kernel orders the arguments and determines whether the run uses a credential.
  - `runtime` supplies a `Run` and writes the files for the run, including Antigravity's private plugin when needed. At
    the end of the run, `launch::end_run` asks every driver to remove what the run left outside its folder. `runtime`
    then deletes the files that only the running CLI needed (START-55, START-56). For shared files installed by
    earlier versions, `runtime` uses `project::recover` to identify the runs that use them and
    `project::placed_projects` to find recorded projects. Once no run of that CLI in the project still uses the files,
    `runtime` calls `project::retire_placed`. It logs each failure and continues cleanup.
  - A launch or `project::recover` can supply two independent entries in `ProjectEntries`. The optional `tools` entry
    configures the shared `facade` server in Devin's or Grok Build's MCP file or in Kiro's profile. The optional
    `session` entry provides Grok Build's native session hook. During recovery, `runtime` checks the files and records
    which entries each run uses. `ProjectEntry` names the file, whether it is a session hook (`is_session_hook`) and its
    format (`EntryFormat`: `Json` for `mcpServers.facade` in a plain JSON object written back whole, `Whole` for a whole
    JSON file that is Facade Framework's, such as Kiro's shared agent profile or Grok Build's native hook file, `Toml`
    for a table appended to a TOML file as a block of text) and says how the entry goes into and out of its bytes
    (`add`, `is_in`, `take_out`); `runtime` keeps the file. The driver places the TOML table and gives its values, as
    Grok Build gives `[mcp_servers.facade]` with references to its own variables, and the kernel writes the table,
    recognizes it and takes it out from that one description. The TOML entry is the table of Facade's values however the
    file lays it out, since the CLI may save the file again in a layout of its own while runs use it, as Grok Build
    saves its settings to `~/.grok/config.toml`, the project file of a run in the home folder. It comes out as it went
    in, or, where the CLI saved the file again, as that table alone (`toml_edit`): the other settings stay as the CLI
    laid them out, though comments just above the table go with it and line breaks are written as `\n`.
  - The kernel's `Catalog::legacy_run_matches` tells the daemon whether a relay carries the marker of a run started
    under an earlier protocol. The function calls `project::serves_guest` to determine whether the CLI's Guest entry can
    serve a managed run.
  - `facade hook` uses the kernel's `run_start_output`, `approval_output`, `save_session` and
    `background_job_variables`. A run reads its instructions from `INSTRUCTIONS_FILE`.
    On `PermissionRequest`, Muse Code's driver approves calls to Facade Framework tools on the run's server. If the run
    uses an alias because another installation owns the name `facade`, the `PreToolUse` hook blocks calls to that
    installation's Facade Framework tools and directs the caller to the run's server.
  - On launch, `framework/crates/drivers/src/muse/launch.rs` filters out old Facade guest hooks in Muse Code
    settings (START-29). `framework/crates/drivers/src/pi/launch.rs` recognizes Pi's old Facade guest
    extension by its first line (START-32). Both leave the person's files unchanged.

Grok Build takes Facade Framework's server from the project entry in `.grok/config.toml` (SEC-42,
SEC-43), since it has no option that gives one run a server and a private `GROK_HOME` would move its
sign-in, sessions, trust and memory with it. The run's instructions go in `--rules`. Grok Build also imports MCP servers from
`~/.claude.json` and Cursor's `mcp.json`; where either names a `facade` server, the run turns that
import off (`GROK_CLAUDE_MCPS_ENABLED` or `GROK_CURSOR_MCPS_ENABLED` set to `0`), so that the
person's entry does not start a second server beside the run's. Facade Framework picks a new
session's ID and gives it with `-s` (`session.capture: launch`), unless the person's words name the
session; a resume uses `--resume`. Grok Build
replaces its first MCP connection when it starts working; the two seconds every run keeps its tools'
reading after its last relay disconnects cover that (START-46).
Qoder gets an MCP configuration file for the run and a settings overlay with a `SessionStart` hook. If the person has
not yet trusted the folder when Qoder opens a session, Qoder blocks the hook. Trusting the folder later does not
trigger the hook for the open session (START-37). Qoder starts a session on `auto` when `--model` names a model it does not list,
and it lists a custom provider's models only from its settings files, never from `--settings`. Facade
passes the person's model choice as given (the
[startup spec](../spec/startup.md#inconsistencies-and-open-questions), item 25). A single `facade-mcp`
entry named `facade` in the project's `.mcp.json` provides the path for a startup diagnostic if the
managed relay is never verified. Devin reads MCP
servers only from its own user file and the project's files: its `--config` carries none, and on
Windows no variable selects its configuration folder. On every system the run's server is an entry
the runs in a folder share in that folder's `.devin/mcp_config.local.json`, and the run's settings,
with its session hook and tool approval, go in a file of the run's that `--config` names. The entry
follows SEC-42 and SEC-43; Devin passes its environment, with the run's credential, to the servers it
starts in-process. Devin looks for project configuration up to
the nearest Git or Jujutsu root. The launch checks the effective project entry named `facade`,
following Devin's precedence. When that entry is a Claude, Cursor, OpenCode or Zed import that points
to another installation or Facade home, the run's settings skip that import for the run.
Status names the source file and explains how to restore the import. An imported relay from the
current installation can serve the run through Devin's child MCP host. When skipping an import would
expose another conflict, the run keeps the original configuration and the diagnostic names the active
source and the conflict that prevents skipping it. An effective different server or a disabled entry
prevents Facade Framework from giving the run its tools, and the launch diagnostic names the
source. Devin 3000 stores its sessions in `devin/cli/sessions.db` under its data folder. The driver looks
there first and falls back to `devin/sessions.db`. A child Facade Framework agent keeps the person's own
configuration folder. If an earlier build started the parent run, `environment::leave_runs` restores the
path to that folder for the child. Oh My Pi takes a local plugin, a settings overlay for the managed tool approvals,
and an extension that reports session changes. The extension quiets successful connection
notices for the managed server. OMP keeps its own tool command notifications and shows connection
failures. The overlay runs MCP servers inside the managed OMP process with `mcp.shared: false`
and keeps that run's MCP servers alive while idle with `mcp.idleStopMinutes: 0`. The overlay
sets `terminal.programStatus: true` for this run even if the person's settings disable state reporting.
The only state reports are the OSC 7501 reports that OMP writes to the terminal. The extension reports
only the session. The overlay also stages long pastes in the editor as attachments, turns off OMP and
marketplace updates for unattended launches, and disables the `facade` server imported from
`.codex/config.toml` as described above.
Oh My Pi selects its input layout from its settings.
Kiro starts as `kiro-cli chat --v3`. Managed runs select `--agent facade` and share
`.kiro/agents/facade.json` in the starting folder. The relay's MCP instructions reach the model,
and `facade hook session-start --cli kiro-cli` reports the session of the run whose folder `FACADE_RUN`
names. A saved `facade` or legacy `facade-<16 hex>` session can resume with the shared agent (START-60). A native profile
chosen by the person keeps its own configuration and tools.

The kernel's `mcp.rs` supplies the common server entries. A server entry with no run identity gets its
credential through `FACADE_RUN_TOKEN` (SEC-21, SEC-42, SEC-43). `launcher` builds the shell launcher for
Antigravity's private plugin and for Unix shared entries. `shared_entry` in `project.rs` points Windows
shared entries for Devin, Grok Build and Kiro directly at the relay. It also recognizes the
forms that earlier versions wrote for this Facade home: without the home, and in 0.0.3 on Windows through PowerShell.
`facade_kernel::interface::project::ProjectEntry` defines the JSON and TOML merge formats and whole JSON files.
`project.rs` also holds the project's file check as a launch is composed (`check_entry`). A session-hook entry
has its own conflict and symbolic-link reasons, without changing existing MCP or Kiro wording.
`config.rs` helps drivers find and read CLI configuration files and merge the run's settings with the person's settings.
If a server named `facade` does not belong to Facade Framework, `foreign_server` in `mcp.rs` formats the message
explaining why the run cannot use Facade Framework tools. `Run::session_hook` builds the command for the CLI's
session-start hook. Each driver handles its CLI's settings, plugins, server conflicts and import checks.
`session.rs` dispatches run-start and approval requests and supplies the common output formats.

### Change guide

- **A field of a CLI's JSON file.** Change its type in the child that owns the section, then write `schema.json` and the
  [CLI rule format](../spec/interfaces/cli-rule-format.md) again with `FACADE_REGENERATE=1 cargo test -p facade-kernel
  --lib the_schema`.
- **Behavior shared by all CLIs.** Keep shared behavior in the kernel. If one CLI needs different behavior, add a
  method with a default implementation to the appropriate trait and override it for that CLI's `Driver`.
- **Tests.** `scripts/test-all.sh target/kernel.log -- --locked -p facade-kernel` from `framework/`, then the drivers
  crate's tests, as [drivers](drivers.md#change-guide) says, which run the kernel with every CLI's file and recordings.
  The tests of `runtime` need the real drivers, which build on this crate, so they build as a target of their
  own: `-p facade-kernel --test runtime`.

Read the code in this order:

1. In `catalog.rs`, start with `Profile` and the `Driver` trait. Follow `Catalog::get` through `Catalog::read` to
   `Registration::read`. The catalog validates the rule file and constructs a `Cli` that pairs the resulting
   `Profile` with an instance of the CLI's `Driver` struct.
2. In `launch.rs`, follow `plan` to `compose` and `arguments` to see how the kernel assembles the command line for a
   start or resume.
3. In `reading.rs`, start with `read_wait`. In `input_box.rs`, follow `new_symbol`, `Shape::learn` and `Shape::find`.
   Both modules use `BOTTOM_ROWS`. The dialog reader counts nonblank rows when checking controls and notices.
   Wrapped controls can start higher, and complete list controls can appear anywhere on the screen. The input box
   reader counts blank rows too when checking the position of a stored box's lower edge. `MATCH_PERCENT` sets the
   threshold for matching rows. `MESSAGE_RUN_LENGTH` sets the number of consecutive visible characters to match
   when checking whether part of a message remains in the box.
4. In `arguments.rs`, start with `Reader`, then see how `ArgsGrammar::problems` reports invalid arguments in an entry.

### Pitfalls

- **CLI-specific details in shared code.** The boundary test fails if the kernel names a CLI or one of its long
  options. Keep those details in the CLI's driver (ARCH-6).
- **A field without its schema.** The schema test fails until `schema.json` and the page are written again.
