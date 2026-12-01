# Rules

What Facade Framework knows about each CLI it starts by name: the program and its arguments, how the CLI
keeps, reports and resumes sessions, how it draws its input, how it shows or reports its state,
and how Facade Framework's tools and hooks enter it. The daemon and `facade` ask Rules for CLI-specific details. Crate
`facade-rules`, folder `framework/crates/rules/`, rule
files in `framework/rules/`. It is a library; it starts no program.

## Owns

- The rule files `framework/rules/<cli>.json`, built into the program with `include_str!` and read once,
  on first use, into a `LazyLock`. `fake.json`, the test CLI's rule, is built into debug builds
  only.
- What each CLI's own files look like where Facade Framework reads or writes them: its MCP settings,
  hook settings, plugin and extension files.
- The variables in which each CLI names its session or marks its runs.
- The format of a run's session file.

## Keeps

- A rule's `cli` is its file's name, and no two rules share a program.
- Cursor, Kiro and Qoder use `agent`, `kiro-cli` and `qoder` as their built-in keys and programs.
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
  The launch notes describe Copilot's default filtering of MCP server instructions. They also report when the native
  `--disable-mcp-server` option or Copilot's `settings.json` disables this server.
- Every read of a variable of a CLI's environment goes through `facade_base::system::env_var`
  (names without case on Windows), and the home folder the CLIs use is
  `facade_base::system::home_folder_in` (Unix `HOME`, Windows `USERPROFILE`).

## Never does

- Connects to the daemon or holds runtime state.
- Starts a CLI, or decides when to type: it says what to type and what the screen shows.
- Chooses Facade Framework's own paths: the run's folder and its session file are given by the caller.

## Interface

**daemon**
- `find(name) -> Result<Option<&'static Rule>, String>`, `rules()`: the rule a CLI name selects.
- `Rule`: the rule file as typed fields; `Rule::resume_args`, `Rule::remove_wiring_environment`.
  `Rule::check_managed_options` refuses a start's words, or the saved words a resume replays,
  that hold an option of the rule's `arguments.standalone`.
- `is_wiring_env_value(name, value) -> bool` says whether an environment value the wiring generated
  needs the person's original value restored when a child agent launches.
- `start_managed_launch_command(rule, words, session, server, environment, policy) -> CommandLine`
  builds the run's command line, environment, private files and plugin files. Its optional
  `workspace_file` gives the daemon a path relative to the launch folder and the contents
  of one run-owned native configuration. It may reference the private files.
  `config_links` describes aliases in the private run folder that retain existing configuration
  entries when a CLI needs a separate configuration root.
  `resume_managed_launch_command(rule, id, words, session, server, environment, policy)` also
  names the session to resume and returns `None` for a CLI without session resume. `Tools` records
  whether the CLI has Facade Framework's tools or why they could not be given. `uses_run_credential` lets
  the daemon save the credential's digest when the resulting configuration carries it.
  Both use `wire_managed` to configure the CLI's connection to Facade API v1's MCP entry point.
  Each composes `launch_notes` from the options, environment, and configuration it added.
  The Daemon adds its file and environment changes and records confirmed startup answers.
  These notes carry names and purposes so the Shell can display them without exposing credentials.
  `LaunchPolicy` carries the authenticated launch origin and the folder when YOLO is on.
- The `entries` module reads `clis` in `facade.json`. `entries::select` checks the exact entry key.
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
- The input, state, sessions and wiring functions listed under each child below.
- `AGY_PLUGIN_ROOT`, the workspace root in a run's folder that holds its Antigravity plugin, which
  preparation retires with the run and recovery checks to tell a run that used a plugin Facade
  Framework 0.0.1 placed.
- `managed_cli_for_project_guest(guest_cli)` and `project_guest_reply(cli, cwd, home)`: the managed
  CLI whose project relay can join as a Guest beside its run (Oh My Pi), and the diagnostic the
  relays log for such a Guest.
- `restore_config_environment(env)`: puts back the configuration folder a Devin run replaced, in
  the environment a child launch from that run uses. Shell uses it too.
- `session_meta_keys`: the keys in which CLI tool calls name their sessions.
- `managed_instructions_from_hook(cli)` identifies the rules whose managed runs get their
  instructions from a hook or extension.

