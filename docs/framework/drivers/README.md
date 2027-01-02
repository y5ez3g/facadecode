# Add a built-in CLI driver

Use this guide when you want Facade Framework to start a CLI, deliver messages to it and resume a session.
For a command with your own arguments, a [custom entry](../spec/interfaces/settings.md#fields) may be enough.
To [remove a CLI](../islands/drivers.md#removing-a-cli), check cleanup before deleting files.
To fix an existing driver, start with its `<id>.md` here and its failing case in `framework/crates/drivers/src/<id>/cases/`.

## What to put in the pull request

- **Files.** In `framework/crates/drivers/src/<id>/`, include `<id>.json`, `settings.jsonc`, `mod.rs`,
  `launch.rs`, `session.rs`, tests and `cases/`. Explain the CLI's special behavior in
  `docs/framework/drivers/<id>.md`.
- **Checks.** Run the driver tests, startup and delivery replays, and the workspace checks below. Show that
  an incorrect expectation makes the test fail on your new case.
- **Evidence.** Show a fresh session, a single delivery and the same conversation after resume.
  Show what happens with a draft and an open question. Label each result as a stand-in, replay or live test.
  Mark any missing checks as untested. You can submit a PR without access to a live account.

[Discuss the change or cite a rule](../../../CONTRIBUTING.md#before-you-start). Name the CLI, version and OS.
Use the [public contribution workflow](../../../CONTRIBUTING.md#branches-and-history). Maintainers handle the
change ID and commit trailer. You can start offline with the repository and its build tools.

## 1. Run a stand-in through your driver

Work in `framework/`. Start from the test driver in `crates/drivers/src/fake/`. First run the test program
through **your** driver. You need no CLI account or model. Keep this work in the new driver folder.

1. Create `crates/drivers/src/sample-cli/`. Use your own ID in place of `sample-cli` throughout. Start with
   a lowercase ASCII letter, then use lowercase letters, digits or hyphens. The name `custom` is reserved.
2. Use `framework/crates/drivers/src/fake/fake.json` as the layout for `sample-cli.json`.
   Set `catalog.cli` to the directory name and choose a display name, an unused `catalog.order` and a unique
   `program.name`. Use the real executable's name. The test below overrides it.
   Omit `legacy_entry`. Use the fake CLI's launch and session options just for this local run.
3. Adapt `framework/crates/drivers/src/fake/mod.rs` and the implementation above the tests
   in `framework/crates/drivers/src/fake/launch.rs`. Start `mod.rs` with
   `//! <display name>.` using `catalog.display_name`. Keep the default `Program` and the empty history for now.
4. Add `settings.jsonc` using `framework/crates/drivers/src/claude/settings.jsonc` as a
   pattern. Use your ID for the key and `type`. Leave out options and icons your CLI does not have.
   The build script (`framework/crates/drivers/build.rs`) registers the directory. Without the settings
   fragment, the CLI can appear in a debug build but disappears from the release catalog.

On macOS or Linux, use a clean shell with the [pinned toolchain](../../../CONTRIBUTING.md#facade-framework).
This example assumes Cargo's default target directory. It points the new entry at a stand-in
and disables every other built-in, including test drivers (DEV-30). Run it before adding
a wrapper or hooks that could start another program.

```sh
(
  set -eu
  unset FACADE_AGENT FACADE_RUN FACADE_RUN_TOKEN
  scratch=$(mktemp -d)
  export FACADE_HOME="$scratch/facade"
  mkdir "$FACADE_HOME" "$scratch/project"
  printf 'Test directory: %s\n' "$scratch"
  cargo build --locked
  bin="$PWD/target/debug"
  export HOME="$scratch"
  driver=sample-cli
  {
    printf '{"yolo":false,"clis":{"%s":{"program":"./stand-in"}' "$driver"
    for dir in crates/drivers/src/*; do
      id=${dir##*/}
      [ -f "$dir/$id.json" ] || continue
      [ "$id" = "$driver" ] || printf ',"%s":{"enabled":false}' "$id"
    done
    printf '}}\n'
  } > "$FACADE_HOME/facade.json"
  cd "$scratch/project"
  cp "$bin/facade-fakecli" ./stand-in
  "$bin/facade" start -d --name Scout "$driver"
  trap '"$bin/facade" stop Scout' EXIT
  "$bin/facade" status Scout
  for attempt in 1 2 3 4 5; do
    if "$bin/facade" screen -n 100 Scout | grep -F 'Facade Framework test CLI'; then exit 0; fi
    sleep 1
  done
  exit 1
)
```

Look for `Facade Framework test CLI` in the output. If it never appears, check the status printed by the
script and the ID and program path in the temporary settings. After a successful start, the subshell tries to
stop Scout on exit. Wait for the test services to stop before removing the printed directory.

On Windows use the [PowerShell instructions](../../../framework/README.md#try-it-in-a-temporary-facade-home)
and copy `facade-fakecli.exe` to `stand-in.exe` in the temporary project. In the test home's
`facade.json`, set `yolo` to `false` and `clis.sample-cli.program` to `./stand-in.exe`.
Set `enabled` to `false` for every other built-in, including `fake`. Start `sample-cli`
from the temporary project.

This checks registration and launch. A stand-in cannot prove that the real CLI accepts the options or that
a session resumes. Replace the temporary launch options and empty history before you submit the driver.

## 2. Connect the real CLI's features

Keep behavior specific to one CLI in its driver. Drivers cannot import each other. Leave the kernel, daemon,
keeper, relay, screen, `framework/islands.json` and the boundary checks (`framework/crates/drivers/tests/boundary.rs`)
alone for an ordinary integration. Removing the driver should leave no unused path in shared code.

If a shared change seems necessary, explain it to maintainers before implementing it. Two drivers can share a
library in base. For a new branch outside drivers and base, count the built-in CLIs that actually take it.
Calling the surrounding function is not enough. At least three must take the branch unless an exception has
been approved (ARCH-6). If one CLI exposes a shared bug, look for a fix on the path the others already use.

Choose an example for each feature. Copy only the parts that match the CLI you are adding.

| What you have to connect | Start here | Check before reusing the approach |
| --- | --- | --- |
| A server passed as a command-line setting | Codex launch (`framework/crates/drivers/src/codex/launch.rs`) | How the CLI combines settings, and which options would add a second server. |
| A per-run MCP file and project session files | Qwen Code launch (`framework/crates/drivers/src/qwen/launch.rs`) and session reader (`framework/crates/drivers/src/qwen/session.rs`) | Which settings win and how to associate the session report with this run. Qwen's focus report is specific to its terminal. |
| A project entry shared by concurrent runs | Kiro launch and cleanup (`framework/crates/drivers/src/kiro-cli/launch.rs`) | Which entries Facade wrote and which are still in use when one run ends. |
| A prompt whose meaning depends on nearby rows | Claude Code reader (`framework/crates/drivers/src/claude/mod.rs`) | Whether a matching line is part of the active dialog or old output. |

Follow the [rule format](../spec/interfaces/cli-rule-format.md). Put `"format": 1` first, then `catalog`,
`program`, `launch`, `session`, `typing` and `reading` in order. List the options the driver controls in
`launch.arguments.reserved`. Use `{}` for empty sections where allowed and omit fields set to their defaults.
Put values only your Rust code needs in the optional final `own` section. See Qwen Code's rule (`framework/crates/drivers/src/qwen/qwen.json`).

Implement the [five traits](../islands/drivers.md#a-clis-driver) for `pub(super) struct Driver`. Keep
`#[derive(Deserialize)]` immediately followed by `#[serde(deny_unknown_fields)]` above it. Match its fields
to `own`, or leave it empty. Declare `mod launch;` and `mod session;` in `mod.rs`. Only two methods have
no default, `Launch::prepare` and `Session::history`.

| Trait | What to implement |
| --- | --- |
| `Launch` | In `launch.rs` implement `prepare`. Follow the fake driver's `plan.give_tools` example to configure the server from the supplied relay. Arrange session reporting with the CLI's own mechanism. Review `setting` if options select a model or effort. Pair `on_start` with `on_end` for shared project entries. |
| `Session` | In `session.rs` implement `history`. Check a saved session from the right project and one from another project. Use `read_reported` if a reported session needs a separate lookup and `canonical_id` for non-UUID IDs. |
| `Program` | Start with the default. Override `command` for a wrapper or a special installation path. |
| `Tools` | Start with the default. Handle the CLI's own hooks here. Never assume an uncredentialed relay belongs to the run. |
| `Reading` | Start with the JSON rules. Use `shown_wait` for positional evidence. Use `before_typing` only when the CLI needs a separate readiness check before a message (MSG-33). |

Move the session implementation into `session.rs`. Keep shared helpers in `mod.rs` so neither module imports
the other. Keep production Rust files directly in the driver folder, each with a `//!` comment. Use an empty
implementation such as `impl Program for Driver {}` for defaults. A larger `Tools` implementation can live in
`tools.rs`. Use a hook only if the CLI's documented flags and APIs cannot do the job, and choose the event
that fires least often. If a workaround depends on an undocumented format or would run a hook repeatedly,
prefer documenting the limitation. Test native formats beside their parsers.
See [where other tests go](../quality/testing.md#where-a-test-goes).

### How Facade Framework starts a CLI

Apply the policy for the way the agent starts.

| How the agent starts | Approvals and sandbox | Facade Framework's own tools | Questions and updates at the start | Agents it can reach |
| --- | --- | --- | --- | --- |
| YOLO off, whoever starts it | As you set up the CLI | Preapproved where supported | Left alone | All agents in the same creation tree, including its root |
| YOLO on, started in front of you (`facade start`, VS Code) | Disabled where the CLI supports it | Preapproved where supported | Left to you | All, on every connected machine |
| YOLO on, started in the background (`facade start -d`, `facade resume -d`) or by an agent (`start_agent`) | Disabled where the CLI supports it | Preapproved where supported | Supported startup questions are suppressed or answered if they block the first message. Automatic updates are disabled where possible. Facade Framework never answers update prompts. | All, on every connected machine |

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
- **What a CLI saves is the CLI's business.** Facade Framework hands over your choices, such as trust or an effort,
  through the CLI's own options. Some CLIs keep them for later sessions.

Drivers do not monitor tool connections for the agent card. The Antigravity driver opens `/mcp` at startup
to connect tools before the first turn (START-47). Explain any behavior outside launch,
delivery, screen interpretation and refinements on the CLI's own page and flag it for owner review.

Use a disposable, trusted test folder. Prefer per-run options for unattended starts.

- Let the CLI pass MCP instructions to the model. Never search a person's configuration for another Facade
  server. Remove only entries the integration wrote and no remaining run needs. Keep secrets out of examples,
  recordings and PRs.

## 3. Collect evidence

### Offline work

If you have recordings, go straight to **Make test cases** below. Otherwise start with parser tests and the
stand-in. Automated tests use stand-ins and saved data.

Without recordings, continue to section 4 and report the missing coverage in the PR.
Adding the `settings.jsonc` entry puts your driver in the shipping catalog. If the
driver reading test (`framework/crates/drivers/tests/reading.rs`)
`every_recorded_screen_reads_as_recorded` checks no screen from your `cases/input/`,
it fails with `<id>: no recorded screen was checked`. Include that failure in your results
and list the missing cases. The check requires at least one decodable input screen.

### Optional live check

**Pending decision for external contributors.** Under ENG-24, the repository
owner must approve any run of a real CLI. This requirement also applies to external contributors and their
agents while the owner considers who may authorize those runs. Without approval, continue offline.
For an approved run, use a dedicated test account and agree on a budget before spending any model credits.

A fresh `FACADE_HOME` isolates Facade's settings. The CLI may still use your personal credentials. Use a
separate CLI profile and a disposable, trusted project. Keep your normal editor and agents out of the test.
In both terminals use the same fresh `FACADE_HOME` for this run and unset `FACADE_AGENT`, `FACADE_RUN`
and `FACADE_RUN_TOKEN` for each test command. Keep the stand-in's settings in its own
test home. Facade defaults to YOLO on. For a first check with normal CLI approvals and sandbox settings,
put `{"yolo":false}` in the new test home's `facade.json` before launch.

After replacing the temporary launch and session code, run `cargo build --locked` again from `framework/`.
In both terminals, use the full path to the `facade` executable in that build's `target/debug` directory
wherever the steps below say `facade`.

1. In one terminal, run `facade start --name Scout sample-cli` in the foreground. In the other, check
   `facade status Scout`. Note the CLI version, OS and terminal size.
2. With Scout at an empty prompt, choose a unique marker. In the second terminal, run
   `facade send -w Scout "Reply with test-431"`, replacing `test-431` with your marker.
   Check for one submission, one matching user message and one delivery receipt.
   Saving a message to the inbox does not confirm delivery. Record the session ID once the CLI reports it.
   Some CLIs report it only after the first message. Check that the CLI sees exactly one Facade server.
3. If you need a recording of the first run, copy it as described in step 5 before stopping Scout.
   Stop the run with `facade stop Scout` and resume it with `facade resume Scout`. Confirm a new process,
   the same session ID, one Facade server and exactly one copy of the marked message in the resumed conversation.
4. Capture a blank prompt, a draft, a question and the prompt after dismissal. In separate cases, offer a
   message during a draft and during a question. Verify that the draft stays intact and no message key
   reaches the question. Include the shell prompt and a running command
   taking input if the CLI supports them. Keep within the agreed budget.
5. Before cleanup, find `current` in the [screen folder](../spec/interfaces/storage.md#screen-and-state-files)
   at `$FACADE_HOME/framework/screens/<agent>/`. Copy the matching `<n>.log` and any required
   `<n>.checkpoint` to private scratch space. Check that the generation stayed the same during the copy.
   A log marked `requires-own-checkpoint` needs its checkpoint.

When you finish, stop only your test processes and check that the person's files are intact.

### Make test cases

Check the entire recording and any checkpoint for private data, including text that disappeared from the final
screen. Remove identifying text without moving columns. If the capture contains secrets, record it again with
clean inputs. Preserve cursor visibility, control bytes and read boundaries.

For a screen case, use the terminal output through a complete redraw. The log reader (`framework/crates/kernel/src/runtime/agent/actor/replay.rs`)
distinguishes length-prefixed output, resizes and synchronization events. Keep binary log headers out of JSON
`output`. For a replay, use a log that is safe to share and preserves the original record boundaries. Check
any matching checkpoint for private data too. If a delivery replay needs a checkpoint, put it next to the log
under the same stem and omit `size`. Startup replays start from a blank screen.

Save data in the driver's `cases/` folder. Start with one screen that must block delivery and one that allows it.

| File | What the test reads |
| --- | --- |
| `input/*.json` (example `framework/crates/drivers/src/qwen/cases/input/qwen.json`) | At least one decodable screen per shipping CLI. Each entry has a label, rows or output, and an expectation such as `usable`, `draft`, `interaction` or `unknown`. Consecutive output entries update the same terminal. |
| `dialogs/*.json` (example `framework/crates/drivers/src/claude/cases/dialogs/claude-2.1.348-chrome-120x30.json`) | One screen per file with `cols`, `rows`, `output` and `hold`. Use `true` for a question and `false` for a lookalike. Set `controls` or `wait` separately when the visible hint and the reason for waiting differ. |
| `terminals.json` (example `framework/crates/drivers/src/codex/cases/terminals.json`) | List each raw `.log` or `.vt` in `agent/`, `input/` or `state/` with its terminal dimensions and platform. Only JSON belongs in `dialogs/`. Logs in `replays/` use the index or checkpoint for size. |
| `starts.json` (example `framework/crates/drivers/src/qwen/cases/starts.json`) | For startup timing, name the log without its extension. Set `last` to the first record where the box can take the prompt. |
| `replays.json` (example `framework/crates/drivers/src/qwen/cases/replays.json`) | For delivery, identify the offer, symbol, body and submission evidence. If the driver requests bytes first, `first` names the next record after those bytes and must be at most `last`. Keep the log's original read boundaries. |

Under `reading.dialogs`, match whole rows with case-insensitive Rust regular expressions (MSG-59). The reader
checks the last six nonblank rows for `controls` (key hints) and `notices` (search or sign-in). It checks
`lists` anywhere, so restrict those patterns to full keyboard instructions in a searchable list or evidence of
a running shell command. Cover both the shell prompt and a running command that takes input. Test a wrapped
hint and old dialog text above the prompt.

See the [recording reference](../quality/testing.md#recordings) for variations and
the reader (`framework/crates/drivers/src/test_support.rs`) for screen fields. Use `state/` for state
changes, `input_box.json` for wraps and folds, and `framework/crates/drivers/src/codex/cases/typing.txt`
to check the exact bytes and waits. Explain any missed variations before listing them in `dialog-variants.txt`.

## 4. Run the checks and submit the PR

From `framework/` on macOS or Linux, run the isolated tests.

```sh
rustfmt --edition 2024 --check crates/drivers/src/*/mod.rs crates/drivers/src/*/tests/*.rs
scripts/test-all.sh target/drivers.log -- --locked -p facade-drivers
scripts/test-all.sh target/driver-replay.log -- --locked -p facade-kernel --test runtime -- every_recording_gives_its_right_values
scripts/test-all.sh target/driver-start.log -- --locked -p facade-kernel --test runtime -- start_42_the_prompt_waits_for_the_input_box_in_recorded_starts
```

Check the test names and pass counts in each `.full` log and the diagnostics in `.stderr`. For each new case,
temporarily change one expected value and run the matching test. If the test passes, check that it loaded
your case. A missing optional replay file can skip a whole check. Confirm that the test fails on your case,
then restore the correct value and confirm that the same test passes.

Run the [workspace checks and per-commit build](../quality/testing.md#commands).
On Windows use `scripts\test-all.ps1` for the workspace tests. Check that the CLI appears once in the shipping
catalog and the settings template for a fresh home. Existing settings stay intact (SET-2).
Add the built-in ID to the `type` row in `docs/framework/spec/interfaces/settings.md`.
Provider scenarios (`framework/tests/tests/providers.rs`) have an explicit set of stand-ins.
List the scenarios that exercised your driver with a stand-in. If none did, say so.

Write `docs/framework/drivers/<id>.md` for the next maintainer. Explain each special behavior, the reason
for it, the evidence and any known limits. Keep each commit buildable with `Cargo.lock` unchanged.

Open a [public pull request](../../../CONTRIBUTING.md#pull-requests) against `main`. Include the rule IDs,
the results from the opening checklist and the exact wording of any new user-facing text for maintainers to
review. Flag any editor icons, translations or settings validation that still need work. If the change register
check reports a missing commit trailer, leave that check to the maintainers. An agent without permission to
publish should give the contributor the diff and proposed PR text.

## For maintainers and agents on the Framework release team

- When integrating a public contribution, supply its [change record](../changes/README.md) and commit trailers.
  External contributors do not need to obtain an FW number or add a trailer.
- For assigned work, follow the [release branch instructions](../../../AGENTS.md#branches-commits-and-pull-requests).
  Confirm the approved FW record before implementation. End each delivery commit with `Change: FW-<number>`.
  Get approval for the exact user-facing wording before it lands.
- Obtain advance owner approval for a new question to drivers or an exception to ARCH-6.
  For `framework/islands.json`, follow REL-27.
  Record the decision. The boundary tests list exceptions in `SHARED`.
- Before a real CLI run, the Release Manager requests the owner's approval through the TPM, including the model
  budget. Follow [release isolation](../quality/testing.md#prepare) and
  [the live acceptance checks](../quality/testing.md#the-journey-of-one-cli).
