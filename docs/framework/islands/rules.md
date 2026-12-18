# Rules

## Guide

What Facade Framework knows about each CLI it starts by name: the program and its arguments, how the CLI
keeps, reports and resumes sessions, how it shows or reports its state,
and how Facade Framework's tools and hooks enter it. The daemon and `facade` ask Rules for CLI-specific details. Crate
`facade-rules`, folder `framework/crates/rules/`, rule
files in `framework/rules/`. It is a library; it starts no program.

See [terminal input](rules-input.md) for how the daemon uses dialog and input box readings.

```mermaid
flowchart LR
    F["framework/rules/&lt;cli&gt;.json"] --> L["rules layer: Rule, find, compose"]
    S["facade.json clis"] --> CL["command_line"]
    L --> CL
    L --> W["wiring"]
    L --> SE["sessions"]
    L --> B["dialogs"]
    L --> IB["input_box"]
    L --> ST["state"]
    CL --> D["daemon: launch, resume"]
    W --> D
    SE --> D
    SE --> H["facade hook"]
    B --> T["daemon: typist, readiness"]
    IB --> T
    ST --> A["daemon: agent state"]
```

### What it owns

- `crates/rules/build.rs` reads `framework/rules/<cli>.json` in the source tree and generates the
  `FILES` and `TEST_FILES` lists in display order (SET-6). The program embeds those files with
  `include_str!` and parses them once on first use. Only debug and measurement builds include test rules.
- What each CLI's own files look like where Facade Framework reads or writes them: its MCP settings,
  hook settings, plugin and extension files.
- The variables in which each CLI names its session or marks its runs.
- The format of a run's session file.

### Boundaries

It never does these:

- Connects to the daemon or holds runtime state.
- Starts a CLI, or decides when to type: it says what to type and what the screen shows.
- Chooses Facade Framework's own paths: the run's folder and its session file are given by the caller.

### Who it talks to

