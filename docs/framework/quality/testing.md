# Testing

## Guide

This guide explains where to add a test, what each layer checks, which standards apply and how to run the tests.
See [acceptance](acceptance.md) for checks with real CLIs on real machines and [performance](performance.md) for
performance baselines.

```mermaid
flowchart LR
    U["unit tests<br/>in each crate"] --> S["scenario tests<br/>framework/tests"]
    S --> C["CI: fmt, Clippy, tests on 3 systems x 2 CPUs,<br/>each commit, acceptance catalog"]
    C --> R["real-device acceptance<br/>quality/acceptance.md"]
    S --> X["stress test<br/>facade-stress"]
```

### Where a test goes

Use the first rule that applies. Paths are relative to `framework/`.

1. **Scenarios.** If you can observe the behavior only by running the programs or using the protocol, put the test
   in `tests/tests/<area>.rs`, even if it uses just one CLI. Check only what a person or client can observe (ENG-19).
   For tests of how one driver handles arguments, screens or session formats, use rule 3.
2. **Crate tests.** If the test checks a crate's public interface, needs its own program or compares a published
   file, put it in the crate's `tests/` folder. Cargo builds each top-level `.rs` file there as a separate test
   program with access only to the crate's public items.
3. **Unit tests.** Put other tests in `mod tests` at the end of the source file they cover. They can access private
   items there. If you are unsure where a test belongs, choose the file you would change to fix the failure.
   Do not create a separate file or folder for unit tests.

Keep a test helper in the file that uses it. When a second file needs it, move it to the shared helpers described
below.

| The test checks | Write it in |
| --- | --- |
| Whole programs, including scenarios with one or more daemons, a takeover or SSH | `tests/tests/<area>.rs` |
| Published protocol files, examples in the API guides and length limits for text that models read | `crates/base/tests/` (`protocol_files.rs`, `guide_examples.rs`, `model_text_limits.rs`) |
| The public daemon client over a real socket and SSH commands in a real login shell | `crates/base/tests/` (`daemon_client.rs`, `home_ssh.rs`) |
| Screen memory allocation, which requires a dedicated allocator | `crates/screen/tests/` (`memory.rs`, `reserve.rs`) |
| Behavior across registered CLIs, including tests that use their recordings | The file in `crates/drivers/tests/` named after the kernel module (`entries`, `input_box`, `launch`, `reading`, `session` or `typing`) |
| Whether the drivers own all CLI-specific behavior (ARCH-6) | `crates/drivers/tests/boundary.rs` |
| Kernel logic you can test with a simulated screen or a test driver | `crates/kernel/src/interface/<module>.rs` |
| The agent's actor as a whole | The file in `crates/kernel/src/runtime/agent/actor/` that implements the behavior under test. Shared test helpers go in `actor/mod.rs` |
| A running agent or its runs, with the real drivers | The file in `crates/kernel/src/runtime/agent/` or `runs/` it covers. `crates/kernel/tests/runtime.rs` builds these files as a test target of its own, as the drivers build on the kernel |
| The schema of the rule files | `crates/kernel/src/interface/mod.rs` |
| One CLI's screens, typing or catalog entry | `crates/drivers/src/<cli>/mod.rs` |
| One CLI's launch | `crates/drivers/src/<cli>/launch.rs` |
| Session handling and resume behavior for one CLI | `crates/drivers/src/<cli>/session.rs` |
| CLI registration and validation of the built-in rule files | `crates/drivers/src/lib.rs` |
| Stress and measurement tools and test scripts | The tool's own `mod tests` or `tests/tests/tools.rs` |

If a driver uses the kernel's default implementation of a method, test that implementation in the kernel.

- **Names.** Start the test name with the IDs of the rules it checks, then describe what happens and when, as in
  `msg_59_how_far_from_the_bottom_its_controls_count`. For multiple rules, group numbers that share a prefix
  (`msg_60_61_`) and include each distinct prefix (`life_5_msg_44_`). Omit the prefix if no numbered rule applies.
  Add the relevant IDs to older tests when you move or rewrite them.