**facade** (`facade hook …`, and finding the agent of a command's terminal)
- `hook`: what each CLI's hooks print and the keys their input uses, and `hook::title_command`,
  which runs the person's title command with the shell of the CLI that runs title hooks.
  `hook::RunStart::new` supplies the start hook's input, own session and instructions to
  `hook::run_start_output`.
- `session_from_hook`, `session_from_title`, `write_session_file`, `run_folder`,
  `INSTRUCTIONS_FILE`, `session_variable`, `SESSION_VARIABLES`.

**Scenario tests** (`framework/tests`): `session_variable`.

## Depends on

- `facade-base` provides `settings` for reading `facade.json`. The `daemon` module provides
  `InputMechanism`, `InputInfo`, `InputState`, `HiddenRows` and `is_session_id`. The Antigravity
  plugin uses `version()`. Rules uses `system` (`SYSTEM`, `env_var`, `home_folder_in`),
  `programs` (`direct_command`, `on_path`) and `files` (`private_options`, `is_private`,
  `sync_folder`), and `base64` for encoded PowerShell hooks.
- `facade-screen`: `ScreenView` and its cells, which the input and state readers read.
- serde, serde_json, regex, toml, sha2, unicode-width and rusqlite for CLI session indexes.

## Inside

The layer holds the rule-file format and the one step that needs two children: putting a run's
command line together. The children never use each other. They may use the layer's rule types,
`args`, `formats`, `config_dirs`, `find`, `rules` and `FILES`, read only.

- `lib.rs`: `Rule` and the type of each section, `parse` and the checks. Each section checks
  itself (`InputRule`, `PasteRule`, `Frame`, `Editor`, `EditorComposer`, `StatusGlyph`, and the state mechanisms
  that read the screen). `Rule` returns the first problem and names the file. Also `find`, `rules`,
  the MCP keys and `console_typing`. Every child's public items are re-exported at the crate root.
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
  Cursor's `-H` and `-e` take the rest of their short-option run as the header or endpoint value.
- `config_dirs.rs`: the folders where CLIs keep their own configuration, for the children that
  read it there: Copilot's, Qoder's, Kiro's and Devin's, where sessions finds their history and
  wiring their settings, and the user configuration folder (`config_home`). A resume of Kiro has
  the profile Kiro saved with the session, which compose reads through sessions
  (`saved_profile`) and gives to wiring, so that wiring never reads a CLI's history.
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
| `launch` | literal arguments after the program, and arguments and environment for an unattended run |
| `arguments` | how the CLI reads its arguments, the options and keys Facade Framework sets itself, the options only a standalone launch takes (`standalone`), and the options that print and exit (`exits`) |
| `choices` | the arguments that give a model and an effort |
| `input` | the layout of the input box: `frame`, `prompt`, `editor`, `box` or `prompt_row`, with the glyphs, footer segments and rows its reader looks for |
| `paste` | the settle time, submission key policy, time to show an empty input after submission, and visible controls and placeholders for a pasted message |
| `session` | `capture` (`session_start` or `none`) and the `resume` arguments with `${session_id}` |
| `status` | how Facade Framework reads the CLI's state from its screen or a report's words |
| `status_glyph` | the CLI's glyph for viewer titles once the CLI has reported its state. The `working` list holds one or more glyph frames, each shown for `frame_ms` milliseconds. The `resting` glyph is for Starting after a report, Idle, Just done, Waiting for you and Error. Every glyph must be nonempty, and `frame_ms` must be positive |
| `ready_tools` | what to type so the CLI starts Facade Framework's tools before its first turn |
| `mcp` | the exact process chain to the CLI's native MCP host, the session key in MCP metadata or the relay environment, and whether a run gets its instructions from a hook or extension |
| `yolo` | `work` controls for native permissions, `startup` controls for unattended launches with YOLO on, optional `off_args` for explicit consent mode, and the trust question to answer |
| `console` | on Windows, for a CLI that reads console input records: `per_char_ms`, the wait before submission for each UTF-16 code unit, `records_above_bmp`, and `line_break`, the key that puts a line break in the CLI's input, for a CLI whose Enter submits |

**Adding a CLI.** Write `framework/rules/<cli>.json` and add it to `FILES` in `lib.rs`; its place there
is its place in `facade`'s lists. With a rule file alone, Facade Framework starts the CLI and reads its
screen, but gives it no tools and cannot resume it: its `session.capture` must be `none`. To give
it Facade Framework's tools, have it report its session or answer hooks, add its case in wiring. The entry
points are `wire_managed` and `reports_sessions` in `wiring/mod.rs`, its builder and `unwire` in
`run_tools.rs`, `install_hook` in `session_report.rs`, and the functions of `hook`.
Its session variables go in `SESSION_VARIABLES` in `sessions.rs`. The tests
read every rule file, so a release never carries one that fails its checks.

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
    that entry unavailable, and its problem names the setting path, never the value written.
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

### input

Reads a CLI's input box from its screen, tells a pasted message's own draft from anything else in it, and says what a probe's space and Backspace did to the box (`input/mod.rs`, `input/paste.rs`, `input/probe.rs`).

- **Owns:** nothing. It reads the `input` and `paste` sections of a CLI's rule, and a screen view the caller gives it.
- **Keeps:**
  - Ordinary readings use the screen's cells, their dim, inverse and colored marks, the cursor,
    and an open synchronized update. For automatic delivery the daemon also supplies whether the
    input is untouched.
  - Each mechanism (`frame`, `prompt`, `editor`, `box`, `prompt_row`) knows only the layout its CLI was recorded drawing. Any other screen reads `unknown`, or `interaction` when one of the rule's menus or questions shows.
  - Menu patterns match logical lines. Terminal-wrapped rows are joined before matching, and
    regular expressions see the lines without trailing ASCII spaces. Patterns for exact text
    can also account for continuation indentation the CLI draws itself. Leading columns,
    adjacency and hint ranges distinguish native menus from composer text.
  - Claude's theme chooser shows its heading, the `/theme` help and a selected native theme.
    Its Select model menu shows the heading and the footer for using the model in this session,
    saving the choice or cancelling.
    Kiro shows a login question with a selected Yes or No. Cursor shows its login hint below the
    splash title or version. Those login notices also report authentication waits.
    Kiro trust and Devin's `✱` trust question are also interactions. Devin's startup theme choice
    reads as an interaction when its question and confirmation footer are visible.
    Antigravity's Switch Model panel is an interaction when its heading and keyboard footer appear.
    Muse Code's Choose model panel is an interaction while its heading and confirmation footer show.
    Copilot's session model chooser and Oh My Pi's Models chooser match their headings and
    keyboard footers. Oh My Pi's footer can end with an ellipsis in a narrow terminal.
    Pi recognizes an empty model chooser by its no-results message and cancel instructions.
    Its legacy hooks migration waits for a key after the migration warning. Devin's model chooser
    matches its search prompt and confirmation footer.
    Cursor keeps its composer visible above the Available models pane.
    Its menu sets `below_prompt` so a matching pane below a readable prompt takes input.
    Kiro's option menus read as interactions by the footer below their selected `❯` row, so its
    trust-all-tools warning does at any window height.
    When the workspace trust heading scrolls away, the selected workspace choice and the nearby
    `esc to exit` footer identify the question.
  - Frame, editor and prompt rules use a `scrolled` object that identifies the scroll layout by `position`.
    For `rows` (Muse Code and Antigravity), one capture in each pattern counts the hidden rows
    from separate marker rows inside the frame. For `rules` (Claude Code and Pi), the patterns
    capture counts from the upper and lower border rules. A frame with a marked upper rule can
    start on a continuation row. A mark without a number counts as one: Pi draws its status on the
    upper rule, before the count, and leaves the count out where both do not fit.
  - Where the screen has no room for Pi's whole `editor`, as queued messages take it or the window is
    small, Pi cuts the editor short: it keeps the cursor's row and leaves out the lower rule first,
    then the upper rule and the rows under it. The reader then takes the rows up to the cursor that
    are the editor's however much was cut (`least_rows`, a rule among them included) as a draft, and
    nothing as empty. The cursor has to be Pi's own, behind the text, over Pi's footer, the lower
    rule or the screen's end, and no menu shows. Without the upper rule among those rows, rows may
    be out of sight above: `InputLine::cut` says so, and `BoxReading::draft_hidden` counts one row
    there for telling a message's own draft. `hidden` stays empty, as Pi marks nothing.
  - Pi asks some questions with an editor of its own, between two rules like its input's. Such an
    editor is an interaction, never an input. `question` describes the row of `keys` that stands under
    it. Where the keys are out of sight, the rule over the question (`top`), a blank row, the question
    and a blank row over the editor tell it: an interaction where the footer's `footer_rows` are cut
    as well, as Pi cuts its footer first, and unknown over a whole footer, never usable. Over a whole
    footer, an extension's rows or a footer of more rows may have taken the keys' place, and Pi's own
    input can stand under such rows too.
  - Muse Code's frame also scrolls without a mark (`scrolls_unmarked`), its prompt row with the
    draft's first rows. A frame without its prompt row is then a draft cut above, as Pi's cut editor
    is, where it ends in the cursor's row, behind the text, and no menu shows.
  - Frames can specify an indent and a second prompt glyph. Cursor and Kiro anchor their prompt
    rows at the cursor and read wrapped rows using that prompt's margin.
  - Cursor's dim placeholder can include a right-aligned `ctrl+c to stop` hint while the
    composer is empty. The input reader checks for dim text at the input start and checks
    for live menus.
  - Copilot's complete editor can show `Working`, `Executing` or `Running`. Its native pulse rotates
    through ●, ◉, ◎ and ○. The footer requires `ctrl+c interrupt`. Before that hint Copilot can
    draw an integer byte count with or without `B`, a size with a binary unit, or no count. It can
    leave extra spaces before the interrupt hint.
  - Kiro's initialization hint keeps automatic input unavailable. Its colored Working and ready
    hints use the reversible space probe to distinguish a usable composer from a draft. A fresh
    drawing of the native Working hint after Enter can confirm that the CLI cleared the submitted
    draft, even as the elapsed time in the hint changes.
  - Devin uses `❭` inside its two-rule frame. Qoder sets `hidden_cursor_in_frame` and can use
    the hidden terminal cursor without an inverse cell when its position is inside the complete
    input frame, at or after the input column. Both colored hints still need the reversible
    space probe to distinguish them from a draft.
    Claude Code uses the same complete-frame check when losing focus removes its inverted cell.
    Its hardware cursor stays hidden and moves with the input caret. With `menus_overlay_frame`,
    a recognized menu takes precedence over a frame behind it while the cursor remains hidden.
  - Qoder's terminal setup reads as an interaction for either selected choice when the
    `↑↓ navigate · Enter select` footer follows within three rows.
  - Qoder's `waiting_above` matches its resume spinner, divider and mode strip on consecutive
    physical rows immediately above the input frame. While they show, an empty or uncertain input
    reads `unknown` without a Space probe. A recognized draft still reads `draft`.
  - Cursor and Kiro set `drawn_cursor` on their prompt-row rules. While the terminal cursor is
    hidden, a single inverse cell at or after the input start of a prompt row or one of its
    wrapped rows supplies the cursor position for the input reading and the space probe. With zero
    or several such cells, the rule checks for a menu. A visible terminal cursor supplies its own
    position. Kiro's drawn cursor appears inside the synchronized composer update. The hidden
    terminal cursor moves after the update closes.
    After focus loss, Cursor can redraw without that inverse cell. `cursorless_composer` reads
    the prompt in the complete colored box above the footer rows and uses the dim native
    hint to recognize an empty input. Its `caret_below` counts the rows from the box's last row
    to the parked caret at the start of a blank row, right under `footer_rows` dim rows whose text
    starts at `footer_column`; the rows between the box and the footer are blank. Cursor's are 4,
    2 and 2. The rule needs `drawn_cursor`, and at least one footer row under the box. The box supplies the input start for reading text. A
    probe or draft cleanup still requires a drawn caret.
    For an input row that may hold a hint or draft, the redraw check covers every drawn cell
    on the input row, including the prompt itself. A framed input must still have both borders.
  - Cursor's live trust question reads `interaction` when the boxed selected option (`[a]`, `[w]`,
    or `[q]`) has the key help within four rows below it. Once answered, the box loses the
    selection marker and key help. The input box below it can then read `usable` or `draft`.
  - Cursor's boxed `MCP Server Approval Required` question on resume reads `interaction` with
    `[a]`, `[c]`, or `[q]` selected. Its title and active key help report a permission wait.
    Cursor's command execution and sandbox network choices match each heading and the same key help.
  - Cursor's `Run this MCP tool?` question reads `interaction` when the selected `Run (once)`
    option and the `Allowlist MCP Tool` option follow. Its approval caption near the bottom
    reports `Blocked(Permission)` while the composer is absent.
  - Oh My Pi's default Band has a colored status row above its `╰─ ` prompt. With a visible
    terminal cursor in that input, the colored three-column margin bounds the draft, including
    blank continuation rows. Box frames its input beneath a status row in the top border.
    Borderless, Rule, Claude, Rail and Field show their status under the editor. Each layout
    separates the editor's gutter and border from draft text. The editor rule's `composer` names
    their glyphs. For Box: `framed_status`, the upper border; `frame.side`, which starts each row
    over the last, and `frame.edges`, which may end them in the last column; and `frame.corner`,
    which ends the last row, whose start is the band's `prompt`. For the rest: the `footer`; the
    `rule` glyph, a row of which, like a blank row, may close the editor over the footer, and one of
    which may stand before Box's corner; `sides`, a `left` glyph in the first column of every row and
    any `edges` that end each row, for Rail and Field; else the `prompt` (`❯ `) that starts the first
    row, with as many blank columns under it. The text starts after the band's prompt in Box and
    after the composer's prompt in the rest. A composer needs the band; each glyph is one cell, and
    the prompt is visible and ends in a space. The right-aligned thinking shortcut
    is part of the editor chrome when the cursor is at the start of an empty row.
    Oh My Pi's Pi layout uses two horizontal rules. Band holds one
    more input row than Pi at the same terminal height. A full `unmarked` viewport reads
    `unknown` and can provide the visible end of a paste for verification. The daemon uses
    this evidence only when it started the paste in an empty input box in the same input generation.
    The first-run setup wizard reads `interaction` from the complete default
    `↑/↓ select · ⏎ confirm · ⎋ skip · ⌃C exit setup` footer at the bottom when the scene fits.
    A readable editor takes priority, and a clipped or remapped footer supplies no match.
    Oh My Pi draws what it predicts the person types next from the cursor on, in another color than
    the text before it. The reading leaves that out of the draft.
  - Copilot draws a colored rail or two plain full-width rules around its input. Both layouts
    require the hardware caret position and a recognized Interactive, Plan, Autopilot, or working
    footer below the editor. Where a segment of that footer, between ` · `, is one of the rail's
    `other_modes` (`Shell`, `Autopilot (limited)`, `esc exit shell mode`), the editor takes no
    message and reads as no input box. Each mode is visible text without edge whitespace or ` · `. Copilot parks the caret when it hides it on focus loss.
    `hidden_cursor_in_rail` can use that position inside the complete editor after checking for a
    menu. Copilot can clear the editor and switch to a working footer in the same drawing.
    An empty row with the caret at its start shows the composer is clear. Visible text can
    indicate that the draft returned.
    The plain frame additionally has a `❯ ` prompt. A full viewport uses the shared editor
    guard. Its compact `[Paste #N - M lines]` marker supplies the paste's line count.
    The full bold sign-in notice, with or without color, two rows above a recognized editor reads `interaction`
    with the `auth` wait kind.
    The same styled notice, on one or more rows, also matches directly above one to three
    indented project rows ending in the native `Run on:` context.
    Manual `/login` stays available, and Copilot continues to report its state through OSC.
    The screen reader confirmation shows the current choice, another answer, and the navigation footer.
  - Pi draws startup tool download notices above its editor before the submit handler is ready.
    The editor reads `unknown` while a styled download notice is newer than that tool's
    installation or failure notice. Pi keeps those notices in the transcript after startup.
  - Codex's `prompt` input accepts `›` and its `alternate_prompt`, `»` at Ultra effort.
    The updater menu reads `interaction` when the selected `Update now` row has the
    `enter continue · esc skip` footer within five rows. This also covers the wrapped option
    in the 120-column recording. The extra-thought menu matches its complete
    `Giving this request a little extra thought` title and `Dismiss and keep waiting` option
    across both terminal wrapping and continuation rows.
    A wrapped footer can end with a shortcuts row that may include aligned status, the
    `tab to queue message` hint, or a standalone warning count ending in `f2 to view` with at least
    20 leading spaces. When a draft hides the hint, a colored model label identifies the
    wrapped footer. In both cases the model line must start the contiguous, indented footer
    and have a blank row above it.
    Its `last_column` position uses dim glyphs (`↑` and `↓`) in the last column of the first
    and last input rows. When the model line is absent, those glyphs anchor the scrolled composer.
    The draft omits the glyphs and the reading reports one hidden row for each marked side.
  - OpenCode's box has one space between the bar and the text below `narrow_below` (44 columns),
    and two spaces from that width. Its `interaction_footer` matches the native Shell label on
    the last row of the active box. An empty Shell box or one with a draft reads `interaction`
    and waits for the person. Where the screen ends within the box, its rows up to the cursor
    are a draft, and nothing as empty. The cursor has to be behind the text, over a blank row of the
    box or the screen's end, and no menu shows.
  - In a narrow window, Muse Code ends the title in its frame's upper rule with `…`, and Codex draws
    `…` in its model line in place of the folder.
  - Where a draft does not fit with Codex's model line, Codex leaves the model line out and marks
    nothing. Its input from the prompt row down to the cursor's row is then a draft, never an empty
    input: the cursor stands behind the text of the input's last row, the rows under it are blank but
    for the screen's last, where Codex keeps its status, and no menu shows.
  - An open synchronized update reads `unknown`. A reader using the terminal cursor's position
    returns `unknown` when that position is off screen. While that cursor is hidden, readers
    require an inverse cell at its position unless the rule identifies a drawn caret or permits
    a hidden caret in a complete frame.
  - Colored text alone where the input starts could be a hint or a draft. Claude can also draw hints without styling. For automatic delivery to a fresh input that has received no external edits, the reader marks a single unstyled row at the input start as `unknown` and unsure. Ordinary input reads identify that writing as a draft. A dim hint or a mode placeholder shown above its footer counts as empty while the cursor is where the input starts.
    A frame rule's `dim_cursor_hint` gives the full text of a single-row hint with its first glyph inverted by the cursor and its remaining glyphs dim.
    A frame or prompt-row rule's `submission_hint` matches a colored hint in a fresh, complete composer after the submission key. The typist uses the hint to confirm that submission.
    A prompt-row rule with `plain_hints` (Kiro), which requires `drawn_cursor` and a `submission_hint`, also takes its placeholder, unready hint and submission hint in the default color, which Kiro 3.6.2 draws when no terminal answered its background query. The text must follow the blank drawn caret; it then reads as a colored hint does. Kiro's collapsed-paste cue is told by its caret after the marker, not by its color.
    A frame rule's `notice` gives text that ends the row under the lower rule, or the row above the upper rule, while the CLI waits for the person, such as Claude's `Not logged in · run /login`; the input then reads `interaction` with the notice's wait kind.
    Where a `box` has its half-block border, text past the border's last block and parted from the box by a blank column belongs to OpenCode's sidebar and is not read as input.
  - A probe is judged from two readings, before its key and after, never from the time between them: whether its space went in by the cursor and the text, what the row was by the text alone, and whether Backspace put the box back by every cell and the cursor.
  - The evidence names the rows, never the draft's text. The draft's text leaves `read_draft` only as its second value and is never saved.
  - The shape check compares the full text or the CLI's placeholder for a paste of that size.
    Literal comparisons match canonically equivalent Unicode text, including a cell whose base
    character carries combining marks. Whitespace is ignored because wrapping and indentation
    draw it differently. A draft scrolled out above only has to show the text's end. The typist
    uses the shape alongside its evidence of draft ownership.
  - `paste.bracketed` says the CLI enables bracketed paste on all screens where Facade can deliver a message.
  - `paste.backspace_unit` records how the editor deletes literal text. It accepts `grapheme`,
    `legacy_grapheme` and `code_point`. `paste.backspace_single_code_points` records any characters
    the editor deletes individually at the end. If no unit is recorded, one key per grapheme
    is safe. After confirmed keys, Rules can compare the observed box with literal remainders of
    the original paste and its canonical spellings under either deletion unit.
  - Kiro's `tab_to_expand` cue matches the colored single-row disclosure at its native caret.
    It offers Tab to reveal a paste. The resulting draft must show the full text for
    confirmation, with the usual whitespace handling. If the prompt scrolls above the viewport,
    the reader can follow the complete draft from the disclosure's original row to its live cursor.
  - OpenCode's `[Pasted ~N lines]` counts the lines after trimming whitespace from both ends of the paste.
    Claude Code's `[Pasted text #N]` matches a paste with no line break.
    Antigravity's `[Pasted text #N M chars]` counts Unicode scalar values, including line breaks.
    Muse Code's `[Pasted Content N chars]` counts Unicode scalar values after expanding each tab to
    four spaces.
  - Antigravity's mode placeholders include
    `Auto mode: edits & safe commands auto-approved (shift+tab to cycle)`.