| Who | What it asks rules | Where |
| --- | --- | --- |
| The daemon | The rule a CLI name selects, `facade.json` entries, the launch or resume command line, input and state readings, session files and history | [Interface](#interface) |
| `facade hook …` | What each CLI's hooks print and the keys their input uses; the run's session file | [Interface](#interface) |
| Scenario tests | `session_variable` | [Interface](#interface) |

#### Depends on

- `facade-base` provides `settings` for reading `facade.json`. The `daemon` module provides
  `WaitKind` and `is_session_id`. The Antigravity
  plugin uses `version()`. Rules uses `system` (`SYSTEM`, `env_var`, `home_folder_in`),
  `programs` (`direct_command`, `on_path`) and `files` (`private_options`, `is_private`,
  `sync_folder`), and `base64` for encoded PowerShell hooks.
- `facade-screen`: `ScreenView` and its cells, which the dialog and state readers use.
- serde, serde_json, regex, toml, sha2, unicode-width and rusqlite for CLI session indexes.

### Children

| Child | Owns | Page |
| --- | --- | --- |
| `command_line` | The rule's `yolo` and `choices` sections, `${session_id}` and the `clis` entries of `facade.json` | [command_line](#command_line) |
| `dialogs` | Each CLI's keyboard instructions that identify a menu or question | [dialogs](#dialogs) |
| `input_box` | Finding the message input by the box that the message symbol showed, and what it holds | [input_box](#input_box) |
| `state` | Reading a CLI's state from its screen or a report's words | [state](#state) |
| `sessions` | The run's session file, session variables and saved-session history | [sessions](#sessions) |
| `wiring` | Each CLI's entry points: MCP server, tool approval, session reporting, hooks and plugins | [wiring](#wiring) |

### How it works

The layer holds the rule-file format and the one step that needs two children: putting a run's
command line together. The children never use each other. They may use the layer's rule types,
`args`, `formats`, `config_dirs`, `find`, `rules` and `FILES`, read only.

- `lib.rs`: `Rule` and the type of each section, `parse` and the checks. Each section checks
  itself (`PasteRule`, `StatusGlyph`, dialog wait kinds and the state mechanisms
  that read the screen). `Rule` returns the first problem and names the file. Also `find`, `rules`,
  the MCP keys, `console_typing` and `key_records_typing`. The input box reader has its own public module. Every
  other child's public items are re-exported at the crate
  root.
- `wrappers.rs`: `direct_command`, and the two wrappers it reads: Pi's `pi.cmd`, whole as Pi's
  installer writes it, starts its `pi-launcher.js` with the installer's own Node or a Node program
  on `PATH`; Muse Code's wrapper starts `muse-bin-<version>.exe` beside it, for the version and
  channel its installer chose. A file that is not exactly that is base's to start.
- `args.rs`: how a CLI reads its arguments, from the rule's `arguments` section. A `Reader` walks
  the words into pieces (option, override, positional, end of options). `problems` refuses
  options and settings keys (Codex's config keys) Facade Framework sets itself in an entry's `args`;
  it also refuses the options of `standalone`, which only a standalone launch takes, saying what
  a managed run needs that they turn off (Pi's `--no-extensions` and `-ne`, Oh My Pi's
  `--trusted-extension`). `Rule::check_managed_options` reads the same list for a start's and a
  resume's words. `exits_at` finds the options of `exits`, with which the CLI prints its output
  and exits before a session starts (Antigravity's help and version); it reads every word as
  written, since Antigravity looks for them before its other arguments. `found`, `overrides`,
  `holds` and `end_of_options` serve command_line and wiring. `problems_at` gives the setting reader
  the source index of each problem. `choice_value` finds the value of a model or effort option,
  including the short forms its CLI accepts.
  Grok Build's `-m` and `-s` take the rest of their short-option run as the model or session value
  (`arguments.clusters`).
- `config_dirs.rs`: the folders where CLIs keep their own configuration, for the children that
  read it there: Copilot's, Qoder's, Kiro's and Devin's, where sessions finds their history and
  wiring their settings, and the user configuration folder (`config_home`). A Kiro resume uses
  the profile saved with the session to decide whether to select the shared `facade` agent.
  Compose reads that profile through sessions
  (`saved_profile`) and gives to wiring, so that wiring never reads a CLI's history. Compose reads
  it only when wiring asks for it: a resume with the person's own `--agent`, `--profile` or
  `--mode` reads no session history.
- `formats.rs`: the CLIs' own text formats in one place: JSON with comments, shell words, TOML
  strings and inline values, the folder as Codex keys a project (`toml_folder`), and merging
  Facade Framework's settings into the person's. Facade Framework writes POSIX
  hook commands on Unix and for Claude Code on Windows, whose Git Bash takes `'C:\…'` words as
  they are. On Windows, Antigravity passes its hooks from `hooks.json` verbatim to cmd.exe. Facade Framework
  writes them as `[set "NAME=value" && ]…@"<program>" <word> …`.
  On Windows, Muse Code's hooks, Codex's hooks, the test CLI's session hook and Antigravity's title
  command use encoded UTF-16LE PowerShell scripts. The outer command has no quotes and passes
  through the CLI's shell intact. The scripts quote each argument as a literal and preserve
  Facade Framework's exit code.
- `compose.rs` builds the command line for a start or resume in this order.
  1. wiring gives the tools (`wire_managed`), and YOLO's run settings are merged into the wiring's;
  2. wiring has the CLI report its session, through its settings (`report_session`) or a hook,
     plugin or extension (`install_hook`);
  3. the command: the program, the resume arguments, the rule's `launch.args`, YOLO's arguments;
  4. wiring merges the tools' and YOLO's settings with the person's own (`merged_settings`);
  5. the tools' arguments, the merged settings, the hook's arguments (a resume puts them right
     after YOLO's), then the person's words. An option that takes every value up to the next option never comes right before the person's
     words: then it goes after them, before their `--`. The wiring names an option of its whose
     last occurrence wins (`last_wins`, Claude Code's `--mcp-config`); where the person's words
     give it too, the run's goes after theirs.

**Rule files.** `framework/rules/<cli>.json`, one per CLI. Unknown fields are refused. Patterns are
Rust regular expressions.

| Key | Says |
|---|---|
| `cli`, `display_name`, `program` | the name (same as the file), the name people know, the program on `PATH` |
| `order` | a unique non-negative integer giving the CLI's position in lists, lowest first |
| `test_only` | include the rule only in debug and measurement builds, after the shipping rules |
| `launch` | literal arguments after the program, and arguments and environment for an unattended run |
| `arguments` | how the CLI reads its arguments, the options that take no value (`flags`), the options whose help gives them several values, which take each argument up to the next option (`variadic`, SET-11), the options and keys Facade Framework sets itself, the options only a standalone launch takes (`standalone`), and the options that print and exit (`exits`) |
| `choices` | the arguments that give a model and an effort |
| `waits` | Selected text and optional following rows that identify a specific kind of wait |
| `sign_in` | A sign-in instruction and its expected emphasis |
| `dialogs` | Keyboard instructions and notices that identify the CLI's other dialogs: `controls`, `search_or_sign_in` and `list_controls` ([dialogs](#dialogs)) |
| `paste` | Direct typing delays, keyboard deletion units and Windows key records |
| `session` | `capture` (`session_start`, `launch` or `none`), the `resume` arguments with `${session_id}`, for `launch` the `new` arguments that give a new session the ID Facade Framework picks, the CLI's own options and subcommands that choose a session (`options`, `subcommands`), for `launch` the options a start may hold only with a session ID (`needs_id`), and how the CLI takes a start prompt (`prompt`) |
| `status` | how Facade Framework reads the CLI's state from its screen or a report's words |
| `provisioning` | the tools the CLI downloads at startup if they are missing, along with the notices that indicate when each download starts, succeeds or fails (MSG-28). Pi lists fd and ripgrep |
| `status_glyph` | the CLI's glyph for viewer titles once the CLI has reported its state. The `working` list holds one or more glyph frames, each shown for `frame_ms` milliseconds. The `resting` glyph is for Starting after a report, Idle, Just finished, Waiting for you and Error. Every glyph must be nonempty, and `frame_ms` must be positive |
| `ready_tools` | what to type so the CLI starts Facade Framework's tools before its first turn |
| `mcp` | the exact process chain to the CLI's native MCP host, the session key in MCP metadata or the relay environment, and whether a run gets its instructions from a hook or extension |
| `yolo` | `work` controls for native permissions, `startup` controls for unattended launches with YOLO on, optional `off_args` for explicit consent mode, and the trust question to answer |
| `console` | on Windows, for a CLI that reads console input records: `per_char_ms`, the wait before submission for each UTF-16 code unit, `records_above_bmp`, `line_break`, the key that puts a line break in the CLI's input (`shift_enter` or `alt_enter`), for a CLI whose Enter submits, and `burst_end_key`, a key that types nothing (`right`), pressed once after the text, for a CLI that holds fast typing as a paste burst and takes an Enter during it as a line break, and `narrow_selector`, for a CLI that draws an emoji with U+FE0F one column wide, one switch for the three things TERM-45 names: that width, clearing a character left after such an emoji, and keeping a flag's two letters in one cell |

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
Framework's and records that ID. One of `session.needs_id` without a session ID as its value, as
`--continue`, `--fork-session`, a bare `--resume` or a session's title, would open a session Facade
Framework cannot know, so the start is refused before the CLI runs, naming the option as the person
wrote it (LIFE-48). During a running session, the native shared hook can replace the launch ID
with an attributed `SessionStart` ID; launch validation remains unchanged.

**Adding a CLI.** Write `framework/rules/<cli>.json` with a matching `cli` and a free `order`.
The build discovers the file automatically. With a rule file alone, Facade Framework starts the CLI and reads its
screen, but gives it no tools and cannot resume it: its `session.capture` must be `none`. To give
it Facade Framework's tools, have it report its session or answer hooks, add its case in wiring. The entry
points are `wire_managed` and `reports_sessions` in `wiring/mod.rs`, its builder and `unwire` in
`run_tools.rs`, `install_hook` in `session_report.rs`, and the functions of `hook`.
Its session variables go in `SESSION_VARIABLES` in `sessions.rs`. The tests
read every rule file, so a release never carries one that fails its checks.

## Reference

### Interface

**daemon**
- `find(name) -> Result<Option<&'static Rule>, String>`, `rules()`: the rule a CLI name selects.
- `shipping_clis()` lists the built-in IDs in display order, excluding test rules. Settings use these IDs
  for icons. Test fixtures use them to disable all shipping CLIs or substitute test programs.
- `Rule`: the rule file as typed fields; `Rule::resume_args`, `Rule::remove_wiring_environment`.
  `Rule::check_managed_options` refuses a start's words, or the saved words a resume replays,
  that hold an option of the rule's `arguments.standalone`.
- `is_wiring_env_value(name, value) -> bool` says whether an environment value the wiring generated
  needs the person's original value restored when a child agent launches.
- `start_managed_launch_command(rule, words, session, server, environment, policy) -> CommandLine`
  builds the run's command line, environment, private files and plugin files. Its optional
  `project_entry` gives the daemon the configuration the CLI's runs share in the launch folder.
  `project_entry(cli, program, facade)` reconstructs that entry for daemon recovery;
  `session_project_entry(cli, facade)` supplies an independent shared native session hook.
  `resume_managed_launch_command(rule, id, words, session, server, environment, policy)` also
  names the session to resume and returns `None` for a CLI without session resume. `Tools` records
  whether the CLI has Facade Framework's tools or why they could not be given. `uses_run_credential` lets
  the daemon save the credential's digest when the resulting configuration carries it.
  Both use `wire_managed` to configure the CLI's connection to Facade API v1's MCP entry point.
  Each composes `launch_notes` from the options, environment, and configuration it added.
  The Daemon adds its file and environment changes and records confirmed startup answers.
  `CommandLine::launch_checks` validates the composed settings. The daemon then passes the resolved command
  to `LaunchChecks::check_program`, which applies CLI-specific refusal rules with Base's platform checks
  before launch files are written or the keeper starts the program (ARCH-6, START-21, START-30).
  These notes carry names and purposes so the Shell can display them without exposing credentials.
  `LaunchPolicy` carries the authenticated launch origin and the folder when YOLO is on.
- The `entries` module reads `clis` in `facade.json`. `entries::select` checks the exact entry key.
  A `program`/`command` conflict names the entry's `program` field and asks to remove `command`,
  keeping `program`. Its existing source location precedes the field path when available.
  `Entry::resolve_program` uses its effective environment and working folder.
  `Entry::resolve_program_from_login_shell` takes what the login shell reads when that
  environment came from it, so a program not on its PATH says so and then that hint. Either one
  names the missing program in the error's `program_not_on_path`. `Entry::launch_options`
  returns the literal arguments to save and replay, with their model and effort when known. Those
  values are separate from what a run adds for YOLO, session reporting and MCP.
  `Entry::choice_refusal` names every unsupported choice in MCP or command-line wording.
- `direct_command(rule: Option<&Rule>, program, env, cwd) -> Vec<String>`: what starts `program`,
  the file a start's command resolved to. On Windows, Pi's and Muse Code's installers' wrappers
  start the CLI's own program; everything else is as base's `programs::direct_command` has it.
- `console_typing(rule) -> Option<ConsoleTyping>`, for the typist: on Windows, for a CLI that reads
  console input records, the wait before submission for each UTF-16 code unit typed, whether
  characters above U+FFFF go as key-down records and the key a line break goes as.
- `on_windows() -> bool`, for the typist: whether CLIs draw through a Windows console here, which it hands to the
  readings that depend on it (MSG-34).
- `narrows_selector(rule) -> bool`, for the daemon's screens, and `narrows_selector_on(rule, windows)`:
  whether the screen of the rule's CLI counts columns as that CLI does, with U+FE0F narrow, the cell
  after such an emoji cleared and a flag in one cell, which holds only on Windows, for a rule whose
  `console` sets `narrow_selector` (TERM-45).
- `key_records_typing(rule) -> Option<ConsoleTyping>`, for the typist: on Windows, for a CLI whose rule sets
  `paste.key_records_on_windows`, the whole paste as key-down records, with no wait for each character; keys go
  as before (MSG-33).
- `drops_final_breaks(rule) -> bool` tells the typist whether to remove all trailing whitespace from a message if that
  whitespace includes a line break. It returns `true` only on Windows and only if the rule has a `console` section or
  sets `paste.drop_final_breaks_on_windows` to `true` (MSG-33).
- The dialog, input box, state, sessions and wiring functions listed under each child below.
- `AGY_PLUGIN_ROOT`, the workspace root in a run's folder that holds its Antigravity plugin, which
  preparation retires with the run and recovery checks to tell a run that used a plugin Facade
  Framework 0.0.1 placed.
- `managed_cli_for_project_guest(guest_cli)` and `project_guest_reply(cli, cwd, home)`: the managed
  CLI whose project relay can join as a Guest beside its run (Oh My Pi), and the diagnostic the
  relays log for such a Guest.
- `restore_config_environment(env)`: puts back the configuration folder that a Devin run an earlier
  build started replaced, in the environment a child launch from that run uses; runs now leave it
  as it is. It also removes a Copilot run's instructions directory for Shell child launches.
- `managed_instructions_from_hook(cli)` identifies the rules whose managed runs get their
  instructions from a hook, extension or CLI-specific instructions file.

**facade** (`facade hook …`, and finding the agent of a command's terminal)
- `hook`: what each CLI's hooks print and the keys their input uses, and `hook::title_command`,
  which runs the person's title command with the shell of the CLI that runs title hooks.
  `hook::RunStart::new` supplies the start hook's input, own session and instructions to
  `hook::run_start_output`.
- `session_from_hook`, `session_from_title`, `write_session_file`, `run_folder`,
  `INSTRUCTIONS_FILE`, `session_variable`, `SESSION_VARIABLES`.

**Scenario tests** (`framework/tests`): `session_variable`.

### Invariants

- A rule's `cli` is its file's name, and no two rules share a program.
- Grok Build, Kiro and Qoder use `grok`, `kiro-cli` and `qoder` as their built-in keys and programs.
- GitHub Copilot CLI uses `copilot` as its built-in key and program.
- A rule file is checked as it is read. If any file fails, every rule name fails in `find`. A
  start selects a configured entry. An entry with the `custom` type supplies its own program.
- No CLI name appears outside rules: what differs by CLI is in a rule file or behind a rules
  function that takes `cli`.
- Facade Framework only recognizes and changes entries it wrote itself, in any CLI's files.
- No `cfg` by system. What differs by system is data, chosen by `facade_base::system::SYSTEM` at
  run time: each CLI's hook form, `${folder_toml}`, console typing and the wrappers. On Unix,
  every command line, hook command, file and path is as it was before Windows.
- Copilot gets Facade Framework's server through `--additional-mcp-config`, its highest-priority MCP definition.
  It reads the managed instructions from the run's `copilot-instructions/.github/instructions/facade.instructions.md`.
  Its `COPILOT_CUSTOM_INSTRUCTIONS_DIRS` includes the person's directories followed by the run's directory.
  Child launches remove the source run's directory. The launch notes describe this wiring and report when
  `--disable-mcp-server` or Copilot's `settings.json` disables the server (START-5, START-34, START-57).
- Every read of a variable of a CLI's environment goes through `facade_base::system::env_var`
  (names without case on Windows), and the home folder the CLIs use is
  `facade_base::system::home_folder_in` (Unix `HOME`, Windows `USERPROFILE`).

### command_line

The parts of a CLI's command line that come from its rule and the person's settings: what YOLO
adds, the model and effort, the session a resume names, and the `clis` entries of `facade.json` (`command_line/`).

- **Owns:** the rule file's `yolo` and `choices` sections (`YoloRule`, `TrustQuestion`, `Choices`)
  and the `session.resume` placeholder `${session_id}`. It reads the `clis` table of
  `facade.json`, as `facade_base::settings` parsed it, into `Entry` values; it never writes it.
- **Keeps:**
  - A rule's `session.resume` names `${session_id}` exactly once and nothing else to fill in, so a
    resume puts the session ID in one place.
  - YOLO enables `work` controls. `startup` controls require YOLO and an unattended launch.
    A rule can specify `off_args` to select its normal approval mode explicitly.
    Rule options interpolate `${folder}` and `${folder_toml}`. The TOML value uses the
    resolved working folder, lowercased on Windows as Codex keys a project there.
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
  - To the rules layer: `YoloRule::check`, `args(folder)` and `settings(folder)`;
    `Choices::check`; `check_resume(resume)` and `resume_args(resume, session)`. `compose` puts
    the YOLO arguments and settings on a command line; `Rule::check` and `Rule::resume_args` call
    the rest.
  - To daemon (`command_line.rs`), the `entries` module, used to read `facade.json`'s CLIs:
    `entries::read(&Settings) -> Vec<Entry>` (built-ins first in rule order, then added CLIs in
    file order) and `entries::find(&[Entry], name)`. Daemon also uses the `Entry` fields
    `kind`, `program` and `args`, and these methods:
    - `display_name()`;
    - `takes("model" | "effort")`;
    - `choice_refusal(model, effort, by_model)`;
    - `choices(model, effort, words)`;
    - `environment(env)`, which fills each `${env:NAME}` from the start's environment;
    - `program_setting()` names the key read or the preferred key for an unset program;
    - `problems_with(env)`;
    - `listed(env)`.

    `Kind::rule()` gives the rule a built-in type runs by. `PROGRAM_TYPE` is `"custom"`.
  - To daemon (`agent/readiness.rs`): `TrustQuestion`, through `rule.yolo.question`. It is the
    screen question that a CLI with no other way to trust the folder shows, and Facade Framework answers it.

### dialogs

- A rule file's `dialogs` lists the CLI's own dialog controls and notices.
  Each case-insensitive expression matches a whole visible row after trimming spaces.
- `read_wait` reads every row of the screen. A specific wait takes precedence: the rule's `sign_in` and `waits`,
  then a screen that its `status` patterns read as `Blocked` ([state](#state)), whether or not the CLI sends
  reports (MSG-30).
  A `sign_in` notice counts anywhere on the screen when no message input is visible. When the input
  is visible, the notice counts only next to it (MSG-59).
  Check `controls` and `search_or_sign_in` in the last six nonblank rows.
  Adjacent rows can form a single instruction, except across a visible input cursor.
  Check `list_controls` on every row. Search results can push a list's keyboard instructions far up the screen. In a
  narrow terminal, the status line for a running shell command can also appear above the last six nonblank rows.
  If a list's keyboard instructions wrap across rows, they count only if they end in one of the last six nonblank rows.
  A verbatim copy in the transcript can also stop a send.
  The match holds delivery and can set the failure reason (MSG-30, MSG-59). It can also show
  Waiting for you (MSG-48) and pause the startup deadline (START-45). Native wait kinds take
  precedence. The patterns cannot choose a response or authorize a write.
- [Recordings](../../../framework/crates/rules/tests/dialogs/) include both dialogs and ordinary screens.
  See [Adding a dialog](../../../CONTRIBUTING.md#adding-a-dialog).

### input_box

The [input box reader](../../../framework/crates/rules/src/input_box.rs) finds the message input by what the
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

A box's own edges are not its text: the left text on its first row, and on every row the spaces and the left text's
characters that are neither letters nor digits at either end, as a right border repeats the left one. Spaces, line
feeds and presentation selectors are not visible characters. The [tests](../../../framework/crates/rules/tests/input_box.rs)
replay recorded boxes across wraps, folds and scrolling.

### state

Reads a CLI's screen for evidence of its state (`state.rs`). A rule can also have the daemon read a report's words.

- **Owns:** the mechanisms and patterns in `status` and the examples in `tests/state/<cli>.json`.
  [State boundaries](../../../framework/crates/rules/src/state/) locate the text needed by the
  transcript, background correction and turn error readers independently of delivery.
- **Keeps:** each reading uses logical lines. A soft wrap joins rows and a line break separates them.
  The message input and startup text can be found on a line that began above the screen.
  Its working, sign-in and permission cues require whole lines.
  `Page::matched` joins rows when text wraps at word boundaries. The reader uses it to match sign-in and
  approval cues when determining the CLI's state and to check patterns in `waits`.
- **Never does:** keep anything between readings, read the CLI's own reports, or write terminal input.
- **Interface:**
  - `read_state(rule, view) -> Option<ScreenState>`, where `ScreenState` is `Working`, `Idle`, `Blocked(BlockKind)` or `Error(words)`. The daemon's agent state calls it on each complete frame, but only while the selected evidence calls for a screen reading and never while the CLI is drawing a synchronized update. It is None when the rule has no `status` section, or when the screen shows nothing that section recognizes.
  - `still_starting(rule, view)` returns `true` if the frame shows that the CLI is still starting. This blocks
    message delivery regardless of the state the CLI reports (MSG-28). It returns `true` if the latest notice
    on the screen for any tool in `provisioning` indicates that the download is still in progress, even if the CLI
    reports Idle.
  - The `status` mechanisms:
    - `composer` (Devin, Grok Build, Kiro and Qoder) first finds the input's edge, for state only (MSG-48). `input_edge` finds it the same way for every CLI. With `framed`, as Devin and Grok Build have it, it is the lowest line that shows a frame's upper or lower edge and nothing else (`Page::frame_edge`), so Grok Build's margin of one or two columns, its rounded or square corners and Devin's title in the upper rule make no difference. Without it, as for Kiro and Qoder, it is the line with a prompt sign (`Page::prompt_sign`) that the cursor stands right of, on that line or on one that goes on from it. Both hide the cursor and keep it in their input. Kiro's rows of rules frame its notice that all tools are trusted, not its input. A `starting` line anywhere means that no input shows yet: Grok Build's shortcut to resume a session and its session spinner, Kiro's input while it initializes, Qoder's `Resuming session...`. Neither does one show over a dialog control. A working line on the edge or anywhere above it reads as `Working`: Kiro says in its empty input that it works, also once its answer has taken the place of its `Thinking...` line, and Grok Build 1.0.104 draws its `Help improve Grok` notice and the messages it has queued between the two, and otherwise the screen reads as `Idle`. Where no input shows, a sign-in or approval cue anywhere on the screen reads as `Blocked`. Native reports take precedence once received.
    - `turn_error` (OpenCode, over its input box): when a turn's model call failed, the error stands just over that turn's summary. It reads as `Error` with the CLI's words. A turn that produced words shows a rate in its summary, so it never reads as an error.
    - `background_correction` (Codex, around its input prompt): reads `Idle` when, over the prompt, a dim footer counts the commands still running in the background, drawn exactly as the CLI draws it or cut off at the screen's right edge, and over that stands the dim summary of a finished turn. The daemon uses this to correct Codex's `working` report regardless of the installed version.
    - `background_report` (Claude Code, in a report's words) gives the daemon a `background` pattern. A `working` report whose words match the pattern reads as `idle`.
    - `frame_transcript` (Muse Code, around its input frame): `Working` while the working line stands over the frame, with at most a usage warning or queued input between them. Right under the working line, Muse Code can hang a detail row that starts with `└`: a hook that runs, a running command's hint, or the start of the command's output, with indented rows of output under it. The working line still counts over that row; a `└` row under any other line, such as a tool's result row, does not make that line count. Muse Code can also hang indented rows right under its working line with no `└` over them, as the line that sums up what it is thinking about; the working line counts over those too (MSG-48). Where the screen is narrower than the working line, Muse Code cuts it at the right edge; a line cut after its time still counts. Where a running command's line is wider than the screen even with its words shortened, Muse Code squeezes out the mark at its start; the line still counts while it starts with a word, ends with its time in parentheses and `esc to interrupt)`, and reaches the screen's right edge. An answer starts with the same mark drawn bold, and never counts. A usage warning wider than the screen counts with every row the CLI wrapped it onto: each line under it that starts with the word that did not fit on the line above. Queued input is never such a row. `Idle` under the CLI's header, a question it answered, the end of an earlier conversation, or the bottom border of a card it printed into the conversation, as `/usage` does over a live input box (MSG-48). The reader skips indented text and blank paragraph breaks when it looks for the answer marker. An answer taller than the screen leaves only its indented lines over the frame, its marker scrolled away; with no working line over the frame, that reads as `Idle`. Where no frame is drawn, `Blocked(Auth)` while all of its sign-in choices show, and `Blocked(Permission)` while its question about trusting the workspace shows. Part of a frame on the screen reads as None. Muse Code reports an answer that asks the person something as a question, although its turn has ended. With `answers_ask`, the actor can settle that report when a complete later frame redraws the ordinary composer.
  - To check rule files, the layer reads `COUNT` (`${count}`) and `PLURAL` (`${s}`): a footer must contain `COUNT` exactly once, and no placeholder other than these two.

### sessions

Which session a run is in, how a CLI reports it to MCP, and which saved sessions can continue from
a folder (`sessions.rs` and `sessions/history/`).

- **Owns:** the format of a run's session file, `<run folder>/session`. It holds a session ID and a newline. For a CLI that says where it saves the session, a second line follows with that file's absolute path and a newline. An empty file means no session is selected. A file over 4 KiB is unreadable. It also owns the session variables and run-specific environment keys, including `CLAUDE_CODE_SESSION_ID`, `CODEX_THREAD_ID` and `PI_SESSION_FILE`.
- **Keeps:**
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
  - A session ID uses the CLI's native spelling. UUIDs are lowercase. OpenCode uses `ses_` followed by 1 to 64 letters and digits, Kiro V3 uses `sess_` followed by a lowercase UUID, and Devin names a session with lowercase words joined by hyphens, such as `pickled-fighter`, at most 64 characters.
  - A session counts only once it is saved. If the file names a path that does not exist yet, it reads as no session, so a session the CLI has not saved cannot be resumed. This holds for every CLI.
  - A write goes to a temporary file that only its owner can read (base's `files::private_options`). The file is synced, then renamed over the session file, so a reader sees the old file or the new one, never part of either; the folder is synced through `files::sync_folder`.
  - On Windows a session variable's name is compared without case.
  - The run's folder is never created, so a late hook from a removed run writes nothing.
  - "Which CLI variables must not carry into a new agent" has no other owner in framework: these variables together with `Rule::remove_wiring_environment`.
- **Never does:** create or remove run folders; handle Facade Framework's own `FACADE_*` variables or terminal variables (the daemon owns those); decide when a session is resumed.
- **Interface:**
  - `facade hook` (`hooks.rs`):
    - `session_from_hook(input) -> Option<Option<Reported>>` reads a `SessionStart` hook's `session_id` and `transcript_path`. `session_from_title(input)` reads the `conversation_id` in Antigravity's title input. For both, `Some(None)` means no session is selected and `None` means leave the file alone.
    - `session_from_prompt(cli, input) -> Option<Reported>` reads the main conversation's ID and transcript path from Qoder's `UserPromptSubmit` hook.
    - The reported session is then written with `write_session_file`.
    - `run_folder(runs, agent)` finds the agent's single run folder. `SESSION_FILE` checks the file name it is given.
    - `session_variable(cli)` finds the hook's own session.
  - `facade` commands (`daemon_client.rs`): `SESSION_VARIABLES` names the sessions of the terminal a command runs in.
  - The daemon:
    - Run preparation finds the file with `run_folder` and `SESSION_FILE`, and writes the session a resume continues with `write_session_file(path, Some(&Reported::saved(id)))`. `WriteFailure::NotWritten` fails the start; `NotDurable` is logged.
    - It reads the file back with `read_session_file(path) -> SessionFile`, which is `Session(id)`, `NoSession`, `Missing` or `Unreadable(why)`.
    - It drops `is_session_variable(name)` variables from a new agent's environment.
    - The store keeps a stored session only if `parse_session_id` gives it back unchanged.
    - `list_sessions(rule: &Rule, folder: &Path, environment: &BTreeMap<String, String>, args: &[String])
      -> Result<Vec<SavedSession>, ErrorBody>` reads the selected CLI's history.
      Each result has a session ID, folder and optional title and activity time. The daemon checks
      which sessions are in use and projects the resume targets for all entry points.
    - `session_for_id(rule: &Rule, folder: &Path, environment: &BTreeMap<String, String>, args: &[String],
      id: &str, report: Option<&Path>) -> Result<Option<SavedSession>, ErrorBody>` finds the full
      canonical ID in the same native history. The daemon supplies the run's launch context and
      optional session report file on the machine that holds the record. A matching report can
      locate the original Claude Code, Codex, Pi, Qoder or Oh My Pi transcript. The same native eligibility checks
      apply, and the supplied launch context is used when the report cannot locate a session.
    - Copilot uses `--config-dir`, `COPILOT_HOME` or the default `.copilot` directory in that
      order. The session directory and `workspace.yaml` must agree on the exact UUID, the
      workspace must match the launch folder, and the journal must show a persisted visible
      primary user message. The session-start hook supplies the live ID.
    - `session_evidence(rule: &Rule, recorded: &str, relay_env: &BTreeMap<String, String>,
      call_meta: Option<&serde_json::Value>) -> bool` compares the run's saved session to the
      evidence its CLI supplies. The daemon verifies which current run the operating system's
      relay process belongs to before relying on that comparison.
  - Test package: `session_variable(cli)` in `tests/guests.rs` and `tests/mcp.rs`.

### wiring

`src/wiring/` builds the configuration a run's CLI uses to get Facade Framework's tools and report its
session. It also defines the formats of Facade Framework's hooks.

- **Owns:** the knowledge of each CLI's entry points, chosen by rule name: how it takes an MCP server (a file or `-c`
  overrides for the run alone, inline settings, an extension, for Antigravity a plugin in an
  additional workspace root of the run's own folder, or for Devin, Grok Build and Kiro an entry the runs in
  a folder share in a project file); how it approves one server's tools; where it
  reads its user and project settings; how it reports its session (a session-start hook, a title command, a
  plugin, an extension, or for the test CLI a variable); the files a run's folder holds for it (the server
  settings and the instructions at `INSTRUCTIONS_FILE`) and each CLI's
  hook input keys and hook output format.
- **Keeps:**
  - Managed wiring puts `ManagedServer.args` into the run's MCP server arguments. The daemon
    supplies `--run-credential` with the token for that run. The wiring's debug output omits the
    command, environment and file contents.
  - Managed instructions reach Muse Code through the run's own SessionStart hook, Pi through
    its run extension, and Antigravity through its PreInvocation hook. Other managed clients
    receive instructions from the MCP server. The Pi run extension registers its tools with
    deferred exposure. The person's Pi configuration governs exposure for their own entries.
  - Facade Framework reads and changes only entries it wrote. A server is Facade Framework's when its program is `facade-mcp`, whatever its
    arguments; a hook when its command is `facade hook …` for that CLI; a whole file when it starts with Facade Framework's
    marker line. An Antigravity workspace plugin Facade Framework 0.0.1 placed has a private ownership record, by which the daemon still removes it.
  - A server named `facade` that runs a different program takes precedence, and the reason goes
    back as `Tools::NotGiven`. Codex checks its base configuration, the selected profile, and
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
  - The daemon writes managed settings into the run's folder and retires the private Antigravity
    plugin with its run. Under the plugin lock, it removes a workspace plugin Facade Framework 0.0.1
    placed after the last run that uses it.
  - `remove_wiring_environment` takes the run's tools and session-reporting entries out of the
    environment Facade Framework uses to start another agent. It also removes Facade Framework's old OpenCode skill
    path from inherited inline configuration.
  - A run that replaces OpenCode's inline configuration saves the original value in its private
    run folder. `FACADE_LAUNCH_ENV` carries a short reference and a fingerprint for a child launch.
    A run without that record uses legacy cleanup, which removes the old tool allowance and
    leaves the native permission list intact. A child launch that cannot read the saved value
    keeps the inherited one for the same cleanup, and the daemon logs it.
  - Codex's session-start hook is trusted under its synthetic session-flags layer: `/<session-flags>/config.toml`
    on Unix and `C:\<session-flags>\config.toml` on Windows, with a literal `C:` regardless of the run's drive.
    Hooks already in `hooks.json` keep Codex's one-time review.
  - Each hook command is written in a form its CLI hands intact to the program that runs it
    (`formats::facade_hook`). The supported forms include encoded PowerShell for Codex and
    Muse Code, POSIX and cmd.exe, with either `facade` or `facade.exe` as the program.
  - Muse Code runs hooks without the run's environment. Facade Framework includes the run's
    `FACADE_AGENT` and `FACADE_HOME` in its `instructions`, `session-start` and `approve` hooks.
  - On Windows, the person's own Antigravity title command, when enabled, goes into Facade Framework's
    encoded title command as one literal argument. A command with a double quote, CR or LF
    stays as it is. As with settings Facade Framework cannot read, Facade Framework adds nothing to the run's settings
    and the run reports no session that way. `facade hook title` runs a merged title command with
    Antigravity's title input through `/bin/sh -c` on Unix and `cmd.exe /d /s /c` on Windows.
  - On Windows Claude Code keys a project in `.claude.json` by its folder with forward slashes,
    and conflicts use the same spelling.
  - Grok Build's `.grok/hooks/facade.json` invokes `facade hook session-start --cli grok`.
    The whole JSON entry contains no run ID, session path or credential. `FACADE_AGENT` selects a
    candidate; the hook verifies the nearest Grok process against the active run's PID and birth
    before updating the existing session file (LIFE-48). The MCP and hook entries are held separately,
    so a conflict in one does not overwrite the other or the person's content.
  - No entry names the daemon's socket. The server finds it from its Facade home; `FACADE_HOME` is written where the
    home is not the default.
- Rules builds configuration in memory and locates the files it reads from the environment and
  folders the caller supplies.
- **Interface:**
  - `wire_managed(cli, &ManagedServer, env)` builds the wiring, tools disposition and
    credential flag for both start and resume. The rest of composition uses
    `report_session(cli, &mut Wiring, &SessionReport, server) -> bool`,
    `install_hook(rule, words, &SessionReport, &Wiring, env) -> Option<Hooked>`,
    `merged_settings(rule, &Wiring, words, cwd, env) -> MergedSettings`, and the `Wiring`, `Hooked` and
    `MergedSettings` values they pass. For `lib.rs`: `reports_sessions(cli)`, which checks a rule's session capture,
    and `remove_wiring_environment(cli, env)`, behind `Rule::remove_wiring_environment`.
  - Daemon run preparation supplies `ManagedServer` (the `Server` configuration and this run's
    MCP arguments) and `SessionReport` (`facade`, session file, cwd). It writes and cleans up
    Antigravity's run plugin in the run's folder with `isolate_agy_plugin`, and removes a workspace
    plugin Facade Framework 0.0.1 placed using `uses_folder_plugin(cli)`, `PLUGIN_FOLDER` and
    `PLUGIN_MEMBERS`.
  - `project_entry(cli, program, facade) -> Option<ProjectEntry>`: the shared `facade` server in
    Devin's or Grok Build's MCP file or Kiro's profile. `session_project_entry(cli, facade)`
    supplies Grok's independent native hook. Recovery counts each file again. `ProjectEntry`
    names the file, whether it is a session hook (`is_session_hook`) and its format (`EntryFormat`: `Json` for
    `mcpServers.facade` in a plain JSON object written back whole, `Toml` for a
    `[mcp_servers.facade]` table appended to a TOML file as a block of text) and says how the entry
    goes into and out of its bytes (`add`, `is_in`, `take_out`); the daemon keeps the file. The TOML
    entry is the table of Facade's values however the file lays it out, since the CLI may save the
    file again in a layout of its own while runs use it, as Grok Build saves its settings to
    `~/.grok/config.toml`, the project file of a run in the home folder. It comes out as it went in,
    or, where the CLI saved the file again, as that table alone (`toml_edit`): the other settings
    stay as the CLI laid them out, though comments just above the table go with it and line breaks
    are written as `\n`.
  - `guest_entry_serves_run` tells the daemon whether a configured guest server can serve a managed run.
  - `facade hook` uses `run_start_output`, `approval_output`, `empty_output`, `is_run_own_session` and
    `BACKGROUND_JOB_VARIABLE`. A run reads its instructions from `INSTRUCTIONS_FILE`.
    `approval_output` uses `block_output` to guard against a conflicting server.
  - On launch, `settings` filters out old Facade guest hooks in Muse Code settings (START-29).
    `conflicts` recognizes Pi's old Facade guest extension by its first line (START-32).
    Both leave the person's files unchanged.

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
Qoder takes a session MCP file and a settings overlay with `SessionStart` and `UserPromptSubmit` hooks.
Qoder can fire `SessionStart` before a person trusts a new folder. The first prompt after trust reports the
session in that case. Qoder starts a session on `auto` when `--model` names a model it does not list,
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
source. Devin 3000 keeps its sessions in
`devin/cli/sessions.db` under its data folder; the catalog reads it there, else `devin/sessions.db`. A
child Facade Framework agent keeps the person's own configuration folder; one started from a run an
earlier build started gets it back (`restore_config_environment`). Oh My Pi takes a local plugin, a settings overlay for the managed tool approvals,
and an extension that reports session and turn changes. The extension quiets successful connection
notices for the managed server. OMP keeps its own tool command notifications and shows connection
failures. The overlay runs MCP servers inside the managed OMP process with `mcp.shared: false`
and keeps that run's MCP servers alive while idle with `mcp.idleStopMinutes: 0`. It stages long
pastes in the editor as attachments, turns off OMP and marketplace updates for unattended
launches, and disables the `facade` server imported from `.codex/config.toml` as described above.
Oh My Pi selects its input layout from its settings.
Kiro starts as `kiro-cli chat --v3`. Managed runs select `--agent facade` and share
`.kiro/agents/facade.json` in the starting folder. The relay's MCP instructions reach the model,
and `facade hook session-start` reports the session using `FACADE_AGENT`. A saved `facade` or
legacy `facade-<16 hex>` session can resume with the shared agent (START-60). A native profile
chosen by the person keeps its own configuration and tools.

`mod.rs` selects the wiring for each CLI. `servers` and `run_tools` build the run's server entry
and tool configuration. A server entry with no run identity gets its credential through
`FACADE_RUN_TOKEN` (SEC-21, SEC-42, SEC-43). `servers` builds the shell launcher for
Antigravity's private plugin and for Unix shared entries. `ProjectEntry::shared` points Windows
shared entries for Devin, Grok Build and Kiro directly at the relay. It also recognizes their
0.0.3 PowerShell form from this Facade home.
`project_entry` defines the JSON and TOML merge formats, Kiro's and Grok's whole JSON files and the
project's file check as a launch is composed (`ProjectEntry::checked_in`). A session-hook entry
has its own conflict and symbolic-link reasons, without changing existing MCP or Kiro wording.
`conflicts` checks for the person's
own `facade` server. `settings` merges the person's Antigravity `--settings` and Muse Code
`-c hooks=` with the run's settings. `session_report` builds session-reporting hooks, `plugin`
builds the Antigravity run's plugin, `devin` and `grok` those CLIs' settings, project entries and
import checks, and `config_files` locates a CLI's settings. `hook` defines the inputs and outputs
of hooks.

### Change guide

- **A new CLI or a changed one.** Follow "Adding a CLI" in [How it works](#how-it-works). A CLI's recorded screens for
  the state readers are in `framework/crates/rules/tests/state/<cli>.json`.
  Dialog and message box evidence are tested in `tests/dialogs.rs` and `tests/input_box.rs` in the same crate.
- **Tests.** `cargo test --locked -p facade-rules` from `framework/`, at least `--test input` and `--test state`; the
  tests read every rule file. A change to launch composition also runs the scenarios that start the test CLI, and a
  change that affects a real CLI needs real-CLI acceptance as [acceptance](../quality/acceptance.md) describes.
- **Docs.** The [startup spec](../spec/startup.md) for how each CLI starts and gets its tools, the
  [messaging spec](../spec/messaging.md) for delivery, and this page or [rules: input](rules-input.md) for the
  readers.

Read the code in this order:

1. `lib.rs`: `Rule`, `find`, and the checks.
2. `compose.rs` puts the whole command line in order in `start_managed_launch_command`.
3. `wiring/mod.rs`, then `wiring/run_tools.rs`: what each CLI is given for a run.
4. `dialogs.rs` for `read_wait` and `input_box.rs` for `Shape` and `new_symbol`.
5. `args.rs`: `Reader`, then `problems`.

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
