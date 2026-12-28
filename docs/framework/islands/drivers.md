# Drivers

## Guide

Each built-in CLI has a driver. It consists of the CLI's rule file and any code needed to implement behavior the
file cannot describe. The driver tells Facade Framework how to start the CLI, configure its tools and hooks, track
and resume sessions, and read the CLI's state from its screen and reports.

The `facade-drivers` crate is a library in `framework/crates/drivers/`. Each driver's files are in `src/<cli>/`, and
the CLI's recordings are in `tests/cases/<cli>/`. The `facade` program installs the catalog of drivers in the
kernel. The daemon calls the kernel, which handles shared behavior and uses the driver for anything specific to the
CLI. The drivers crate starts no programs.

See [terminal input](terminal-input.md) for how the kernel uses dialog and input box readings.

```mermaid
flowchart LR
    F["framework/crates/drivers/src/&lt;cli&gt;/&lt;cli&gt;.json"] --> CAT["catalog"]
    M["src/&lt;cli&gt;/mod.rs: Driver, if the CLI has Rust code"] --> CAT
    CAT --> I["facade: installs the catalog"]
    I --> K["kernel: Catalog, Cli"]
    K --> M
    K --> D["daemon: command line, resume, saved sessions"]
    K --> RT["kernel runtime: launch, readings, session reports"]
    K --> HK["facade hook"]
```

### What it owns

- `crates/drivers/build.rs` reads `framework/crates/drivers/src/<cli>/<cli>.json` in the source tree and generates a
  registration for each CLI in display order (SET-6). Each registration embeds the rule file with `include_str!`. If the
  CLI has Rust code, the registration also names the `Driver` type defined in `src/<cli>/mod.rs`. The kernel's
  `Catalog` parses and checks them once, on first use. Only debug and measurement builds include test rules.
- The Rust code for each CLI's [driver](#a-clis-driver). The private `Driver` struct in `src/<cli>/mod.rs`
  implements the kernel's `Program`, `Launch`, `Project`, `Session` and `Reading` traits. The `Launch`
  implementation goes in `launch.rs`. A separate `session.rs` is needed only for `Session` overrides.
- Each CLI's recordings in `tests/cases/<cli>/`, which the tests find.
- What each CLI's own files look like where Facade Framework reads or writes them: its MCP settings,
  hook settings, plugin and extension files.
- The variables in which each CLI names its session or marks its runs.

### Boundaries

It never does these:

- Connects to the daemon or holds runtime state.
- Starts a CLI, or decides when to type.
- Holds what every CLI shares: that is the kernel's, and a driver calls it.
- Chooses Facade Framework's own paths: the run's folder and its session file are given by the caller.

### Who it talks to