- **Never does:** decide when to type, write terminal input, read CLI reports, hooks or session files, or keep state between readings.
- **Interface** (re-exported from `facade_rules`):
  - `read_box(&InputRule, &ScreenView) -> BoxReading` gives the reading, the draft's text,
    its cursor within the draft rows when located, the input's first row, any recognized wait kind, and whether the
    reading is unsure. `BoxReading::logical_draft(paste)` joins display wraps and maps the caret
    to an offset in the logical text, including when the cells and paste have equivalent Unicode
    spellings. Final spaces or tabs in the paste are presentation padding for this comparison.
    A caret on a blank soft continuation can be in that padding.
    The `InputLine` includes the
    input's starting column and cursor, its cells and styling, and whether the box has more rows.
    `BoxReading::draft_hidden() -> Option<HiddenRows>` gives the draft's rows out of sight for
    telling a message's own draft: the marked ones of `info.hidden`, or one row above where the
    screen cut the input without a mark (`InputLine::cut`).
    `BoxReading::is_unread() -> bool` reports an `Unknown` reading with no first row, as in the
    middle of a frame. An unsure reading has its first row, which a probe compares.
    `BoxReading::cursor_inferred` is set when the reader placed the input from a complete box while
    its caret was absent; the daemon's typist checks it before it relies on the caret.
    `moved_input(rule, before, after) -> Option<InputLine>` gives `before` where the complete frame
    `after` draws the same input on another row, or on its own row again: the same start, the caret
    at the same place and the same text, or a hint the rule knows in both, as Kiro's working hint.
    The daemon's probe uses it to follow an input that moved.
    A full unmarked editor viewport may also return `paste_tail`, the displayed text ending at
    its caret. It retains the unknown input state. The daemon can use the tail only to verify
    an active paste that began in an observed empty box.
    `BoxReading::new(info, draft)` builds a reading without the geometry or paste evidence.
    `frame_writes` uses Screen's cell-write evidence at the input caret it located, including a
    caret that the CLI drew away from the terminal cursor.
  - `read_box_for_typing(&InputRule, &ScreenView, bool) -> BoxReading` considers an unstyled
    row ambiguous when the daemon reports untouched input and the CLI's rule allows a probe.
    Inspection reports the ambiguity, and delivery can probe the row.
  - `read_box_with_redraw(&InputRule, &Screen, bool) -> (BoxReading, bool)` adds whether the
    recognized input was drawn after the caller's input boundary. Its input flag has the same
    meaning as in `read_box_for_typing`. The returned flag covers the menu anchor in an interaction
    and both borders, the prompt and visible text in a complete ordinary frame.
    The actor supplies complete frames in output order.
  - `read_box_after_paint(&InputRule, &Screen) -> BoxReading` requires the cells making up the
    visible draft, or the start of a confirmed empty input, to have been painted since the actor's
    last write boundary.
  - A menu can supply a `wait_kind` with its input interaction. Sign-in menus identify the wait
    as `auth` without reading what the person types into them. Codex browser sign-in uses the
    cancellation footer anywhere below its title on the visible screen because the link can
    wrap across many rows.
  - `read_draft(&InputRule, &ScreenView) -> (InputInfo, Option<String>)` gives the input state,
    evidence, mechanism and scrolled rows along with the draft's text. `read_input` gives
    `InputInfo` alone. The actor uses ordinary readings for readiness, state and
    tracking when the CLI takes a person's draft.
  - `with_paste_text(&PasteRule, draft, pastes) -> String`: the agent actor uses it to give back the pasted text behind each placeholder in a draft the person submits.
  - For the typist:
    - `PasteRule::brackets_delivery() -> bool` selects whether to wrap automatic delivery in paste brackets.
    - `is_own_draft(&PasteRule, draft, text, hidden) -> bool` matches the message in the input box before submission.
    - `is_own_paste_tail(shown, text) -> bool` compares a nonempty viewport tail with the
      same paste's suffix, ignoring layout whitespace.
    - `is_own_recovered_draft(&PasteRule, draft, text, hidden) -> bool` also recognizes historical
      layouts declared by `paste.legacy_split_prefixes`. The rule verifies the visible typed prefix
      and the placeholder for the remaining paste.
    - `PasteRule::shows_tab_to_expand(&BoxReading) -> bool` recognizes the native disclosure.
    - `is_full_draft(draft, text, hidden) -> bool` compares the fully revealed draft with the
      paste, allowing layout whitespace differences.
    - `settle_time(&PasteRule, text) -> Duration` gives the base wait plus the wait for each line.
    - `PasteRule::submit_clear_time() -> Option<Duration>` gives the hold limit once the submission key
      reaches the terminal. For the built-in CLIs, `submit_clear_ms` is the larger p99.9 time
      from key write to complete empty input measured under load while idle and while working,
      rounded up to a millisecond.
    - `PasteRule::retry_submit_time() -> Option<Duration>` gives the wait before checking a retained
      draft for another submission. Enable it where a submission key on an empty input is harmless.
      The built-in CLIs with retry enabled use the same measured duration for both rules.
    - `is_same_draft(draft, seen, text, hidden) -> bool` compares the observed drafts, including the placeholder's paste number.
    - `is_paste_placeholder(&PasteRule, draft)` identifies any configured paste marker.
      `shows_paste_placeholder(&PasteRule, draft, text)` additionally checks its size against the paste.
      The typist uses its observed marker to retain the paste's identity.
    - `shows_paste_end(&BoxReading, text)` identifies the logical end for incremental input.
      `read_box_for_screen` attaches evidence from cells painted since the paste began. Soft
      wraps join one logical line. Painted horizontal blanks, including Unicode spaces, and
      line feeds can prove the tail after the last glyph. The reader compares canonical text
      using the draft summary's logical layout rules. A unique visible suffix and its painted
      tail can locate the original last glyph with the start of the draft scrolled out.
      The blank count starts after the actual final grapheme, including a retained zero-width one.
      The caller establishes ownership of the box.
    - `draft_backspace_count(&PasteRule, &BoxReading)` gives the observed size of a complete
      plain draft with the cursor at the end, including trailing cells. The caller establishes ownership.
    - `shows_whole(draft, text, hidden) -> bool`: a draft shows all of a message, alone or among other text. A placeholder or a scrolled draft does not.
  - For the typist's probe, each from the row before its key and the reading after:
    - `space_taken(&InputLine, &BoxReading) -> bool`: whether its space went in: the cursor one column on, the row its space ahead of the text it held, or its space alone.
    - `verdict_of(&InputLine, &BoxReading) -> ProbeVerdict`: the row gone, a `Hint`; moved on by the space, a `Draft`; else `Other`.
    - `restored(ProbeVerdict, &InputLine, &BoxReading) -> bool`: whether Backspace put the box back: a hint's box empty or showing a hint where the input starts, else the row and the cursor as they were.
    - `shape_of(Option<&InputLine>) -> String`: the row's shape for a log, never its text.

