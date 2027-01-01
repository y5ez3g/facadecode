# CLI drivers

This page defines what a driver does for its CLI, and how to add a CLI or remove one. Each built-in CLI has a page of
its own in this folder, `<cli>.md`, that describes what its driver does.

Read this page before you add a CLI, remove one or change what a driver does. Then read that CLI's page. For the traits
a driver implements and the crate's boundaries, see the [drivers island](../islands/drivers.md).

## How Facade Framework starts a CLI

A CLI runs the way you set it up.
Facade Framework makes an exception for only two reasons: you turned YOLO on, or nobody is there to answer.

| How the agent starts | Approvals and sandbox | Facade Framework's own tools | Questions and updates at the start | Agents it can reach |
| --- | --- | --- | --- | --- |
| YOLO off, whoever starts it | As you set up the CLI | Never asked about | Left alone | Those of its own tree: the first agent and all that were started from it |
| YOLO on, started in front of you (`facade start`, VS Code) | Off, where the CLI can | Never asked about | Left to you | All, on every connected machine |
| YOLO on, started in the background (`facade start -d`, `facade resume -d`) or by an agent (`start_agent`) | Off, where the CLI can | Never asked about | Turned off or answered if they would hold up the first message | All, on every connected machine |

- **Why it answers questions for you.** An agent started in the background gets its task as the first message. If the
  CLI first asks whether to trust the folder, the task waits for someone who is not there. With YOLO on, Facade
  Framework turns such a question off with the CLI's own switch or, where there is none, answers it once. That is its
  only reason, and it ends with the first message.
- **What that costs.** In a trusted folder a CLI also loads what the repository brings, such as hooks and MCP servers,
  and those can run programs. Do not start an agent in the background with YOLO on in a repository that you do not
  trust.
- **What it does not cover.** Some questions have no switch, and each CLI's page names them. With YOLO off, a CLI can
  still ask about Facade Framework's own tools if it takes such a permission only from your own settings, because Facade
  Framework does not change those. An agent that started the waiting one gets a notice after 30 seconds and can answer.
  If you started it, check `facade list`, which shows `Waiting for you`.
- **Why one switch does both.** A `facade` command typed in an agent's terminal acts as you. With YOLO off, the CLI's
  own approvals and sandbox stand in front of it. If approvals were off and only the reach were limited, an agent could
  get past the limit by typing a command. Oh My Pi and Pi ask for nothing unless you set them up to, so there the limit
  covers only Facade Framework's tools.
- **Agents can do what you can.** An agent can read another agent's screen, type into it and answer its questions,
  approvals included. Facade Framework limits which agents it can reach, not what it can do with them.
- **The command line counts as you, MCP as an agent.** Nobody can tell who typed a command, so no rule depends on it.
- **What a CLI saves is the CLI's business.** Facade Framework hands over your choices, such as trust or an effort,
  through the CLI's own options. Some CLIs keep them for later sessions.

## What a driver does

Use what the CLI supports, and use it well. Where a CLI does not support something, connect to it the way any other MCP
server would. Do not force it.

A driver has three jobs, which come to seven things:

| Job | Thing | What the driver does | Where |
| --- | --- | --- | --- |
| Start | 1. YOLO | With YOLO on, turn off the CLI's approvals and its sandbox, as far as the CLI's own options go. On an unattended start, also keep the CLI's startup dialogs away from the first prompt: turn each one off for that run through a documented option, or press the answer where there is none. | `launch.yolo` in `<cli>.json`, `launch.rs` |
| | 2. Approvals | With YOLO off, leave the CLI's own defaults alone, whoever starts it: the CLI asks and the person answers in its terminal. Allow only Facade Framework's own tools in advance, where the CLI has a way to. | `launch.rs`, `tools.rs` |
| | 3. MCP server | Give the CLI Facade Framework's server through the CLI's own configuration. The server's instructions reach the model only as the CLI passes them on. | `launch.rs`, `tools.rs` |
| | 4. Session ID | Say where the CLI keeps its sessions, so Facade Framework can list them and read the one a run reported, and resume it with the CLI's own option. | `session` in `<cli>.json`, `launch.rs`, `session.rs` |
| Type | 5. Delivery | Say where the CLI's typing differs from the general rules, such as the pause before Enter. | `typing` in `<cli>.json` |
| Read | 6. State, dialogs and the card | Say what the CLI's screen looks like while it works, waits or asks. | `reading` in `<cli>.json`, `mod.rs` |
| | 7. Refinements | Correct what would otherwise mislead or bother the person. | `<cli>.json`, `launch.rs`, `mod.rs` |