| Who | What it asks drivers | Where |
| --- | --- | --- |
| `facade` | `catalog`, which it installs in the kernel when it starts | [Interface](#interface) |
| The kernel | Each CLI's driver, through the installed catalog | [drivers](#a-clis-driver) |
| The daemon's tests | The catalog and the recordings | [Interface](#interface) |
| Scenario tests | The catalog | [Interface](#interface) |

#### Depends on

- `facade-base` provides `model` (`ErrorBody`), `system` (`SYSTEM`, `env_var`, `set_env_var`, `remove_env_var`,
  `same_variable`, `home_folder_in`), `files` (`real_path`, `same_path`, `folder_key`) and `time` (`iso_time`,
  `parse_iso_time`). The drivers use `programs` to locate executables and quote commands. The Muse Code driver
  also uses `launch` (`LaunchCommand`), `texts::instructions` and `texts::tools`. The Oh My Pi driver uses
  `texts::tools`, and the Antigravity plugin uses `build::version()`.
- `facade-kernel` defines the traits each CLI's `Driver` implements and the `Registration` type used to register the
  CLI. It also provides shared functions and types. The kernel passes a
  [Frame](../../../framework/crates/kernel/src/interface/reading.rs) to drivers that interpret the CLI's screen layout.
  They never read the screen directly.
- `facade-screen` defines the types for the states and waits that CLIs report (`ReportedState` and `BlockKind`).
- The drivers depend on serde, serde_json, regex and sha2. They also use toml for Codex's configuration,
  serde-saphyr for Copilot's YAML session files and rusqlite for CLI session indexes.

### Children

| Child | Owns | Page |
| --- | --- | --- |
| `<cli>` | Native configuration, launch checks and session formats for each program | [drivers](#a-clis-driver) |

What the CLIs share is the kernel's. These sections say what its modules take from a rule file:

| Kernel module | Owns | Section |
| --- | --- | --- |
| `arguments`, `entries` and `launch` | The `launch.yolo` and `launch.choices` fields in the CLI's rule file and the `clis` table in `facade.json` | [command_line](kernel.md#command_line) |
| `environment`, `history` and `session` | The run's session file, the `${session_id}` placeholder in `session.resume`, session variables and the CLI's session history | [sessions](kernel.md#sessions) |
| `mcp`, `project` and `session` | Shared server setup, session reporting and hook calls | [wiring](kernel.md#wiring) |
| `input_box` and `reading` | The waits and state described in the CLI's `reading` section and the input box whose shape `input_box` learns from the screen | [dialogs](kernel.md#dialogs), [input_box](kernel.md#input_box), [state](kernel.md#state) |

### How it works

The drivers crate handles CLI-specific behavior. The kernel handles shared behavior. The build registers each CLI's name
and rule file. For CLIs with Rust code, it also registers the `Driver` type. The kernel passes launch or history data to
the methods on `Driver`. These methods can use the kernel's argument and file helpers.

- `lib.rs` exposes `catalog()`, which returns the kernel's `Catalog` of registered CLIs. The kernel parses each rule
  file as a `CliFile` and validates the eight required sections as a `Profile`. It builds an instance of the CLI's
  `Driver` struct from the optional `own` section. The struct defines which fields `own` accepts. If validation
  fails, the error identifies the first problem by file, line, column and full path to the key. If the JSON reader
  can identify only the containing object, the error gives the path to that object (SET-9).
- The kernel's `interface::direct_command` delegates wrapper detection to the CLI's driver. Pi's `pi.cmd`, whole as Pi's
  installer writes it, starts its `pi-launcher.js` with the installer's own Node or a Node program
  on `PATH`; Muse Code's wrapper starts `muse-bin-<version>.exe` beside it, for the version and
  channel its installer chose. A file that is not exactly that is base's to start.
- The kernel's `arguments.rs`: how a CLI reads its arguments, from the rule's `launch.arguments`. A `Reader` walks
  the words into pieces (option, override, positional, end of options). `problems` refuses
  options and settings keys (Codex's config keys) Facade Framework sets itself in an entry's `args`;
  it also refuses the options of `standalone`, which only a standalone launch takes, saying what
  a managed run needs that they turn off (Pi's `--no-extensions` and `-ne`, Oh My Pi's
  `--trusted-extension`). The kernel's `arguments::check_managed_options` reads the same list for a start's and
  a resume's words. `exits_at` finds the options of `exits`, with which the CLI prints its output
  and exits before a session starts (Antigravity's help and version); it reads every word as
  written, since Antigravity looks for them before its other arguments. `found`, `overrides`,
  `holds` and `end_of_options` serve command_line and wiring. `problems_at` gives the setting reader
  the source index of each problem. `choice_value` finds the value of a model or effort option,
  including the short forms its CLI accepts.
  Grok Build's `-m` and `-s` take the rest of their short-option run as the model or session value
  (`launch.arguments.clusters`).
- The kernel's `config.rs` locates the shared user configuration folder (`config_home`). Each driver
  locates its own settings and history. The Kiro driver reads the saved profile (`saved_profile`) only on a resume
  without an explicit `--agent`, `--profile` or `--mode`.
- The CLIs' own text formats: JSON with comments, TOML strings and inline values, shell words, and merging Facade
  Framework's settings into the person's in the kernel's `config.rs`; hook commands in its `session.rs`; and a trusted
  folder's key (`toml_folder`) in its `launch.rs`. Facade Framework writes POSIX
  hook commands on Unix and for Claude Code on Windows, whose Git Bash takes `'C:\…'` words as
  they are. On Windows, Antigravity passes its hooks from `hooks.json` verbatim to cmd.exe. Facade Framework
  writes them as `[set "NAME=value" && ]…@"<program>" <word> …`.
  On Windows, Muse Code's hooks, Codex's hooks, the test CLI's session hook and Antigravity's title
  command use encoded UTF-16LE PowerShell scripts. The outer command has no quotes and passes
  through the CLI's shell intact. The scripts quote each argument as a literal and preserve
  Facade Framework's exit code.
- The kernel's `launch.rs` builds the command line for a start or resume in this order. It asks the
  CLI's driver for what only that CLI does.
  1. The kernel starts with the program name. On resume, it adds the resume arguments immediately after the program
     name. It then adds `launch.args` and the arguments for the selected YOLO mode. If the kernel generates a session
     ID for a new run, it adds the session arguments next (START-7, START-8, LIFE-48).
  2. The driver's `Launch::prepare` fills in a `LaunchPlan`. As needed, it configures tools, merges tool and YOLO
     settings with the person's settings and arranges for the CLI to report its session.
  3. On a start, the kernel adds the arguments for tools, merged settings and session reporting, in that order. On
     resume, the session reporting arguments come first among these three groups. The person's remaining arguments
     follow. If the last tool option would consume the person's arguments, the kernel moves the entire group of tool
     arguments to the end of the person's options. Otherwise, if the person also supplied the option marked
     `last_wins`, the kernel moves just the driver's copy and its values there. Claude Code uses this rule for
     `--mcp-config`. The kernel inserts `args.late` before any moved arguments and unattended overrides after them. All
     these additions go before the person's `--`, or at the end if there is no `--`.

**Rule files.** `framework/crates/drivers/src/<cli>/<cli>.json`, one per CLI. Unknown fields are refused. Patterns are
Rust regular expressions.

Each CLI rule file starts with `format`, the format version (SET-19). The eight required sections follow in
the order shown in the [CLI rule format](../spec/interfaces/cli-rule-format.md). Write an empty section as
`{}`. If the driver's code needs additional data, add `own` as the ninth and final section. The `Driver` struct in
the CLI's `mod.rs` defines the fields in `own`. It rejects unknown fields and reports missing required
fields. Keep the keys in the order shown below, omit values that match their defaults and never use `null`.

| Section | Key | Says |
|---|---|---|
| | `format` | the format version, currently `1` |
| `catalog` | `cli`, `display_name` | the name (same as the folder and the file) and the name people know |
| | `order` | a unique non-negative integer giving the CLI's position in lists, lowest first |
| | `test_only` | include the rule only in debug and measurement builds, after the shipping rules |
| | `legacy_entry` | whether earlier settings can name this built-in directly as a type |
| `program` | `name`, `home_paths` | the program on `PATH`, and files under the person's home to look for after it |
| `launch` | `args`, `unattended_args` | literal arguments after the program, and those an unattended run adds |
| | `arguments` | how the CLI reads its arguments, the options that take no value (`flags`), the options whose help gives them several values, which take each argument up to the next option (`variadic`, SET-11), the options and keys Facade Framework sets itself, the options only a standalone launch takes (`standalone`), and the options that print and exit (`exits`) |
| | `choices` | the arguments that give a model and an effort, and how the person's own words give them |
| | `yolo` | `work` controls for native permissions, `startup` controls for unattended launches with YOLO on, and optional `off_args` for explicit consent mode |
| | `env` | each variable the CLI's runs use, once, in `variables`, with its `roles` and a `note` explaining any change. A run applies `set` unconditionally, `unattended` for unattended launches, `work` with YOLO on, and `startup` for unattended launches with YOLO on. The driver applies `conditional` when the run needs it for tools. Variables with the `session` role identify the session, and those with the `run` role mark a run. A new agent inherits neither |
| | `windows` | what differs on Windows: the case of a folder used as a key |
| | `notes` | descriptions of launch changes, selected by the arguments, settings or files actually added |
| `project` | `project_guest`, `serve_guest` | the client name of a server shared in a project, and whether a run may use the person's own server |
| | `entry_args` | the arguments that select a shared project entry |
| `mcp` | `native_relay_chain` and the rest | the exact process chain to the CLI's native MCP host, the session key in MCP metadata, which `evidence` ties a relay to a session, and whether a run gets its instructions from a hook or extension. An empty `native_relay_chain` means the CLI starts the relay directly. If the field is absent, the daemon cannot identify a relay without a run credential as belonging to that run (SEC-25) |
| `session` | `capture` and the rest | `capture` specifies how the run learns the session ID (`session_start`, `launch` or `none`). `resume` supplies the arguments for reopening a session, with `${session_id}` as a placeholder. `new` supplies the arguments for starting a session with an ID generated by Facade Framework. It is required for `launch` and optional for `session_start`. `options` and `subcommands` list the ways to select a session. For `launch`, `needs_id` lists the options that require an explicit session ID. `prompt` specifies how the CLI takes a start prompt. |
| | `report`, `windows` | In `report`, `parent_is_program` specifies whether a shared project hook identifies its run by the CLI process that started the hook (LIFE-48). `hook_settings` specifies whether the launch notes treat the hook's launch argument as part of the merged settings. The `windows` section specifies how the CLI runs hook commands on Windows. |
| `typing` | `enter_ms`, `line_ms` | the wait before Enter in direct typing, and how much longer for each line |
| | `windows` | how a paste goes on Windows: `mode` is `paste`, `key_records` for a whole paste as key records, or `console` for a CLI that reads console input records. In any mode, `drop_final_breaks` controls whether the typist removes all trailing whitespace from a message if that whitespace includes a line break. With `console`: `per_char_ms`, the wait before submission for each UTF-16 code unit, `records_above_bmp`, `line_break`, the key that puts a line break in the CLI's input (`shift_enter` or `alt_enter`), for a CLI whose Enter submits, and `after_paste`, a key that types nothing (`right`), pressed once after the text, for a CLI that holds fast typing as a paste burst and takes an Enter during it as a line break |
| `reading` | `composer` | patterns for determining the CLI's state from the area around the input box. A `working` line counts if it appears on the edge of the box or anywhere above it. The reader considers `authentication` and `permission` lines only when it detects no input box. The rule omits `composer` if the driver determines the CLI's state another way or relies solely on reports |
| | `glyph` | the CLI's glyph for viewer titles once the CLI has reported its state. The `working` list holds one or more glyph frames, each shown for `frame_ms` milliseconds. The `resting` glyph is for Starting after a report, Idle, Just finished, Waiting for you and Error. Every glyph must be nonempty, and `frame_ms` must be positive |
| | `dialogs` | what shows a wait: the sign-in instruction with its expected emphasis (`sign_in`), selected text and optional following rows that identify a specific kind of wait (`menus`), and the CLI's own `controls`, `notices` and `lists` |
| | `startup` | the trust question as the screen shows it, with the keys that answer it (`trust`), and the tools panel as the screen shows it, with the command that opens it and the key that closes it (`tools`) |
| | `windows` | `narrow_selector`, for a CLI that draws an emoji with U+FE0F one column wide, one switch for the three things TERM-45 names: that width, clearing a character left after such an emoji, and keeping a flag's two letters in one cell |

**A session the person's words choose.** A start may choose its session with the CLI's own words: an
existing session by ID or name, the most recent, the CLI's picker, a fork, the ID of a new session, or
how the chosen one goes on, as Grok Build's `--restore-code`. `session.options` lists those options in
every spelling the CLI takes, and `session.subcommands` the subcommands that do it, as Codex's `resume`
and `fork` and Muse Code's `resume`. A subcommand counts only as the first argument that is no option's,
and the next such argument after it names the session. It counts too as the value of an option the rule
does not describe, as one a later version of the CLI adds: the option stays in the saved words without a
value, and the subcommand goes. Where that option does take a value named like a subcommand, as a profile
named `resume`, the saved words keep the option without that value. The CLI gets the words unchanged and
reports the
session it opened. The words saved for a resume leave out each of these options with its value, a run of
short options that holds one, and the subcommand with the argument that names the session. A resume
leaves them out of the saved words again, so a record from an earlier version resumes the same way
(START-64). The saved words leave out the start prompt as well, so a resumed agent does not get its first
task again. `session.prompt` says how the CLI takes it: `words` names the arguments that are no option's
that are the prompt, `all` of them, as for Codex, or `after_end`, those after the end of the options, as for
Devin, whose words before it are paths; `options` names the options whose value is the prompt, as OpenCode's
`--prompt`, whose other words name a folder and stay. Where the words after the end of the options, `--`, are
the prompt, the `--` goes with them. A rule without the field keeps the prompt in the saved words. How an
option takes its value is read as the CLI's own parser reads it: one of
`arguments.flags` takes none, so `--continue "What did we discuss?"` keeps its prompt; one of
`arguments.required` takes the next argument whatever it is; any other takes `=value`, a value glued to
one of `arguments.attached`, or else the next argument unless that starts with `-`. That last way also
reads an option whose value may be left out, as Claude Code's `--resume [id]`: alone it opens the CLI's
picker. For Grok Build, whose session Facade Framework names at launch, a value given to one of
`session.options`, as `--resume <id>` or `-s <id>`, names the session: the run gets no `-s` of Facade
Framework's and records that ID in its one spelling. One of `session.needs_id` without a session ID in
one of the CLI's `session.id` forms as its value, as `--continue`, `--fork-session`, a bare `--resume`,
a session's title or another CLI's ID, would open a session Facade Framework cannot know, so the start
is refused before the CLI runs, naming the option as the person wrote it (LIFE-48). During a running
session, the native shared hook can replace the launch ID with an attributed `SessionStart` ID; launch
validation remains unchanged.

The rules for Claude Code, Copilot and Qoder set `session.capture` to `session_start` and specify `session.new`.
If the launch arguments include an option from `session.options` or a subcommand from `session.subcommands`,
Facade Framework leaves the choice of session to the CLI and adds no ID. The hook reports the ID of the session
the CLI opens.

**Adding a CLI.** Follow [Adding a CLI](../../../CONTRIBUTING.md#adding-a-cli). A CLI without Rust code uses the
defaults for all five traits and must omit `own` from its rule file. If the CLI has Rust code but the rule file needs no
`own` section, define `Driver` as a struct with no fields. Use the defaults where they fit, and keep CLI-specific code
for tools and saved sessions in the CLI's folder. The catalog validates the rule file against the shared rules and the
CLI's `Driver` type.

## Reference

### Interface

- [`catalog()`](../../../framework/crates/drivers/src/lib.rs): the kernel's `Catalog` of every built-in CLI. `facade`
  installs it when it starts, and the daemon's tests and the scenario tests take it directly. The crate also exposes
  `test_support` in tests and when the `test-support` feature is enabled.
- The build generates a `Registration` for each CLI. It supplies the kernel with the CLI's name and rule file and, for
  CLIs with Rust code, the [`Driver`](#a-clis-driver) type.

What the daemon and `facade` ask about a CLI is the [kernel's interface](kernel.md#interface).

### Invariants

- A rule's `cli` is its file's name, and no two rules share a program.
- Grok Build, Kiro and Qoder use `grok`, `kiro-cli` and `qoder` as their built-in keys and programs.
- GitHub Copilot CLI uses `copilot` as its built-in key and program.
- A rule file is checked as it is read. If a rule fails validation, `Catalog::get` returns an error for that CLI. Each
  entry that uses the rule reports the error. The catalog can still look up other CLIs (SET-9). A start selects a
  configured entry. An entry with the `custom` type supplies its own program.
- No CLI name appears outside drivers: what differs by CLI is in a rule file or behind a kernel
  function that takes a `Cli`.
- Facade Framework only recognizes and changes entries it wrote itself, in any CLI's files.
- No `cfg` by system. What differs by system is data, chosen by `facade_base::system::SYSTEM` at
  run time: each CLI's hook form, `${folder_toml}`, console typing and the wrappers. On Unix,
  every command line, hook command, file and path is as it was before Windows.
- Copilot gets Facade Framework's server through `--additional-mcp-config`, its highest-priority MCP definition.
  It reads the managed instructions from the run's `copilot-instructions/.github/instructions/facade.instructions.md`.
  Its `COPILOT_CUSTOM_INSTRUCTIONS_DIRS` includes the person's directories followed by the run's directory.
  Child launches remove the source run's directory. The launch notes describe this wiring and report when
  `--disable-mcp-server` or Copilot's `settings.json` disables the server (START-5, START-34, START-57).
- Every read, setting and removal of a variable of a CLI's environment goes through
  `facade_base::system::env_var`, `set_env_var` and `remove_env_var` (names without case on
  Windows), and the home folder the CLIs use is
  `facade_base::system::home_folder_in` (Unix `HOME`, Windows `USERPROFILE`).

### A CLI's driver

A driver's rule file describes the CLI's behavior. This section covers the Rust code that handles anything the file
cannot describe.

A CLI with Rust code defines `Driver` in `src/<cli>/mod.rs`. This type implements five kernel traits, `Program`,
`Launch`, `Project`, `Session` and `Reading`. Every method has a default implementation. A CLI without Rust code uses
all the defaults. The default `Reading` methods use the CLI's `reading` rules to interpret the screen. Keep values
that need no Rust in the CLI's rule file. Release builds exclude test-only CLIs unless the `perf` feature is
enabled.

| Trait | Operations | Why the driver supplies them |
| --- | --- | --- |
| [`Program`](../../../framework/crates/kernel/src/interface/mod.rs) | `native_command`, `version_probe`, `check_version` | A wrapper can specify the path to an installed executable. A probe reads metadata or requests a command, and the matching check reads its output. |
| [`Launch`](../../../framework/crates/kernel/src/interface/launch.rs) | `prepare` | The program defines its server format, which existing entries conflict and how it reports its session. Merging arguments and settings must preserve the person's own options, and an effort can be kept to one run only by overriding settings. |
| | `check_windows_command` | On Windows, a wrapper may be unable to pass the arguments to the CLI. |
| | `leave_run`, `owns_wiring_value` | A redirected configuration path must be restored before another launch inherits it. Some programs embed run entries inside a structured environment value. |
| | `end_run` | An earlier version placed a file in a project for one run. The driver knows its record in the run's folder. |
| [`Project`](../../../framework/crates/kernel/src/interface/project.rs) | `recover`, `guest_warning` | Recovery needs to reconstruct the exact project entries without starting a run. For a shared project server, `guest_warning` can explain in the daemon log why a relay joined as a Guest. |
| | `placed_projects`, `retire_placed` | An earlier version placed files in a project for the runs that share it. The driver knows its records and which files are still Facade Framework's. |
| [`Session`](../../../framework/crates/kernel/src/interface/session.rs) | `history`, `read_reported`, `has_session_open` | The program chooses where and how it stores sessions. A reported transcript path can identify one directly, and a store can tie a connection to a particular process and start time. |
| | `owns_session`, `on_hook` | A hook can also run for a subagent's session. A session event or a tool approval needs a reply in the program's own format. |
| [`Reading`](../../../framework/crates/kernel/src/interface/reading.rs) | `reads_frame`, `read_frame`, `read_block`, `still_starting`, `rewrite_report`, `answers_ask`, `answer_rows` | Some programs show their state in a layout of their own, or in their reports' words. |

The [boundary test](../../../framework/crates/drivers/tests/boundary.rs) reads CLI names from
the rule files. It checks `build.rs` and shared production Rust under `src/`,
for whole string literals naming a CLI and identifiers naming generated modules. It skips test code.
In each CLI's folder, the test rejects all driver module names generated by `build.rs`, including the driver's own
module name. It also rejects `crate`, `Catalog` and `catalog()`, along with any string literal that has `..` as a path
component. In the production code of the kernel and the daemon it
rejects any CLI name, any long option that a rule file's `launch` or `session` holds, and `facade_drivers`.
It does not expand macros or evaluate expressions.

Every CLI has a rule file. A CLI with Rust code also has `mod.rs` and usually `launch.rs`. The `Driver` struct in
`mod.rs` rejects unknown fields. A driver that uses all the `Session` defaults puts `impl Session for Driver {}` in
`mod.rs` and omits `session.rs`. Each additional Rust file has a private module declaration in `mod.rs`. The `launch`
and `session` modules may not depend on each other. Their shared code belongs in `mod.rs`. No file may refer to files in
another CLI's folder.

| File | What it holds |
| --- | --- |
| `mod.rs` | The CLI's `Driver` struct. `Program` identifies the native command behind a wrapper and checks the CLI's version. `Project` identifies shared entries during recovery, supplies a warning for the daemon log explaining why a relay joined as a Guest and cleans up shared files installed by earlier versions. `Reading` interprets the CLI's screen and status reports. |
| `launch.rs` | `Launch` configures tools, settings and session reporting for a run. It can restore configuration paths before a child run inherits them and remove temporary files when the run ends. |
| `session.rs` | `Session` reads saved sessions, checks whether a session belongs to the run and handles hook events from the CLI. |

### Change guide

- **A new CLI or a changed one.** Follow "Adding a CLI" in [How it works](#how-it-works). A CLI's recorded screens for
  the state readers are in `framework/crates/drivers/tests/cases/<cli>/state/`.
  Dialog and message box evidence are tested in `tests/reading.rs` and `tests/input_box.rs` in the same crate.
- **Tests.** `scripts/test-all.sh target/drivers.log -- --locked -p facade-drivers` from `framework/`. The
  tests read every rule file. A change to launch composition also runs the scenarios that start the test CLI, and a
  change that affects a real CLI needs real-CLI acceptance as [acceptance](../quality/acceptance.md) describes.
- **Docs.** The [startup spec](../spec/startup.md) for how each CLI starts and gets its tools, the
  [messaging spec](../spec/messaging.md) for delivery, and this page or [terminal input](terminal-input.md) for the
  readers.

Read the code in this order:

1. `lib.rs`: `catalog`, and the kernel's `interface/mod.rs`: `Catalog`, `Cli`, and the checks.
2. The kernel's `launch.rs` puts the whole command line in order in `plan`.
3. `<cli>/mod.rs` defines the CLI's `Driver`. `launch.rs` configures each run. If the CLI overrides any `Session`
   methods, `session.rs` contains those overrides.
4. The kernel's `reading.rs` for `read_wait` and `input_box.rs` for `Shape` and `new_symbol`; then
   `Reading` in `<cli>/mod.rs` for a CLI's own state reading.
5. The kernel's `arguments.rs`: `Reader`, then `problems`.

### Pitfalls

The [change register](../changes/README.md) records many rule changes per CLI. The kinds that recur:

- **A screen the rule had not seen.** A new footer variant, animation frame or mode (Copilot's Plan and Autopilot,
  Copilot's working labels and binary size units) read as unknown or as a draft, so delivery waited
  ([FW-49](../changes/0.0.1.md#fw-49--deliver-to-an-empty-input-box-while-the-cli-works),
  [FW-58](../changes/0.0.2.md#fw-58--read-copilots-plan-and-autopilot-editors-and-startup-waits)).
- **A menu without a wait kind.** Claude Code's first-run text style picker and login menu read as menus without a
  wait kind, so a start waited with no notice; both now carry one (`eac4a3b4d`). Another CLI that stops at startup on
  such a menu still waits without a notice.
- **A hint the gate cannot see redrawn.** Oh My Pi's grey prediction of the next prompt named no row whose redraw
  counts, so after a daemon restart every delivery waited for its deadline (`28479902e`).
- **Configuration that is not the run's own.** Oh My Pi imported the person's `.codex/config.toml` and started a
  second relay that joined as a Guest (`9b25ad53a`); Antigravity's plugin was written into the project
  (`be5e8d7a2`); Devin on Windows got no tools until a shared project entry carried them (`40bc8d087`), which
  Devin on every system and Grok Build now use (`cd3d1f970`).