### state

Reads a CLI's screen for evidence of its state (`state.rs`). A rule can also have the daemon read a report's words.

- **Owns:** no state. For screen readings it uses `status` (a `StateRule`, which names the mechanism and its patterns) and `input` (where the input is drawn). It also owns the screens recorded from each CLI that the readers are tested against, in `tests/state/<cli>.json`.
- **Keeps:** a reader recognizes only the layout its CLI was recorded drawing. Any other screen reads as None, so a CLI that draws differently keeps its own reports. A rule reads its screen only around the input kind its mechanism names; any other pairing reads nothing. Readers work on logical lines: rows joined by a soft wrap count as one line, and rows separated by a line break never do. A line that began above the screen is never evidence, and neither is text in the input.
- **Never does:** keep anything between readings, read the CLI's own reports, or write terminal input.
- **Interface:**
  - `read_state(rule, view) -> Option<ScreenState>`, where `ScreenState` is `Working`, `Idle`, `Blocked(BlockKind)` or `Error(words)`. The daemon's agent state calls it on each complete frame, but only while the selected evidence calls for a screen reading and never while the CLI is drawing a synchronized update. It is None when the rule has no `status` section, or when the screen shows nothing that section recognizes.
  - The `status` mechanisms:
    - `composer` (Devin, Cursor, Kiro and Qoder) reads the visible composer and the CLI's nearby working, sign-in and approval cues. Cursor can draw a dim work hint beside the composer. A recognized composer with no work indicator reads as `Idle`. Native reports take precedence once received.
    - `turn_error` (OpenCode, over its input box): when a turn's model call failed, the error stands just over that turn's summary. It reads as `Error` with the CLI's words. A turn that produced words shows a rate in its summary, so it never reads as an error.
    - `background_correction` (Codex, around its input prompt): reads `Idle` when, over the prompt, a dim footer counts the commands still running in the background, drawn exactly as the CLI draws it or cut off at the screen's right edge, and over that stands the dim summary of a finished turn. The daemon uses this to correct Codex's `working` report regardless of the installed version.
    - `background_report` (Claude Code, in a report's words) gives the daemon a `background` pattern. A `working` report whose words match the pattern reads as `idle`.
    - `frame_transcript` (Muse Code, around its input frame): `Working` while the working line stands over the frame, with at most a usage warning or queued input between them. `Idle` under the CLI's header, a question it answered, or the end of an earlier conversation. The reader skips indented text and blank paragraph breaks when it looks for the answer marker. Where no frame is drawn, `Blocked(Auth)` while all of its sign-in choices show, and `Blocked(Permission)` while its question about trusting the workspace shows. Part of a frame on the screen reads as None. Muse Code reports an answer that asks the person something as a question, although its turn has ended. With `answers_ask`, the actor can settle that report when a complete later frame redraws the ordinary composer.
  - To check rule files, the layer reads `COUNT` (`${count}`) and `PLURAL` (`${s}`): a footer must contain `COUNT` exactly once, and no placeholder other than these two.

### sessions

Which session a run is in, how a CLI reports it to MCP, and which saved sessions can continue from
a folder (`sessions.rs` and `sessions/history/`).

- **Owns:** the format of a run's session file, `<run folder>/session`. It holds a session ID and a newline. For a CLI that says where it saves the session, a second line follows with that file's absolute path and a newline. An empty file means no session is selected. A file over 4 KiB is unreadable. It also owns the session variables and run-specific environment keys, including `CLAUDE_CODE_SESSION_ID`, `CODEX_THREAD_ID` and `PI_SESSION_FILE`.
- **Keeps:**
  - History readers use the selected CLI's effective configuration, environment and arguments.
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
  overrides for the run alone, inline settings, an extension, or for Antigravity a plugin in an
  additional workspace root of the run's own folder); how it approves one server's tools; where it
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
  - Two server entries hold no run's identity: Antigravity's plugin, which each run loads from its
    own private folder, and Devin's project entry on Windows, which the runs in a folder share.
    Their launcher takes the run's credential from `FACADE_RUN_TOKEN` in the CLI's environment. A process that inherits that variable and starts
    the entry, as a CLI started from the run's own shell would, attaches to that run; Facade
    Framework takes the variable out of the environment it uses to start another agent.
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
  - `project_entry(cli, program) -> Option<ProjectEntry>`: the shared `facade` server of a CLI whose
    runs in a folder share one in a project MCP file, Devin's on Windows, which recovery counts
    again. `ProjectEntry` names the file and says how the entry goes into and out of its bytes
    (`add`, `is_in`, `take_out`); the daemon keeps the file.
  - `runs_start_guest_entry`, `guest_entry_serves_run` and `session_ends_with_process` support
    the older running-session paths.
  - For `facade hook` (the facade crate's hooks): `hook`, pure functions of a hook's input and output:
    `run_start_output`, `approval_output`, `context_output`, `block_output`, `empty_output`,
    `begins_turn`, `is_turn_cut_short`, `session_of` (`NamedSession`), `is_run_own_session` and
    `BACKGROUND_JOB_VARIABLE`; and `integration::session_status_file`, `INSTRUCTIONS_FILE` and
    `session_ends_with_process`.

Cursor loads its local plugin at startup. The plugin supplies Facade Framework's relay, instructions and session hook.
Cursor can replace the initial MCP connection after listing tools. Its rule enables startup reconnect tracking.
Qoder takes a session MCP file and a settings overlay with `SessionStart` and `UserPromptSubmit` hooks.
Qoder can fire `SessionStart` before a person trusts a new folder. The first prompt after trust reports the
session in that case. A single `facade-mcp` entry named `facade` in the project's `.mcp.json`
provides the path for a startup diagnostic if the managed relay is never verified. Devin uses a private
configuration root with the native `devin/mcp_config.json` path and an in-process local agent. Its
other existing config entries are linked into that root. On Windows, where Devin takes that root
from no variable and its `--config` carries no MCP servers, the run's server is instead an entry
the runs in a folder share in that folder's `.devin/mcp_config.local.json`. The entry holds no
identity: a launcher of `facade-mcp` takes the run's credential from `FACADE_RUN_TOKEN` in Devin's
environment, which Devin passes to the servers it starts in-process, and starts no relay without
it, so a Devin session the person starts there sees a `facade` server that does not start. Rules
check the file as they compose the launch and say how the entry goes into and out of it
(`ProjectEntry`): only a plain JSON object, which Facade can write back keeping all of the
person's content, takes it, and a `facade` server of the person's own there is a conflict. The
daemon adds the entry and takes it out after the last run that uses it. Devin looks for project configuration up to
the nearest Git or Jujutsu root. The launch checks the effective project entry named `facade`,
following Devin's precedence. When that entry is a Claude, Cursor, OpenCode or Zed import that points
to another installation or Facade home, the private configuration skips that import for the run.
Status names the source file and explains how to restore the import. An imported relay from the
current installation can serve the run through Devin's child MCP host. When skipping an import would
expose another conflict, the run keeps the original configuration and the diagnostic names the active
source and the conflict that prevents skipping it. An effective different server or a disabled entry
prevents Facade Framework from giving the run its tools, and the launch diagnostic names the
source. Devin 3000 keeps its sessions in
`devin/cli/sessions.db` under its data folder; the catalog reads it there, else `devin/sessions.db`. A child Facade Framework agent inherits the original
configuration root. Oh My Pi takes a local plugin, a settings overlay for the managed tool approvals,
and an extension that reports session and turn changes. The extension quiets successful connection
notices for the managed server. OMP keeps its own tool command notifications and shows connection
failures. The overlay runs MCP servers inside the managed OMP process with `mcp.shared: false`
and keeps that run's MCP servers alive while idle with `mcp.idleStopMinutes: 0`. It stages long
pastes in the editor as attachments, turns off OMP and marketplace updates for unattended
launches, and disables the `facade` server imported from `.codex/config.toml` as described above.
Oh My Pi selects its input layout from its settings.
Kiro starts as `kiro-cli chat --v3` and reads a projected workspace profile. Its
private launcher holds the relay credential. A
managed profile can be recreated under its saved name when another Facade Framework agent resumes that session.
A native profile selected at launch, in the workspace or user settings, or in a saved session
keeps its own configuration and tools.

`mod.rs` selects the wiring for each CLI. `servers` and `run_tools` build the run's server entry
and tool configuration; `servers` also builds the Windows launcher of a server entry that the runs
in a folder share, which takes the run's credential from `FACADE_RUN_TOKEN` in the CLI's
environment, for Antigravity's plugin and Devin's project entry. `conflicts` checks for the
person's own `facade` server. `settings` merges the person's Antigravity `--settings` and Muse
Code `-c hooks=` with the run's settings. `session_report` builds session-reporting hooks,
`plugin` builds the Antigravity run's plugin, `devin` Devin's private configuration and, on
Windows, its project entry and that entry's file format (`ProjectEntry`), and `config_files`
locates a CLI's settings. `hook` defines the inputs and outputs of hooks.

## Reading the code

1. `lib.rs`: `Rule`, `find`, and the checks.
2. `compose.rs` puts the whole command line in order in `start_managed_launch_command`.
3. `wiring/mod.rs`, then `wiring/run_tools.rs`: what each CLI is given for a run.
4. `input/mod.rs`: `read_draft`; then `input/paste.rs`: `is_own_draft`, which the typist relies on.
5. `args.rs`: `Reader`, then `problems`.
