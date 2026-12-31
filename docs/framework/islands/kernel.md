# Kernel

The kernel defines the [driver interface](drivers.md#a-clis-driver) and runs each CLI through its driver.
The `facade-kernel` library lives in `framework/crates/kernel/`.

Read this page before you change the CLI rule format, share behavior across drivers or change how the kernel
prepares a launch, reads a screen or identifies a session.

## What it owns

- [`interface`](../../../framework/crates/kernel/src/interface/mod.rs) defines the catalog, rule types and driver
  traits. Its modules resolve entries, prepare commands and settings, read sessions and frames, and encode input.
- [`runtime`](kernel-runs.md#runtime) gives the daemon one interface for running a CLI. Its private
  [runs](kernel-runs.md) module manages the keeper connection and run files. The [actor](kernel-agent.md) owns
  the agent's terminal, screen and state.

## Boundaries

The daemon owns the [agent record](daemon.md#the-listed-record), database, reach decisions, messages and notices.
`runtime` reports changes and holds an installed run after it ends until the daemon saves its exit. It releases a
`Cleanup` run as soon as it exits, without saving the exit. Outside `runtime`, the kernel starts no programs,
holds no run state and writes only the run's session file. Drivers build configuration in memory from the
environment and folders the caller supplies.

Production code uses base and screen. Only tests depend on the drivers crate. Keep CLI names and their long
options in [drivers](drivers.md#boundaries) (ARCH-6, ENG-5). Only the actor reads the live screen. Each reader
gets the same [`Frame`](../../../framework/crates/kernel/src/interface/reading.rs) for a given observation.

[`framework/islands.json`](../../../framework/islands.json) lists the permitted dependencies.
[Islands](architecture.md#islands) explains the fields. Use `facade_kernel::interface::<name>` for items in
`interface/mod.rs` and `facade_kernel::interface::<child>::<name>` for child modules. From those modules,
`interface/mod.rs` uses only rule types and driver traits. A module may read only the parts of `Profile` that
it or its dependencies own.

| Owner | Fields | Access |
| --- | --- | --- |
| `interface/mod.rs` | `catalog`, `program` | Catalog and program queries on `Cli` |
| `environment` | `launch.env` | `Profile::variables` |
| `arguments` | `launch.arguments`, `launch.choices` | `Profile::arguments`, `Profile::choices` |

Only the accessors and the checks in `LaunchRule` read the three nested fields directly.

## Interface

At startup, `facade` calls `Catalog::install` before any lookup. The daemon and `facade hook` retrieve the catalog
with `Catalog::installed()`. They never parse the CLI's JSON themselves.

| Catalog call | Result |
| --- | --- |
| `get(name)` | Reads and checks one registered rule on first lookup. Returns `Ok(None)` for an unknown CLI and a `CatalogError` for a broken rule. |
| `cli_if_valid(rule)` | A `Cli` for a known, valid rule. Otherwise `None`. |
| `clis()`, `broken()` | Both check all registrations. `clis()` lists the valid CLIs in display order. `broken()` lists the invalid ones and their errors. |
| `shipping()` | Built-in IDs in display order, excluding test rules. Settings use these IDs for icons. Tests use them to disable or replace built-ins. |
| `settings_template()` | The template for a Facade home with no settings file, using base's general text and each shipping CLI's section (SET-2). |

Each `Cli` pairs a validated `Profile` with a `Driver`. `CliFile` describes the entire
[rule file](../spec/interfaces/cli-rule-format.md). The shared sections form the profile. The driver reads
`own`, receiving an empty object when the section is absent. The kernel rejects unknown fields and `null`.
An explicit `own` section must be nonempty, have unique keys and pass driver validation. The private `rule_text`
module locates the error by file, line and column. It gives the full path to the key or, if the reader can
identify only the containing object, the path to that object (SET-9).

### Who calls what

| Caller | Purpose | Entry points |
| --- | --- | --- |
| Daemon | Resolve a [command line](#command-line) and replay choices on resume | `entries::select`, `Entry::launch_options`, `Cli::replayable`, `Cli::replay_choices` |
| Daemon and runtime | Read [sessions](#sessions), match a relay and prepare [tools](#wiring) | `Cli::saved_sessions`, `Cli::saved_session`, `Cli::relay_owner` |
| Run preparation | Build the environment, command and files and manage shared project entries | `environment::build`, `launch::plan`, `Cli::on_start`, `Cli::on_end` |
| Actor | Read [dialogs](#dialogs), the [input box](#input-box) and [state](#state) | `reading::read_wait`, `input_box::Shape`, `reading::on_report`, `reading::state`, `reading::window_title` |
| Typist | Encode Windows input and handle trailing whitespace (MSG-33) | `typing::console`, `typing::drops_final_breaks` |
| Shell | Process a hook, save a session or read instructions | `Cli::on_hook`, `hooks::save_session`, `session::run_folder`, `session::SESSION_FILE`, `launch::INSTRUCTIONS_FILE` |

## How it works

### Command line

Base parses `facade.json`. `entries::read` returns valid built-ins in display order, broken built-ins, then added
entries in file order. `find` matches an exact key. `select` refuses unknown, disabled or invalid entries.
`Entry::cli` returns `None` for a custom program (`PROGRAM_TYPE`).

- `${env:NAME}` in an entry is read through `env_var`.
- Each choice in `choices` contains exactly one `${value}`. If the person's arguments already select a model or
  reasoning effort, the kernel omits the corresponding choice from the entry.
- Each `clis` entry is read on its own and takes nothing from another. A mistake makes only
  that entry unavailable, and its problem names the setting path and the value received. It
  shows a string only for a setting whose values are a fixed list, such as `type` or `icon`;
  any other string, which can be a key, shows as "a string".
- A built-in keeps its `type`. Added entries have names distinct from the built-in IDs and display
  names, ignoring case. An existing entry with a newly added provider's name keeps its explicitly
  selected earlier type, including `custom`.

Use `Entry::takes_model`, `takes_effort` and `choice_refusal` to check model and effort support.
`launch_options` keeps the arguments and choices saved for resume separate from the settings added for YOLO,
session reporting and tools. On resume,
`Cli::replayable` omits the first prompt and session selection (START-64). `replay_choices` restores choices the
arguments do not already specify (SET-12). Explicit command-line options take precedence over configuration
overrides. An option still counts as a choice even if the driver cannot read its value. `problems_at` asks the
driver once per option and reports the key the driver returns without exposing the value. Both `problems_at` and
`refused_option` apply the driver's refusal only when the option stands alone.

If an entry sets both `program` and `command`, the error points to `program` and asks to keep it and remove
`command` (SET-14). `Entry::find_program` and `Entry::command` use the effective environment and working folder.
If the program at an explicit path cannot run, the launch fails immediately (NET-52). Only a failed lookup
by name sets `program_not_on_path` and, with a `LoginPath`, identifies the login file and where to extend `PATH`.
`Cli::command` defaults to base's `programs::direct_command`.

`LaunchRule::check` and `Choices::check` validate the arguments. `rule_args` and `startup_args` supply YOLO
arguments. See [argument order](drivers.md#how-it-works) for late options.

YOLO enables `work`. Only unattended launches with YOLO also use `startup`. With YOLO off, no driver sets the CLI's
approval mode (SEC-2). To mark a folder as trusted, the Codex driver uses the resolved path when available. On Windows,
it lowercases ASCII letters in that path. Updater controls apply to unattended launches with YOLO on. Muse Code sets
`MUSE_LAUNCHER_INSTALL=0` and `MUSE_NO_AUTO_UPDATE=1`.

| Startup question (SEC-4) | What the driver rules recognize |
| --- | --- |
| Kiro trust | The consent text suffices if the title scrolled away. The first line can wrap after any word from `running` onward in the title or from `confirm` onward in the consent text. The one-time answer must be visibly selected before confirmation. |
| Claude Code folder trust | “Trust this folder?” or, before Claude Code changed its title, “Quick safety check: Is this a project you created”. The first line of the earlier title can end after any word from `Is` onward. |
| Codex 0.180.0 model change | Before opening the session, Codex may ask whether to switch models. It offers `2. Use existing model` only if the current model is still available. For unattended launches with YOLO on, the rule selects that option. Codex saves the answer in the person's `config.toml` or the selected profile's file and does not ask about that model change again. |

#### Environment and launch

- `environment::build` and `clean_inherited` filter Facade Framework variables, the listed editor and terminal
  variables and variables marked `per_run`. `apply` records the variables that a rule or a driver sets for the run
  (`RunVariables::settings`), and `entry_changes` tracks entry overrides.
  Before applying the next entry, undo the changes in reverse order. Call `restore_settings`, then
  `take_back_entry`. Later shell edits take precedence (SET-10, START-57).
- For a daemon started inside a run, undo that run's changes on a copy of the daemon environment first.
  `take_back_entry` uses the restored copy for the new agent. If the daemon has no value of its own for `PATH`,
  `HOME` (Unix) or `USERPROFILE` (Windows), the new agent keeps the inherited value (SEC-22, SEC-29).
- `launch::plan` refuses unsupported resumes. The driver can reject `Run::program` before any files are written,
  for example when a Muse Code wrapper cannot pass the arguments. Only a refusal or a plan providing tools triggers
  the check for `facade-mcp`. If missing, rebuild without tools even after a refusal (START-18, START-21).
- `GivenTools` records whether the run gets tools and, if so, whether it gets them through a shared entry. If
  setup fails, it records why. For runs with tools, `runtime` gives the daemon a credential digest to save.
  Warnings go to the launch notes and log without credentials.

#### Startup input

`reading::startup` supplies the question and authorized answer. `Cli::start_keys` asks the driver for a fresh
`StartKeys` plan and says whether the run has tools (START-73). The default returns no plan. A driver can use
`input_box::visible` to compare text across changes in whitespace or presentation selectors. See
[readiness](kernel-agent.md#readiness) for the checks before each write.

### Dialogs

- `reading.dialogs` in each rule file lists the CLI's own dialog controls and notices.
  Each case-insensitive expression matches a whole visible row after trimming spaces.
- The kernel's [`read_wait`](../../../framework/crates/kernel/src/interface/reading.rs) reads every row of the screen.
  The reader checks `menus` first, then looks for a `Blocked` [state](#state) on the screen, even when the CLI sends
  status reports (MSG-30). Next it asks the driver (`Reading::shown_wait`). If nothing matches, a dialog control can
  still indicate that the CLI is waiting without identifying the reason.
  The Claude Code and Copilot drivers recognize fixed sign-in notices in `shown_wait`. With no input box, either notice
  can appear anywhere. When the input box is visible, Claude Code's notice must end immediately above the box or
  somewhere below it. Copilot's notice must be in the block of nonblank lines directly above the box. Copilot always
  requires bold text (MSG-59). Devin's driver recognizes numbered choices such as the theme menu when the selected item
  appears above the keyboard hint. It returns `WaitKind::Unknown`, so the card shows `Waiting for you` without a reason.
  A menu counts only if the same frame shows its selected item and every other line its rule requires (MSG-59). Check
  `controls` and `notices` in the last six nonblank rows. Adjacent rows can form a single instruction, except across a
  visible input cursor. `Page::matched` joins rows when text wraps at word boundaries. The reader uses it to match
  sign-in and approval cues when determining the CLI's state and to check patterns in `menus`. Check `lists` on every
  row. Search results can push a list's keyboard instructions far up the screen. In a narrow terminal, the status line
  for a running shell command can also appear above the last six nonblank rows. If a list's keyboard instructions wrap
  across rows, they count only if they end in one of the last six nonblank rows. A program without a rule shows no wait.
  A verbatim copy in the transcript can also stop a send. The match holds delivery and can set the failure reason
  (MSG-30, MSG-59). It can also show Waiting for you (MSG-48) and pause the startup deadline (START-45). Native wait
  kinds take precedence. The patterns cannot choose a response or authorize a write.
- The recordings in `framework/crates/drivers/src/<cli>/cases/dialogs/` include both dialogs and ordinary screens.
  See [Adding a CLI](../drivers/README.md#adding-a-cli).

### Input box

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
- `Shape::find` looks for the stored prompt and its surrounding rows in the input pane. The lower edge of the
  input box must be within five rows of the last row containing text. Repeated padding can enclose blank lines
  in a draft. Compare rows by the length of their longest common subsequence, ignoring whitespace. A counter
  update or a line wrap can shift matching characters to different columns.
- `Shape::content` reads the box. It holds text when the terminal's cursor shows in it past the end of the left text,
  even after spaces only. Otherwise it is empty when it shows no text and holds what may be a hint when it does: with
  the cursor right after the left text, hidden, or elsewhere. With the cursor hidden, spaces typed in the box do not
  show.
- `Shape::landing` places a new symbol by the stored box: outside when the box is not found or the symbol's row is
  not one of its rows. It is in an empty box when it stands on the box's first row right after the left text, where
  the cursor of an empty box stands, and nothing after it in the box has a letter or digit; else beside text. Marks
  or spaces before the symbol are a draft.
- `text_on_other_rows` checks for a draft above and below the cursor or the new symbol. A blank line may
  continue a draft if the cursor lines up with text after the preceding row's prompt. In a padded input,
  the nearest text above counts only if it aligns with the input. Below the row being checked, skip any continuation of a wrapped hint
  and ignore status text below the last row of padding. A change in background color marks the start of a panel
  on the right.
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
  immediately below the cursor qualifies. The whole hint can wrap below the prompt, with the cursor in its first row. If
  the row above the cursor held only the prompt, that row can take the place of the cursor's row. Below the symbol, only
  the first row after the hint then qualifies. If the caller cannot find a previously stored box, the row immediately
  below the symbol must also be no more than five rows above the last row with text. `plain_landing` returns
  `Landing::Empty` if these checks pass and `Landing::Outside` otherwise.
- After the typist retracts a symbol that appeared beside a draft, `emptied` checks whether the same input box
  is now empty. It matches the earlier prompt or, if there was none, horizontal borders of equal width.
  A faint or colored hint is allowed. `Hint` compares the prompt, cursor column and every row of the hint,
  even if the box has moved. The typist compares them with what it saw just before the person's first
  keystroke on this line (MSG-33). `Hint` also holds the color of its first word, which only the card uses (MSG-60).
- `restored` tells that a symbol taken back is gone: no symbol shows that the earlier frame did not, and the symbol's
  row shows again what that row, or the cursor's row, showed before.
- `Shape::cleared` returns false if the box is missing or `Shape::content` returns `Content::Text`. Otherwise it returns
  true if the box text matches the value saved by `Shape::hint` before the first symbol. If there is no match, it
  returns true only if the box contains neither the symbol nor eight consecutive visible characters from the message
  (MSG-35).
- `Shape::holds_only` returns true only if the box shows the entire message and nothing else. It compares the visible
  characters in order, ignoring whitespace and the text and emoji variation selectors. It returns false if the CLI folds
  the message into a paste label or the box shows only part of the message (MSG-39).
- `Shape::card_read` reads the person's line for the agent card. It omits the box's edges and faint text. If the cursor
  is visible past the stored prefix or the first row has scrolled off the screen, it also omits the text after the
  cursor if there is text before the cursor and all text after it, to the end of the box, is in colors other than the
  default that no text before it has. Otherwise it omits colored text, or only text in the hint's color if the cursor is
  hidden and the caller knows that color. It tells whether the cursor stands right after the prefix, where the text can
  be a hint (MSG-58, MSG-60).

A box's own edges are not its text: the left text on its first row, and on every row the spaces and the left text's
characters that are neither letters nor digits at either end, as a right border repeats the left one. Spaces, line
feeds and presentation selectors are not visible characters. The
[tests](../../../framework/crates/drivers/tests/input_box.rs) replay recorded boxes across wraps, folds and scrolling.

### State

The kernel uses the CLI's reports and screen to determine its state. Each CLI's driver can interpret the screen in
`framework/crates/drivers/src/<cli>/mod.rs`. If neither a report nor the driver supplies a state, the kernel uses
`reading.composer` when the rule file defines it.

- **Owns:** the mechanisms, the patterns in `reading.composer`, and the examples in
  `framework/crates/drivers/src/<cli>/cases/state/`.
  The readers locate the text they need independently of delivery.
- **Keeps:** each reading uses logical lines. A soft wrap joins rows and a line break separates them.
  The message input and startup text can be found on a line that began above the screen.
  Its working, sign-in and permission cues require whole lines.
- **Never does:** keep anything between readings, parse terminal output or write terminal input.
- **Interface:** in `facade_kernel::interface::reading`, each function takes the catalog's `Cli` and asks its driver.
  - `on_report(cli, report, frame) -> Option<CliState>` lets the driver interpret a new report using the screen
    at that point in the output, before the actor checks whether a message was delivered. Returning `None` keeps
    the state the CLI reported. The driver receives the report's text once through `on_report`. Only wait and error
    states can retain that text.
  - `state(cli, frame, reported, written) -> Option<CliState>` returns the state shown in `frame`. The driver sees
    the reported state before any screen correction. A new reading can replace the correction. With a report,
    returning `None` leaves the reported state in effect and clears any previous correction.
    Without a report, the screen reader returns `Unrecognized` if it cannot identify the state. If there is no
    screen reader, `state` returns `None`. The actor defers state updates from the screen while the CLI draws a
    synchronized update.
  - `reads_screen(cli)` returns `true` if the screen can supply the state when the CLI sends no reports.
  - `read_wait(cli, frame)` passes `None` for both `reported` and `written` when it calls `state`. This lets it detect
    a wait even when the CLI reports its own state or a synchronized update is still in progress (MSG-30).
  - `before_typing(cli, frame) -> Ready` tells the kernel whether the typist can start typing a message.
    The driver bases its answer on `frame`, regardless of the state the CLI reports. For every CLI, the kernel
    calls this method before each message. The default answer is `Yes`.
    - `NotYet` means the CLI is still starting. Delivery waits (MSG-28). Antigravity's driver returns `NotYet`
      while Antigravity checks the saved sign-in. Pi's driver returns it while the screen shows that Pi is
      downloading fd or ripgrep, even if Pi reports Idle. Copilot's driver returns it while the screen is empty
      or ends with Copilot's tabs or logo. Kimi Code's driver returns it while the screen is empty or shows
      only a spinner and its accompanying text. Qwen Code's driver returns it while the screen is empty or the
      last line shows a spinner and its accompanying text.
    - `After(bytes)` specifies the bytes the CLI needs from its terminal first. The typist writes those bytes
      once and waits for the driver to stop requesting them before typing the message (MSG-33). While Qwen Code's
      cursor is hidden, its driver requests a report that the terminal has focus.
  - A CLI may report a wait both for an interactive prompt and for a reply that ends its turn. Its driver tells them
    apart in `state` by what the frame shows (MSG-48). The driver receives `written` only when the actor checks
    a reported wait against a complete live frame that began after the report. It can call `written(row)` to check
    whether the CLI wrote or erased any cells in that physical row. Cached frames, saved screens and timer readings
    carry no such evidence. An `Idle` or `Done`
    reading on fresh ordinary input resolves the wait and replaces the saved report (MSG-30, MSG-43).
  - When a vertical divider separates a left sidebar from the rest of the screen on every row,
    `Frame::input_pane` returns the pane containing the cursor. `reading.composer` measures columns from
    the left edge of that pane (MSG-48). The reader checks the full frame for dialogs.
  - Each reading uses the patterns of its own layout:
    - The default (Devin, Grok Build, Kiro and Qoder), for a CLI with `reading.composer`, first finds the input's edge, for state only (MSG-48). For these CLIs, `input_edge` starts on the cursor's line, even if the cursor is hidden. It looks for a prompt sign or the left border of the input box to the left of the cursor column (`Page::prompt_sign`). It can search upward past blank lines, indented lines and horizontal borders. Kiro and Qoder hide the cursor and keep it in their input. Kiro's rows of rules frame its notice that all tools are trusted, not its input. A `starting` line anywhere means that no input shows yet: Grok Build's shortcut to resume a session and its session spinner, Kiro's input while it initializes, Qoder's `Resuming session...`. The reader also treats the input as absent if the pane containing the cursor shows a menu or another wait recognized by the driver. It checks the full screen for dialog controls, which have the same effect only below the input's edge. A working line on the edge or anywhere above it reads as `Working`: Kiro says in its empty input that it works, also once its answer has taken the place of its `Thinking...` line, and Grok Build 1.0.104 draws its `Help improve Grok` notice and the messages it has queued between the two, and otherwise the screen reads as `Idle`. Where no input shows, a sign-in or approval cue anywhere on the screen reads as `Blocked`. Native reports take precedence once received.
    - OpenCode's, over its input box: when a turn's model call failed, the error stands just over that turn's summary. It reads as `Error` with the CLI's words. A turn that produced words shows a rate in its summary, so it never reads as an error.
    - Codex's, around its input prompt: reads `Idle` when, over the prompt, a dim footer counts the commands still running in the background, drawn exactly as the CLI draws it or cut off at the screen's right edge, and over that stands the dim summary of a finished turn. The agent's state uses this to correct Codex's `working` report regardless of the installed version.
    - Claude Code's, in a report's words: a `working` report whose words match `own.report_background` reads as `idle`.
    - Muse Code's, around its input frame: `Working` while the working line stands over the frame, with at most a usage warning or queued input between them. Right under the working line, Muse Code can hang a detail row that starts with `└`: a hook that runs, a running command's hint, or the start of the command's output, with indented rows of output under it. The working line still counts over that row; a `└` row under any other line, such as a tool's result row, does not make that line count. Muse Code can also hang indented rows right under its working line with no `└` over them, as the line that sums up what it is thinking about; the working line counts over those too (MSG-48). Where the screen is narrower than the working line, Muse Code cuts it at the right edge; a line cut after its time still counts. Where a running command's line is wider than the screen even with its words shortened, Muse Code squeezes out the mark at its start; the line still counts while it starts with a word, ends with its time in parentheses and `esc to interrupt)`, and reaches the screen's right edge. An answer starts with the same mark drawn bold, and never counts. A usage warning wider than the screen counts with every row the CLI wrapped it onto: each line under it that starts with the word that did not fit on the line above. Queued input is never such a row. `Idle` under the CLI's header, a question it answered, the end of an earlier conversation, or the bottom border of a card it printed into the conversation, as `/usage` does over a live input box (MSG-48). The reader skips indented text and blank paragraph breaks when it looks for the answer marker. An answer taller than the screen leaves only its indented lines over the frame, its marker scrolled away; with no working line over the frame, that reads as `Idle`. Where no frame is drawn, `Blocked(Auth)` while all of its sign-in choices show, and `Blocked(Permission)` while its question about trusting the workspace shows. Part of a frame on the screen reads as None. Muse Code reports an answer that asks the person something as a question, although its turn has ended. Such a report reads as `Done` only after Muse Code redraws both borders and the prompt of the idle input box in one frame. A permission request still requires an answer.
  - Codex's `own.background_footer` stands for that footer with `${count}` for the count and `${s}` for a plural's ending: it must contain `${count}` exactly once, and no placeholder other than these two.

### Sessions

The driver reads its CLI's native history. `history.rs` matches sessions by folder and ID and chooses titles.
The daemon decides when to resume. Within the kernel, only `runtime` creates and removes run folders.

#### Session file

`<run folder>/session` holds the ID followed by a newline. An optional second line holds the absolute transcript
path and a newline. An empty file means no session is selected. A file over 4 KiB is unreadable.
`SessionRule::check` requires exactly one `${session_id}` and no other placeholder in `session.resume`.
`session::resume_args` substitutes the ID.

- If the run's `session` file points to a path that does not yet exist, the kernel treats the session as
  unsaved. For a CLI with `session.new`, the resume begins a new session instead (LIFE-24).
- Hooks and the daemon lock the same empty `session.lock` file before updating the session (START-16).
  The daemon holds the lock from the read through replacement. It leaves an unreadable file or a matching
  ID alone. The lock is independent of the `resume-token` file. Hooks can still write for older runs that
  have neither file. Only runs with a session lock accept session IDs from the terminal.
- The kernel writes the session report to a private temporary file and calls `files::sync_to_disk` once on that file. Then `files::replace_private_file` in base renames it over the session file. Readers see either the complete old report or the complete new one. The kernel does not sync the containing folder, so the session file may still contain the previous report after a system crash or power failure.
- On Windows a session variable's name is compared without case.
- A hook never creates the run folder. A late hook from a removed run writes nothing.

#### History and session IDs

- History readers use the selected CLI's effective configuration, environment and arguments.
  Grok Build's reader takes its sessions from `GROK_HOME` or `~/.grok` in either of its two layouts:
  `agent-host/sessions/<id>/` with the folder in `meta.json`, or `sessions/<folder>/<id>/` with the
  folder percent-encoded in the name. A Grok Build session counts as saved once a prompt was sent in
  it.
  They return sessions saved in the requested folder and read the CLI's stores without
  writing the session data.
- `SavedSession.title` uses the saved native name when available and falls back to the existing
  session preview. The Claude Code and Pi readers find names between the transcript's
  head and tail windows, so later output does not hide a saved rename.
  Muse Code looks up an individual session's first prompt in its transcript when the index has
  no displayable title for it. The saved-session catalog reads the index.
- A session ID uses the CLI's native spelling. The driver's `Session::canonical_id` validates the ID and returns its
  canonical form. By default, it accepts UUIDs. `Cli::canonical_session_id(text)` reads an ID of that CLI's;
  `Catalog::canonical_session_id(text)` reads one whose CLI is not known, in any CLI's form. UUIDs are lowercase.
  OpenCode uses `ses_` followed by 1 to 64 ASCII letters or digits. Kiro V3 uses `sess_` followed by a lowercase UUID.
  Devin accepts a UUID or two lowercase ASCII words joined by one hyphen, such as `pickled-fighter`. The word pair,
  including the hyphen, can contain at most 64 characters.

#### Hooks and lookup

- `facade hook` (`hooks.rs`) takes any event and words. It finds the run folder (from a file path in the command or
  `FACADE_AGENT`) and the CLI (`--cli`, a word naming a built-in CLI, or the agent's record), then hands the driver
  the event, the words after it, the input, the environment and the folder:
  - `Cli::on_hook(&Hook) -> HookOutcome` passes a hook to the CLI's driver. `HookOutcome.session` specifies how to
    update the session file. `SessionChange::Set` carries the reported session. `SessionChange::Clear` clears the
    recorded session. `SessionChange::Ignore` leaves the file unchanged.
  - By default, drivers use `session_start(&Hook)` to read `session_id` and `transcript_path` from a `SessionStart`
    event. Antigravity's driver reads `conversation_id` or `conversationId` from the title command's input when
    `product` is `antigravity`. For Qoder runs started by earlier versions, the driver extracts the main
    conversation's session ID and transcript path from the prompt submission event. Claude Code's driver ignores
    background jobs. Muse Code's driver ignores session IDs from subagents. The drivers for Grok Build and Kiro check
    that the hook belongs to the run.
  - `save_session(cli, run, change)` applies the change to the session file. It records a session only if its ID matches one of the CLI's accepted formats.
  - `SessionChange::save(run)` applies the change without that check. Antigravity's driver calls it before it runs the
    person's own title command, which can take long, and then returns `Ignore`.
  - `run_folder(runs, agent)` finds the agent's single run folder. `SESSION_FILE` names the session file in the run folder.
- The daemon and `runtime`:
  - Run preparation finds the file with `run_folder` and `SESSION_FILE`, and writes the session a resume continues with `write_session_file(path, Some(&Reported::saved(id)))`. If the write fails, the start fails.
  - `runtime` reads the file with `read_session_file(catalog, path) -> SessionFile`. The possible results are `Session(id)`, `NoSession`, `Missing` and `Unreadable(why)`.
  - The store retains a session only if `Catalog::canonical_session_id(text)` returns its ID unchanged.
  - `Cli::saved_sessions(folder: &Path, environment: &Env, arguments: &[String])
    -> Result<Vec<SavedSession>, ErrorBody>` reads the selected CLI's history.
    Each result has a session ID, folder and optional title and activity time. The daemon checks
    which sessions are in use and lists the available resume targets.
  - `Cli::saved_session(folder: &Path, environment: &Env, arguments: &[String],
    id: &str, report: Option<&Path>) -> Result<Option<SavedSession>, ErrorBody>`
    finds the full canonical ID in the same native history. `runtime` calls it on the machine that holds the record,
    with the launch context the daemon gives it and the run's session report file, if there is one. A matching report
    can locate the original Claude Code, Codex, Pi, Qoder or Oh My Pi transcript. The same native eligibility checks
    apply, and the supplied launch context is used when the report cannot locate a session.
  - Copilot uses `--config-dir`, `COPILOT_HOME` or the default `.copilot` directory in that
    order. The session directory and `workspace.yaml` must agree on the exact UUID, the
    workspace must match the launch folder, and the journal must show a persisted visible
    primary user message. The session-start hook supplies the live ID.
  - The kernel's `Cli::relay_owner(&NativeRelay) -> Result<RelayOwner, ErrorBody>` asks the CLI's driver whether a
    relay without a run credential belongs to the run, another session of the same CLI process or another program. The
    daemon first verifies that the run's CLI process is a live ancestor of the relay. The driver checks the
    intervening processes. By default, a relay without a run credential does not belong to the run. If the CLI supplies
    a session ID in the call's `_meta` field or in the relay's environment and the run has a recorded session ID, the
    two IDs must match. The recorded ID must be in canonical form. If the run has no recorded ID yet, Muse Code's
    driver checks whether the CLI process has that session open.

### Wiring

The driver builds the CLI's MCP entry and hook commands. The kernel coordinates setup through
`LaunchPlan`. The [security rules](../spec/security.md#rules) govern credentials and shared files.

#### Preparing a run

1. `Launch::prepare` fills the plan. `LaunchPlan::give_tools` skips the builder without a relay. Otherwise it
   records success or the reason for failure. The driver sets `captures` for session reporting. The kernel also
   sets it when the launch determines the session ID.
2. The driver lists shared project files in `LaunchPlan::shared_files` and calls `share_tools` for a shared tool
   entry. Before writing private files, `runtime` calls `Cli::on_start` with `Some(true)` for shared tools or
   `Some(false)` otherwise. Only an error with `Some(true)` triggers a retry without tools. The kernel keeps the
   paths from both plans for cleanup. A separate Grok Build hook failure adds a warning. On recovery, `None` asks
   the driver to identify the shared files without changing them.
3. On exit or launch failure, `Cli::on_end` receives only the files that no other run of this CLI may read.
   The driver removes only its unchanged entries, even after reformatting (START-39, START-69). Drivers recognize
   earlier formats. Grok Build uses `toml_edit` for the home configuration. Comments immediately above the table
   go with it.
4. After releasing shared entries, remove the private files needed only while running. On exit or a failed resume,
   keep `session`, `launch-notes.json` and any legacy `entry-refused` note. A failed initial start removes the
   whole run folder (START-55, START-56).

#### Credentials and inheritance

- For a per-run entry the driver passes the token from `runtime` in `--run-credential`. Debug output for `Run`,
  `Relay`, `LaunchPlan` and `CommandLine` omits the token, command, environment and file contents.
- Neither Antigravity's plugin entry nor the shared entries of Devin, Grok Build, Kimi Code and Kiro store a run
  identity. They get the credential from `FACADE_RUN_TOKEN`. A process that inherits the token and starts the entry
  attaches to that run. Facade Framework strips the token before starting another agent. For shared entries,
  the Unix launcher checks the credential format. On Windows the relay checks it directly (SEC-21, SEC-42,
  SEC-43). Antigravity's separate launcher starts a Guest relay only when no run credential is present.
- No entry names the daemon socket. Each names the home in `FACADE_HOME`. Muse Code resolves `${FACADE_HOME}`
  from the environment at launch (START-67).

- OpenCode's driver gives the run's inline configuration and its CLI configuration through the settings the kernel
  records and restores for a child launch. The server entry holds no credential: the run's credential is in the run's
  own environment as `FACADE_RUN_TOKEN`, which the shared launcher reads. A child launch from a run an earlier
  version started, whose record in `FACADE_LAUNCH_ENV` the kernel cannot read as a setting, loses that variable
  instead, so the old run's credential reaches nobody (SEC-22, START-57).
- OpenCode's prepare leaves another run's session plugin (a `facade-session` folder under the runs root, not this
  run's) out of the inherited plugin list. Copilot's prepare likewise leaves out another run's
  `copilot-instructions` folder.

#### CLI settings and hooks

Drivers merge settings in memory and change only entries Facade Framework owns.
They leave unreadable settings untouched and cannot use them for session reports. They recognize a managed
server by the program `facade-mcp`, a hook by the CLI's `facade hook`
command and a managed file by its opening marker. Hook commands use `facade` or `facade.exe` and end with
`--home` and the run's home (START-23, START-67). See [startup](../spec/startup.md#rules) for managed
instructions (START-5), server conflicts (START-18) and tool permissions (START-20).

**Antigravity.** The driver supplies a private workspace root with `--add-dir`. The run's plugin is always named
`facaderun`, so its server is `facaderun_facade` and a project's own `facade` plugin stays beside it. The project
stays unchanged. On Windows the driver passes an enabled title command as one literal argument unless it contains
a double quote, CR or LF. In that case it leaves settings alone and gets no session report this way.
Antigravity's driver runs the person's title command with `/bin/sh -c` on Unix or `cmd.exe /d /s /c` on Windows
from its title hook, sending Antigravity's title input to the command on standard input.

**Codex.** The run's server comes from `-c` overrides. Codex merges them field by field, so they replace the same
fields of a `facade` server the person configured, `enabled` included. The session-start hook uses the trusted
synthetic layer `/<session-flags>/config.toml` or `C:\<session-flags>\config.toml` on Windows regardless of
drive. Existing `hooks.json` hooks retain their one-time review.

**Devin.** Runs share `.devin/mcp_config.local.json`. The private `--config` supplies the session hook and
tool approvals. In-process servers inherit the run credential. Devin takes the nearest project folder first and its
own files before imports, so the shared entry replaces nearly every other `facade` server. Children inherit the
configuration folder. The driver looks for `devin/cli/sessions.db` before `devin/sessions.db`.

**Grok Build.** A project entry in `.grok/config.toml` keeps sign-in, sessions, trust and memory in place.
Grok Build merges the servers it imports from Claude Code's `.claude.json` or Cursor's `mcp.json` below its own
configuration, so the project entry replaces an imported `facade`. See LIFE-48 for `-s` and `--resume`.

Grok Build's `.grok/hooks/facade.json` invokes `facade hook session-start --cli grok --home <home>`.
  The whole JSON entry names the Facade home and contains no run ID, session path or credential. `FACADE_AGENT`
  selects a candidate. The driver follows the hook process's parent chain up to the keeper identified by this
  Facade home's lock, checking each ancestor's PID and start time. The first Grok Build process it encounters
  must be a direct child of that keeper. That process's `FACADE_AGENT` must identify the agent whose run
  folder the hook selected. If any check fails, the hook leaves the session file unchanged (LIFE-48). The
  driver adds the MCP server entry and the hook independently. A conflict with either leaves the other entry
  and the person's settings intact.

**Kimi Code.** Runs share the entry `facade_managed` in `.kimi-code/mcp.json`. The name leaves `facade` free for a
server of the person's own. The driver writes the entry in the starting folder. It also writes the entry at the checkout
root unless the root is the starting folder or the checkout contains the person's home folder. Kimi Code normally
reads one of these files (START-39). When resuming a session, it may read the file in the original folder instead.
Local MCP servers that Kimi Code starts inherit the run credential when it is set. `KIMI_MCP_STARTUP_WAIT_MS` lets
Kimi Code wait for the servers before processing the first message. The driver leaves the person's hooks alone and takes the session from OSC 7577 (START-16).

**Kiro.** Kiro starts with `kiro-cli chat --v3`. Only runs given shared tools add `--agent facade` and set
`FACADE_RUN` for the session hook in `.kiro/agents/facade.json`. Neither a native profile selected by the person
nor a launch rebuilt without tools gets those additions. The shared agent can resume `facade` and legacy
`facade-<16 hex>` sessions (START-60).

**Muse Code.** The driver registers the run's server with `-c` as `facade_managed`, because Muse Code does not start
with two servers of one name. A `facade` server in the person's settings or in a trusted project's `.mcp.json` loads
beside it. Its relay acts as this agent only if the session evidence proves it (SEC-25). `PermissionRequest` approves
the run's tools by full name. Hooks lack the run environment, so `session-start` and `approve` carry `FACADE_AGENT`,
and `approve` carries the server's name. `PreToolUse` answers only in runs that 0.1.0 or 0.1.1 started. Other tools
keep native approval. The driver reads the person's hooks from `$XDG_CONFIG_HOME/muse/settings.json`. Unless
`XDG_CONFIG_HOME` is an absolute path, it reads `~/.config/muse/settings.json` on Unix or
`%USERPROFILE%\.config\muse\settings.json` on Windows. It filters old Guest hooks without editing the person's files
(START-29).

**Oh My Pi.** A local plugin supplies tools. An extension reports sessions and suppresses successful connection
notices for the managed server. Failures and tool notifications remain visible. The overlay sets
`mcp.shared: false`, `mcp.idleStopMinutes: 0` and `terminal.programStatus: true`.
Oh My Pi reports its state only through OSC 7501. The overlay stages long pastes as attachments and disables
updates on unattended launches with YOLO on. The person's settings select the input layout.
A `facade` server that the person set up or that Oh My Pi imports from `.codex/config.toml` loads beside the run's
plugin. A relay that Oh My Pi starts directly acts as this agent (SEC-25).

**OpenCode.** `OPENCODE_CONFIG_CONTENT` gives the managed server priority. The driver puts the tool allowance
after the person's rules in `permissions` or the legacy `permission` map. `OPENCODE_CLI_CONFIG_CONTENT` disables
tabs and sets an existing `tabs.mode` to `off`. The driver keeps other inline settings, takes plugins from inline
settings, `cli.json` or the fallback `tui.json`, then appends the session plugin. Child processes inherit the
overlay. Before starting another agent, Facade Framework removes this run's session plugin by its full path.

**Pi.** The run extension registers the server as `facade` and defers tool exposure. The person's entries keep
their own exposure settings. Pi takes a `facade` server in its MCP files instead of the extension's and refuses a
second registration by an extension. The driver recognizes the old Guest extension by its first line and leaves the
person's file intact (START-32).

**Qoder.** A private MCP file and settings overlay supply the server and `SessionStart` hook. Trust granted
after opening a session cannot trigger a blocked hook (START-37). The driver passes the requested model
unchanged. Qoder falls back to `auto` for unlisted models and reads custom providers only from settings files.
A single project `facade-mcp` entry named `facade` supplies the diagnostic path if relay verification fails.

**Qwen Code.** A private MCP file supplies the server. A run file takes the place of the administrator's system
settings, keeps what they hold and adds the `SessionStart` hook (START-74). A Qwen Code that the agent starts in its
shell inherits that file. `QWEN_CODE` in the hook's environment tells the two apart, and the driver ignores the
nested one's reports (START-17).

## Invariants

- A session hook that names a CLI consults only that CLI's rule file. For compatibility with older
  commands that omit the CLI name, the hook consults all built-in rule files to detect background jobs and sessions
  that belong to other runs. If any of those rules is invalid, the hook cannot verify ownership and does not save the
  session ID. The `instructions` and `approve` hooks each read one rule.

- An error that answers a person's or an agent's request is an `ErrorBody`, which has the code and the words they get.
  Any other reason in words is a `String`, and its caller puts it in a launch note, a log or an `ErrorBody`.
- No `cfg` by system. What differs by system is data, chosen by `facade_base::system::SYSTEM` at run time.

## Change guide

- Change the Rust type that owns a field. If an earlier build would reject or misinterpret the change, increment
  `FORMAT` in `interface/mod.rs` and update `format` in every rule file (SET-19).
- From `framework/`, regenerate `crates/kernel/schema.json` and the CLI rule reference with
  `FACADE_REGENERATE=1 cargo test -p facade-kernel --lib the_schema`. The same test without the variable checks both.
- Keep what only one or two CLIs need in their drivers ([ARCH-6](architecture.md#rules-between-islands)). Before you add
  a question to the drivers or make an exception, obtain the owner's approval and record it.
- If one CLI exposes a bug in the input box reader or the typist, fix it in the code path all CLIs use. Do not add
  a separate branch for screens that only this CLI displays, even if the code never names the CLI. If one CLI needs
  special handling, put that logic in its driver's answer to a question the kernel asks every driver, such as
  `before_typing`.
- To distinguish what the CLI drew from what a person typed, look only at where the screen changes after a
  keystroke or after the typist enters the message symbol (📨). Do not look for horizontal lines or borders, and
  do not classify text by character type. A person can type the same characters the CLI uses to draw its interface.
  `text_on_other_rows`, `plain_landing`, `emptied` and `empty_prompt` still use some of these checks.
  Do not copy or extend those checks.
- Run `scripts/test-all.sh target/kernel.log -- --locked -p facade-kernel`, then the
  [driver tests](drivers.md#change-guide). The kernel tests that need drivers build separately as `--test runtime`.