A driver does not:

- answer the CLI's own questions for the person, except before the first prompt of an unattended start with YOLO on;
- hand the model text that the CLI does not take from an MCP server;
- read the person's configuration to look for another `facade` server.

Drivers do not monitor tool connections for the agent card. The [Antigravity](agy.md) driver checks the CLI's
`/mcp` panel during startup to see whether the run's server is ready for the first message. When the panel shows
`facaderun_facade` as ready, the driver requests that the panel be closed (START-47).

Everything else a driver does goes in the section "Outside the seven" of its CLI's page, with the reason it stays. Ask
the owner before you add to that section.

To test a design, imagine deleting the CLI's folder. If that leaves shared code that no CLI uses, the design is wrong.
For example, a branch that only one CLI's screen can trigger becomes dead code when you remove that CLI, even if
the code never names it. If one CLI exposes a bug in shared code, fix it in the code path all CLIs use. Do not add
a separate path for that CLI. If one CLI needs special handling in shared code, ask every driver the same question at
the same point. The driver for that CLI supplies the answer. For example, before each message the kernel calls
`before_typing` on the CLI's driver. When Qwen Code hides its cursor, its driver asks the typist to tell Qwen Code
that its terminal has focus. The owner approves each new question and each answer that fewer than three CLIs give
(ARCH-6).
Code that only one CLI needs goes in that CLI's folder. Code that two drivers share goes in base as a library.
Outside the drivers and base, anything that serves only one or two CLIs requires the owner's approval. `SHARED` in the
[boundary tests](../../../framework/crates/drivers/tests/boundary.rs) lists each exception and explains why it is
needed. No code that runs agents knows a CLI by name ([ARCH-6](../islands/architecture.md#rules-between-islands)).

## Adding a CLI

A CLI and the dialogs it shows are added together, in one folder, `framework/crates/drivers/src/<cli>/`. The build
finds the folder and registers the CLI, and the tests find its recordings, so the kernel, the daemon and the
`facade` program need no change. They know no CLI by name.

1. Add `<cli>.json`. The [CLI rule format](../spec/interfaces/cli-rule-format.md) describes the file. Start
   it with `"format": 1`, then add `catalog`, `program`, `launch`, `session`, `typing` and `reading` in that
   order. All six sections are required. Use the file stem for `catalog.cli`. Choose unique values for `catalog.order`
   and `program.name`. Use the optional final section, `own`, for values that only the driver's Rust code reads. Define
   its fields in the `Driver` struct, as
   [Codex](../../../framework/crates/drivers/src/codex/mod.rs) does. Omit `own` if there are no such fields.

   For a CLI that ships with Facade Framework, create `settings.jsonc` next to `<cli>.json`. This file supplies the
   CLI's section of the `facade.json` template (SET-2). Without it, the CLI counts as one for tests, and no release has
   it. Start with comments explaining what Facade Framework provides for each run and why. Then add the CLI's entry in
   `clis`. See
   [Claude Code's settings.jsonc](../../../framework/crates/drivers/src/claude/settings.jsonc) for an example.
2. Add `mod.rs` alongside `<cli>.json`. The build fails without `mod.rs`. Add other Rust files as needed for behavior
   the rule file cannot describe. Use the test CLI's [`mod.rs`](../../../framework/crates/drivers/src/fake/mod.rs) and
   [`launch.rs`](../../../framework/crates/drivers/src/fake/launch.rs) as templates.
   - Start `mod.rs` with `//! <display_name>.`, using the value of `catalog.display_name`. Define
     `pub(super) struct Driver` so the build script can register the type. Put `#[derive(Deserialize)]` and
     `#[serde(deny_unknown_fields)]` immediately above the struct, in that order. Declare each additional Rust file as a
     private module, for example `mod launch;`.
   - Implement `Program`, `Tools` and `Reading` for `Driver` in `mod.rs`. You can put `Tools` in a separate
     [`tools.rs`](../../../framework/crates/drivers/src/muse/tools.rs) file. Use an empty `impl` where the
     defaults suffice.
     - `Program` builds the command from the program that the kernel found. Implement `Program::command` if the CLI's
       installer puts a wrapper on `PATH`, or puts the program in a folder that `PATH` lacks.
     - `Tools` handles the CLI's hooks and checks whether a relay without a run credential belongs to the run.
       `facade hook <EVENT> [ARGS]...` hands every word to the driver. By default, a relay without a run credential
       does not belong to the run.
     - `Reading` interprets the CLI's screen and status reports when the rules in `reading` are insufficient. Implement
       `Reading::shown_wait` if a notice's position determines whether the CLI is waiting, or if a menu shows that the
       CLI is waiting but the driver cannot tell why. If the CLI omits its status glyph from the window title when the
       terminal accepts its status reports, implement `Reading::window_title`.
   - In `launch.rs`, implement `Launch` for `Driver`. `Launch::prepare` configures tools, merges settings and sets up
     session reporting. Implement `Launch::setting` if a configuration override can select the model or reasoning
     effort. If runs of this CLI share entries in project files, implement `Launch::on_start` to add them and
     `Launch::on_end` to clean them up.
   - In `session.rs`, implement `Session` for `Driver`. `Session::history` reads the CLI's saved sessions. Implement
     `Session::read_reported` where the session a run reported is not in that listing. Implement
     `Session::canonical_id` if the CLI's session IDs are not UUIDs.
   - Keep code shared by `launch.rs` and `session.rs` in `mod.rs`. Neither module may depend on the other.
   - Keep all Rust files except those in `tests/` directly in the CLI's folder. Start each file with a
     `//!` comment describing its purpose. Keep tests for the CLI's native formats in the files they test.

   Only `Launch::prepare` and `Session::history` are required. Every other method in the five traits has a default
   implementation. The default screen reader uses the rules in `reading`. See the [driver
   operations](../islands/drivers.md#a-clis-driver).
3. Describe each dialog the CLI shows in `reading.dialogs` of `<cli>.json`. Add a case-insensitive Rust regular
   expression. Match a whole row. Use `controls` for key hints, including instructions that wrap across adjacent rows.
   Use `notices` for search and sign-in notices. The reader checks the last six nonblank rows for both `controls` and
   `notices`. Use `lists` only for a complete row of keyboard instructions in a searchable list or a line that shows a
   shell command is running. The reader checks every row for these patterns (MSG-59). A match can hold delivery, change
   its failure reason, show Waiting for you and pause startup (MSG-30, MSG-48, START-45).
   If the CLI has a shell mode, add a dialog pattern that matches the text identifying that mode. Otherwise, the CLI
   could run a message as a command. If the CLI routes keyboard input to a running shell command, also add a pattern for
   the line that shows the command is running.
4. Add the CLI's recordings to `framework/crates/drivers/src/<cli>/cases/`. The tests use the folder name `<cli>` to
   identify the CLI, so different CLIs can use the same file names for their recordings. Remove private data without
   moving columns.
   - `dialogs/`: one JSON recording for each dialog. Copy the fields from
     [an example](../../../framework/crates/drivers/src/claude/cases/dialogs/claude-2.1.348-chrome-120x30.json).
     Keep the
     terminal size and encode the CLI's UTF-8 output from startup through the last complete draw as the JSON string
     `output`. Set `hold` to `true` for a dialog and `false` for an ordinary screen. The test replays the output in a
     fresh terminal. It checks for a match in `controls`, `notices` or `lists` separately from the full wait check.
     Both checks default to `hold`. If only `menus` or the driver identifies the dialog, add `"controls": false`.
     Use `wait` to specify whether the CLI is waiting or what it waits for, such as `"question"`.
     Include an ordinary screen to guard against false matches.
   - `input/`: lists of screens, each with a `label` and either its `rows` or the `output` that draws it over the
     screen before it. The replay test rejects empty lists and files that do not follow this format. For each CLI that
     ships, include at least one screen here that the test can decode and check. Test-only CLIs such as `fake` need no
     recordings in `input/`. Say with `expect` what the message box holds: `usable`, `draft`, `interaction` or
     `unknown`. By default, only `interaction` means the CLI is waiting. The tests also vary the layout, notices
     and text styling. These fields are optional:
     - `wait` says whether the screen waits, `true` or `false`, or what it waits for, such as `"question"`. It takes
       precedence over `expect`.
     - `controls` says whether the screen matches a pattern in `controls`, `notices` or `lists`.
       The test checks this separately from the wait.
     - In a file whose name ends in `-platforms.json`, screens whose labels are the same up to the first `/` are from
       one terminal. `learns_box` is `true` on a one-row draft from which the test learns the message box, and
       `shown` is the line the box shows where that is not the text typed (MSG-60, MSG-61).

     `dialog-variants.txt` beside the folder lists the changes under which a recorded dialog is lost, and the test
     requires exactly that list.
   - `input_box.json`: input boxes recorded across wraps, folds and scrolling (MSG-34). `text` is the message on the
     screen `now`. Set `folded` to `true` where the box shows a marker in its place.
   - `state/`: state examples, for a CLI that reports its state on screen.
   - `typing.txt` (optional) records the expected waits and the bytes to write to the terminal for each test input. If
     you include this file, the typing test checks the waits and bytes produced by the CLI's `typing` rules against the
     recording. See [Codex's typing.txt](../../../framework/crates/drivers/src/codex/cases/typing.txt) for an example.
   - `terminals.json`: the terminal of each raw recording, a `.log` or `.vt` file, as
     [Codex's](../../../framework/crates/drivers/src/codex/cases/terminals.json) has them. Leave it out when
     there are none.
   - `replays.json` (optional) lists the cases for `every_recording_gives_its_right_values`. Each row names a log
     and the last record to play. For each message, identify the records that show its opening symbol, its body and
     its submission, where available. The test waits for the agent to send the corresponding input before playing
     each of those records. It also checks delivery, the agent's state and the text on the card.
   - `starts.json` (optional) lists the cases for
     `start_42_the_prompt_waits_for_the_input_box_in_recorded_starts`. Set `last` to the first record that shows
     the input box ready for the first prompt. The test checks that the actor releases the prompt at that record.

   Each test skips a CLI if the corresponding file is missing.

5. From `framework/` run `scripts/test-all.sh target/drivers.log -- --locked -p facade-drivers`. Look in
   `target/drivers.log.full` and `target/drivers.log.stderr` for failures. `cargo fmt` does not reach the CLI's folder,
   so run `rustfmt --edition 2024 --check crates/drivers/src/<cli>/mod.rs` as well.
   Run the [workspace checks](../../../CONTRIBUTING.md#facade-framework) before sending the change. They include
   daemon settings and the scenarios for startup, resume and the CLI list.

Then write the CLI's page in this folder. Name it after the CLI's folder and cover the seven things in order, as [Kiro's
page](kiro-cli.md) does.

## Removing a CLI

Removing a CLI is the owner's decision. Record it in the [change register](../changes/README.md).

1. If the CLI's driver adds shared entries to project files, as Devin's, Grok Build's, Kimi Code's and Kiro's do, decide
   with the owner what happens to the entries left in people's projects. The driver does the cleanup (START-39), so no
   build without it removes them. Name the file in the release notes, or keep the driver for one more release.
2. Delete `framework/crates/drivers/src/<cli>/`. The build registers CLIs by folder, so there is no list to edit.
3. Run the [boundary tests](../../../framework/crates/drivers/tests/boundary.rs). They name each rule field and each
   question to the drivers that fewer than three CLIs still use. Move what it is for into the drivers that remain
   (ARCH-6). Then run `ci/check_islands.py`. It names the entries of `framework/islands.json` that only this CLI's
   driver used. Delete them.
4. Search `framework/tests/`, `framework/crates/` and `ci/cases.json` for the CLI's ID and display name. Remove the
   scenarios and stand-ins that exist only for it, and give shared tests another CLI. Update the expected MCP responses,
   because the tool definitions list the built-in CLIs.
5. Remove it from Facade Extension: its icons, its entry in the settings schema and the texts in `extension/l10n/`.
6. Update the documents. Delete the CLI's page. Remove the CLI from the `type` values in
   [settings](../spec/interfaces/settings.md), from the rules that name several CLIs and from the compatibility lists in
   the README and its translations. The root README changes only with the owner's approval. Keep the ID of each rule
   that covered only this CLI, mark it "Retired" and never reuse it. Because the CLI's page goes, list those IDs in
   [startup](../spec/startup.md) or [security](../spec/security.md), by prefix.
7. Check what people who used the CLI see. An entry in `facade.json` keyed by its ID and without a valid `type` shows as
   unavailable, as `agent` does since Cursor was removed (SET-18). An entry whose `type` is `custom` keeps working.
   Ended agents of the CLI leave the resume list (LIFE-23).
8. Run the same checks as for adding a CLI.