- **Shared helpers.** Keep a crate's shared test helpers in `src/test_support.rs`. The kernel keeps its helpers for
  `runtime` in `src/runtime/test_support.rs`. To use helpers from base, drivers or the kernel in another crate, enable
  the `test-support` feature on that dependency. The `facade-scenarios` library in `tests/src/` provides the shared
  helpers for scenarios.
- **Recordings.** `crates/drivers/tests/cases/<cli>/` holds data only. Read it through
  `facade_drivers::test_support::recorded`, whose documentation describes the fields. Some actor tests read
  recordings directly by path from the `agent/`, `dialogs/` and `input/` folders.

The following locations predate these rules. Use the table above for new tests.

| Current location | What it contains | When to move the tests |
| --- | --- | --- |
| `tests/tests/yolo/launch.rs` | Launch scenarios that `yolo.rs` includes as a module | Move these tests the next time the `yolo` scenarios are reorganized. |

### Strategy

| Layer | What it proves | Where | When it runs |
| --- | --- | --- | --- |
| Unit tests | The logic in one source file | `mod tests` at the end of the file under `framework/crates/*/src/` | Every run of the workspace suite |
| Crate tests | A crate's public interface, published files and behavior across drivers | `framework/crates/*/tests/` | The workspace suite |
| Recorded screens | How readers identify dialogs, input boxes and CLI states in recordings and their variants | `framework/crates/drivers/tests/cases/<cli>/`, used by driver tests and the daemon's agent tests | The workspace suite |
| Protocol files | `framework/protocol/` is exactly what the Rust types generate, and the guide examples match | `framework/crates/base/tests/protocol_files.rs`, `guide_examples.rs` | The workspace suite |
| Scenario tests | Whole programs through the protocol, in temporary Facade homes, with the test CLI `facade-fakecli` | `framework/tests/tests/*.rs` | The workspace suite |
| Opt-in real-build scenarios | Two separately built programs interoperate, and a takeover keeps the keeper, CLI and receipt | [Compatibility checks](../islands/engineering.md#compatibility-checks) | Before a compatibility claim |
| Stress test | Many agents and messages at once | `framework/tests/src/bin/facade-stress.rs` | When in scope, a rehearsal before the Pre-release and the formal run after publish ([REL-29](../release/process.md#stress-tests)) |
| CI | The above on macOS, Linux and Windows, each on arm64 and x64; formatting, Clippy and each commit | `.github/workflows/framework-check.yml` | Every pull request that changes `framework/` |
| Acceptance catalog | Which acceptance cases bind to which checks | `ci/` and the [acceptance table](../../process/ci-acceptance.md) | Every pull request |
| Real-device acceptance | Real CLIs, terminals and machines, through the entry points a person uses | [acceptance](acceptance.md) | Each candidate that changes a real CLI's or terminal's path |

### Standards

Run the code checks for each candidate. When a change affects a real CLI or terminal, verify it through the same
entry point a person uses. The test rules every agent keeps are [ENG-16 to ENG-23](../islands/engineering.md#tests) in
engineering: no new tests while code is being written, isolated `TMPDIR` and Facade homes, scenario tests through the
protocol and programs only, and a failing test run again alone. The [CI policy](../../process/ci.md) defines the automated lanes.

The `resume` scenarios verify that the native session name reaches `Session` during the first turn and that
entering Error can fill a missing name without a recorded submission (DAPI-17).

The shared tests read the expected results from each CLI's recordings. In the drivers crate,
`tests/reading.rs` checks `read_wait` against the JSON recordings in `input/`. Each entry contains either the rows of
a screen or terminal output. Successive output entries update the same terminal.

The tests vary borders, colors, output and spacing. A changed instruction may no longer match, and a new row can
push a hint outside the search window. The set of variants in which the reader misses a wait must match the CLI's
`dialog-variants.txt` exactly. If the file is absent, the reader must detect every expected wait. A false positive
also fails the test (MSG-30, MSG-59).

Separate tests in `tests/reading.rs` replay each recording in `dialogs/` from a blank screen and check the expected
state of each screen in `state/`. The kernel's agent tests replay terminal output from `agent/`.

Recorded screens are scrubbed before they enter the
repository: user names, machine names, home paths, e-mail addresses and IP addresses give way to text of the same
width, and each screen reads the same before and after. When a built-in CLI releases a new version, one real agent of
it receives one message with and without the terminal's colors, and any new look joins the recorded screens.

#### Checking a regression fix

A fix for a real regression is checked at four points of the [release process](../release/process.md):

1. **By its DRI, before delivery (REL-13).** A targeted test at the entry point that exposes the failure (ENG-17,
   ENG-18). When the failure was seen on a real device, the DRI also replays the original failure and its positive
   control on the CI package of the delivery head. The report records the head's full SHA from `git rev-parse HEAD`,
   the package and executable hashes, the installed `facade` and `facade-mcp` builds, the CLI version, the launch
   source, and the terminal and platform. Editor tests also record the companion Facade Extension build.
2. **By the Release Manager, at integration (REL-14).** The merge gate runs once on the stack of deliveries.
   Check each rebase with `git range-diff`. Use [Carrying evidence forward](acceptance.md#carrying-evidence-forward)
   to decide which results apply to the new head. Report gaps in package or platform coverage.
3. **By the Reviewers, after code freeze (REL-16).** The Correctness and security Reviewer reproduces each suspected
   defect at the frozen head. The Compatibility Reviewer checks upgrades and mixed versions on real devices.
4. **On the release head (REL-17).** The record's Verification passes on the release head, and the owner tries the
   Pre-release before accepting it (REL-22).

Replay an assertion at its original width, launch source, terminal, configuration and connection path when any of
those is part of the failure. How real-device checks are run is in [acceptance](acceptance.md).

For Grok Build's first-turn MCP reload (START-46), send the first turn after the 30-second startup window and
record the old stdin close and the replacement tool list. The state tests cover a timely reconnect, a disconnect
that outlasts the two-second hold and a later disconnect. The tools stay `Available` while the replacement
connects. A lost connection becomes `Unavailable` when its hold ends. [Startup rule](../spec/startup.md#rules)

## Reference

### Commands

Use the pinned Rust toolchain and run from `framework/`. The
[Framework workflow](../../../.github/workflows/framework-check.yml) runs formatting, strict Clippy and the workspace
tests on their assigned hosts. The per-commit job checks out each revision after the base, compiles the workspace
and all targets, and checks that Cargo leaves that revision's lockfile intact.

```sh
cargo fmt --check
rustfmt --edition 2024 --check crates/drivers/src/*/mod.rs
cargo clippy --workspace --all-targets -- -D warnings
scripts/test-all.sh
base=$(git merge-base origin/main HEAD)
scripts/check-each-commit.sh "$base" HEAD
```

On Windows, run `.\scripts\test-all.ps1` in PowerShell for the workspace tests. Run the per-commit check on macOS
or Linux. For a stacked PR, use its actual target branch ref in place of `origin/main`. The test wrappers use
temporary homes and report unexpected writes and leftover processes. Rerun a failing test in isolation and keep
both results. For example, run just the published protocol and example checks on macOS or Linux with this command.

```sh
scripts/test-all.sh target/protocol-check.log -- -p facade-base --test protocol_files --test guide_examples
```

The `messages` scenarios check the fixed 0.0.2 heading for fresh pastes and replay an in-progress
0.0.3 draft after daemon restart (MSG-11, MSG-41). Recovery leaves the draft untouched and reports the outcome as unconfirmed.

Run the acceptance policy tests and catalog from the repository root with Python 3.12. The catalog checks
obligations, discovery and bindings. The [acceptance table](../../process/ci-acceptance.md) shows what is bound.
On a PR the [shadow workflow](../../../.github/workflows/ci-acceptance.yml) also compares the catalog to the
base and checks the generated table. Run `python3 -B ci/acceptance.py catalog --base "$base"` with the PR's
actual base revision for the same comparison locally.

```sh
python3 -B -m unittest discover -s ci
python3 -B ci/acceptance.py catalog
python3 -B ci/acceptance.py table | diff -u docs/process/ci-acceptance.md -
```

To run one scenario on macOS or Linux, pass the file name without `.rs` to `--test` and give the full test name,
including any module names. First use `--list` and check that the log lists exactly one test. With `--exact`, a
misspelled name can yield a successful run with no tests.

```sh
name=authorization::dapi_38_sec_36_37_a_removal_with_a_scope_takes_each_side_and_says_what_became_of_it
scripts/test-all.sh target/one.log -- --locked -p facade-scenarios --test machines_add "$name" -- --exact --list
grep ': test$' target/one.log.full
scripts/test-all.sh target/one.log -- --locked -p facade-scenarios --test machines_add "$name" -- --exact
```

`--test` also accepts a pattern, as in `--test 'machines_*'`.

On Windows, `test-all.ps1` accepts only an optional log path and runs the workspace tests. To run one scenario,
choose a test available on Windows. The `authorization` example above runs only on Unix. Follow the script's
isolation setup, including the temporary paths for `FACADE_HOME`, `USERPROFILE` and `TEMP`. Then run
`cargo test --locked -p facade-scenarios --test <target> <case> -- --exact` with the target and full test name.

### Scripts

The **Framework change register** workflow checks pull request commits from the repository root. To check local
history, run `python3 -B ci/check_changes.py --base <base> --head <head>`. To also apply the release checks
for a Ready pull request, pass `--pull-request <event.json>` with its GitHub event instead. See the
[release process](../release/process.md#checks-to-build) for the checks and their scope.

From the repository root, run `python3 -B ci/check_islands.py` to compare
[`framework/islands.json`](../../../framework/islands.json) with the code and documentation (ARCH-21). The CI policy
tests also run this check. Add `--write` to regenerate the island table and the lists of child islands before checking.

The script checks crate manifests, explicit Rust paths between crates and between islands in the same crate, and files
included from outside each crate's folder. It follows paths through `use` declarations to the items they name. The
applicable contract must list each item for the island that uses it. Every listed item must be used. The script also
reports unused dependencies in a child island's `uses` list. For each type or trait, `members` must list exactly the
functions and constants it exposes to other islands, including methods.

The script skips test-only code when checking source paths. It counts an optional dependency as a test dependency only
if the `test-support` feature lists it as `dep:<name>` and no other feature enables it. It also checks the generated
table and lists, glossary definitions and section names in the CLI rule schema. It reports each problem and exits with
status 1 if it finds any. The [architecture page](../islands/architecture.md#islands) explains the rules for child
islands.

The script assigns code to islands by source file. It does not infer the types of values or expand macros. Reviewers
need to check three cases.

- Check which islands call the functions listed in `members`. The script checks the list for completeness but cannot
  tell which island calls a method.
- Check method calls and field access on values whose types are defined in islands the caller never names. For example,
  the daemon reads the `text` and `older` fields of a value returned by the kernel. The `screen` crate defines the type.
- Check which items macros use. The script attributes paths in a macro to the module that defines it, even if no code
  invokes it. It skips `$crate::` paths. It cannot see paths that appear only after expansion, methods named by macro
  arguments or methods that a macro adds to an `impl` block.

If a function declares a name only on some platforms and a module outside the function has the same name, the script
treats every use of that name in the function as a possible reference to the module. To avoid a false alarm, put the
declaration and its uses in the same block under one `#[cfg(…)]` attribute.

Run the scripts in the following table from `framework/`. On Windows, run the `.ps1` scripts in PowerShell. Run
`check-each-commit.sh` on macOS or Linux, where every commit must build.

| Script | What it does |
| --- | --- |
| `scripts/test-all.sh [<log> [-- <cargo test arguments>]]` | Clears inherited `FACADE_` and `CLAUDE_` variables and the repository-specific Git variables listed by `git rev-parse --local-env-vars`, such as `GIT_DIR`. Runs the workspace suite or the selected tests with a temporary `HOME` and a fallback `FACADE_HOME`. Each scenario sets its own Facade home. Writes a summary and saves Cargo output, logging standard error separately for selected tests. Fails if the tests fail, leave files in the temporary home or leave processes running. |
| `scripts/leftovers.sh <TMPDIR> [<framework folder>]` | Lists the processes a test run left behind: those working in its `TMPDIR` or naming a Facade home inside it, and those working in `framework/` that outlived their parent |
| `scripts\test-all.ps1 [<log>]` | The same on Windows, its temporary folder in `.test-temp\` beside the checkout, outside every checkout so that no test's Git reaches the repository. It builds first with the person's own folders, as any build does, then runs the tests with `USERPROFILE`, `HOME`, `APPDATA` and `LOCALAPPDATA` in its temporary folder, and lists only the processes started after the tests began |
| `scripts\leftovers.ps1 <temporary folder> [<framework folder>] [-Since <time>]` | The same on Windows: reads each process's working folder and environment, and ends nothing. With `-Since`, a UTC file time, it counts only processes started since then |
| `scripts/check-each-commit.sh <base> [<head>]` | Runs `cargo check --workspace --all-targets` for each commit after `<base>` and requires an unchanged `Cargo.lock`. Uses a temporary worktree. |
| `scripts/ssh-check.sh [<destination>]` | On Linux, over real ssh to this machine and with the test CLI: a login starts an agent and detaches, another login drops while attached, a new login finds both agents running with their screens and types into one, and once they stop, both services exit. Needs a key login without a prompt. Exits 1 when a step fails |

From `extension/vscode/`, run `node --test scripts/release.test.mjs` with Node 24 to verify the release branch head and
`main` ancestry checks (REL-18 and REL-23) through the release tool, using disposable Git and release fixtures.

The `Framework checks` workflow runs on changes to `framework/` and to the generated
`extension/vscode/src/base/frameworkProtocol.ts` copy. It runs Clippy and the tests on macOS, Linux and Windows,
each on arm64 and x64, using `test-all.sh` on macOS and Linux and `test-all.ps1` on Windows.
The Linux x64 runner also runs `cargo fmt --check`, `rustfmt --edition 2024 --check crates/drivers/src/*/mod.rs`,
`ssh-check.sh` and `check-each-commit.sh`.

On Windows, test SEC-33 and SEC-37 with a protected SSH authorization file in an isolated test folder. For a removal
with `bidirectional` scope, a daemon running without administrator privileges must remove the saved connection and set
`authorization.status` to `requires_administrator`. Repeat the removal by machine ID from an Administrator terminal
using the same test home. Check both cases, with and without a saved connection. The elevated Shell must remove only
the lines marked for that machine. Set the test paths only for the test process and leave the machine's OpenSSH
configuration untouched.

On Unix, the `machines_add` scenario `authorization::sec_37_a_failed_revocation_can_be_retried_with_the_machine_s_id`
creates a directory where the authorization lock file should be. It runs `facade machine remove --bidirectional <ID>`
and checks that revocation fails without changing the authorization file. It then removes the directory, repeats the
command and checks that the key has been removed.

The TERM-48 checkpoint tests release a slot with multiple screens waiting, then give the later
screen repeated output. The earlier request gets the slot and publishes without further output.
The full-log test verifies that a required checkpoint starts while both optional slots are in use.
The takeover test stops a screen with a waiting request and releases both occupied slots after the
quiet acknowledgement. The retry test confirms an already published generation with a full log
and checks that the next output reaches the new generation.

The NET-26 `status` and `resume` scenarios drop one query on an open machine link. They check its advertised
deadline and time the matching cancellation from the outgoing query. They also observe the other machine's reply
and check that the silent peer's daemon still answers locally.

The stress test is `facade-stress`; [framework/README](../../../framework/README.md) says how to run it.

### Test tools and data

| What | Where |
| --- | --- |
| Shared test helpers for a crate | `framework/crates/<crate>/src/test_support.rs` and, for the kernel's `runtime` module, `framework/crates/kernel/src/runtime/test_support.rs` |
| Scenario helpers and golden files | `framework/tests/src/` contains helpers for homes, terminals, machines, MCP and providers. Modules such as `builds` group helpers for related scenarios, including installation and takeover. Golden files are in `framework/tests/golden/`. |
| The test CLI and the stress test | `framework/tests/src/bin/facade-fakecli.rs`, `facade-stress.rs`; the test CLI's rule is `framework/crates/drivers/src/fake/fake.json`, which the build includes when debug assertions are enabled or the `perf` feature is on |
| CI policy and acceptance catalog | `ci/*.py`, their tests `ci/test_*.py`, and `ci/cases.json` |

The drivers tests in `input_box.rs` and the actor tests replay recorded frames with long
messages, scrolling, folds, repeated text and changed footers. They check where the box is,
what it holds, where the symbol landed and whether the message left the box separately.
The actor also exercises output arriving before a write, a human edit and the return of
a previously visible frame. The `messages` scenarios verify that delivery never types
a test space, an undo key or a response to a menu (MSG-29 through MSG-39).

The message and provider scenarios compare the terminal's key stream with what the
test CLI actually submitted. Each delivery gets at most one Enter, even if a fold
stays unchanged. After an unconfirmed Enter the next message can carry the earlier
text with it (MSG-36, MSG-37). A restart leaves an unfinished paste alone (MSG-41).

Startup deadline tests use a controlled clock for START-44 through START-46. They cover a silent
resume with a verified relay, five-second renewals, and expiry with stalled and continuously active
CLIs. For START-63, exercise competing starts, a cancelled waiter, a declined model call and a
daemon that recovers more starting runs than its current limit. Use native CLI runs on the target
machine to assess startup latency and the concurrency limit.

Two Unix scenarios use released builds and are skipped by default. Set `FACADE_TEST_RELEASE_010` to the absolute path
of the verified `facade` executable from 0.1.0 and `FACADE_TEST_RELEASE_011` to the corresponding path for 0.1.1. Keep
each release's `facade-mcp` beside its `facade` executable. Both scenarios use isolated Facade homes, as do the
[other compatibility checks](../islands/engineering.md#compatibility-checks).

| Target | Scenario | What it checks |
| --- | --- | --- |
| `machines_versions` | `released_builds_keep_saved_cold_dials_compatible` | For each pair of builds, the newer build can open a saved connection to the older one. The older build can reuse that connection but cannot open it. The current build can reopen stores created by either release, and each release can reopen a store created by the current build. |
| `takeover` | `an_agent_started_by_0_1_1_keeps_its_process_relay_and_session_through_an_upgrade` | An agent started by 0.1.1 keeps its CLI process, terminal and relay through the upgrade. After a stop, the agent resumes the same session. |

From `framework/`, run each scenario with its target and full name from the table. Use Cargo directly because
`test-all.sh` clears all inherited `FACADE_` variables, including both release paths.

`cargo test --locked -p facade-scenarios --test <target> <scenario> -- --ignored --exact`

### How to add a test

1. Choose the lowest layer that can observe the behavior. Use a unit test for the logic in one file, a recorded
   screen for a CLI's screen reader and a scenario for behavior that crosses a process or protocol boundary (ENG-19).
   See [Where a test goes](#where-a-test-goes) to find the right file.
2. Keep a boundary case only for behavior the interface promises, at the entry point that exposes it (ENG-18).
3. In a scenario, make the Facade home inside the test's `TMPDIR` with the helpers in `framework/tests/src/home.rs`;
   never touch the person's home (ENG-21, ENG-23). Use the test CLI, never a real one (ENG-24).
4. Name the test after the behavior it checks. If numbered rules apply, start the name with their IDs as shown in
   [Where a test goes](#where-a-test-goes).
5. Run it alone, then the crate's tests, then `scripts/test-all.sh`.
