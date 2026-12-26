# Testing

## Guide

How Facade Framework's code is checked before it lands: the test layers, what each one proves, the standards every
test keeps, and the commands that run them. Real-device acceptance, which checks a candidate with real CLIs on real
machines, is designed in [acceptance](acceptance.md); performance baselines are in [performance](performance.md).

```mermaid
flowchart LR
    U["unit tests<br/>in each crate"] --> S["scenario tests<br/>framework/tests"]
    S --> C["CI: fmt, Clippy, tests on 3 systems x 2 CPUs,<br/>each commit, acceptance catalog"]
    C --> R["real-device acceptance<br/>quality/acceptance.md"]
    S --> X["stress test<br/>facade-stress"]
```

### Strategy

| Layer | What it proves | Where | When it runs |
| --- | --- | --- | --- |
| Unit tests | One island's logic, at its own interface | `#[cfg(test)]` modules in `framework/crates/*/src/`, and `framework/crates/*/tests/` | Every run of the workspace suite |
| Recorded screens | Dialog, input box and state readings against recorded screens and their variations | `framework/crates/drivers/tests/cases/<cli>/state/`, `cases/input/` and `cases/input_box.json` beside it, `framework/crates/drivers/tests/` | The workspace suite |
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

The screen cases in `framework/crates/drivers/tests/cases/<cli>/input/` exercise `read_wait`.
A case holds a screen's rows, or the terminal output that draws it over the case before it.
`input_variants.rs` also varies borders, colors, output and spacing. A changed instruction
or one displaced by a new row can fall outside the search window. The test compares the
exact set of missed variants with `cases/dialog-variants.txt` and fails on a new miss or a new
false alarm (MSG-30, MSG-59). `dialogs.rs` replays the terminal output recorded in `cases/dialogs/`
from a blank screen. State recognition has its own recordings in `cases/state/`.
The shared tests discover recordings in each CLI's folder of `tests/cases/` and read the expected results
from the recordings. See `tests/recorded/mod.rs` for the fields. Keep CLI-specific checks in the
CLI's folder. The daemon's agent tests replay terminal output from `cases/agent/`.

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

To run one scenario by name, use `cargo test --locked -p facade-scenarios --test <target> <case> -- --exact` from
`framework/`, with the test file's stem as the target and the function's name as the case.

### Scripts

The **Framework change register** workflow checks pull request commits from the repository root. To check local
history, run `python3 -B ci/check_changes.py --base <base> --head <head>`. To also apply the release checks
for a Ready pull request, pass `--pull-request <event.json>` with its GitHub event instead. See the
[release process](../release/process.md#checks-to-build) for the checks and their scope.


Run them from `framework/`, the `.ps1` ones from PowerShell on Windows. `check-each-commit.sh` runs on macOS or Linux,
where every commit must build.

| Script | What it does |
| --- | --- |
| `scripts/test-all.sh [<log>]` | Clears inherited Facade Framework variables, and the Git variables that `git rev-parse --local-env-vars` lists, such as `GIT_DIR`, so that a test's Git acts only on the repositories it makes. Runs the workspace suite with a temporary `HOME` and fallback `FACADE_HOME`. Scenarios set their own homes. Writes a summary and Cargo output, and fails on a test failure, a fallback write or a leftover process. |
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

For Windows SEC-33, SEC-36 and DAPI-38, test the protected authorization file in an isolated
test tree. A non-elevated daemon must report the SSH revocation failure and the exact completed
route operation to Terminal and IDE clients. From an Administrator terminal, repeat the removal
for that ID with the same test home. Check both a saved route and a machine whose route is already
absent. The elevated Shell must remove only that machine's marked lines. The test uses process-local
paths and leaves the machine's OpenSSH configuration untouched.

For a general revocation I/O error (SEC-36, DAPI-38), the machines scenario
`authorization::remove_reports_a_failed_revocation_with_the_completed_route` puts a directory at the test
authorization lock path. It checks the error receipt for an IDE client with a saved route and a Terminal client
after that route is gone. It retries from the Shell with the same full machine ID before and after repairing the
lock, and checks the authorization file after each operation.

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

### Where tests live

| What | Where |
| --- | --- |
| Unit tests | `#[cfg(test)]` modules beside the code, or a `tests.rs` child module, in `framework/crates/<crate>/src/` |
| Crate integration tests | `framework/crates/base/tests/` (protocol files, guide examples, the daemon client, SSH homes, model text limits), `framework/crates/drivers/tests/` (`input_variants.rs`, `state.rs` and the recorded screens), `framework/crates/screen/tests/` |
| Scenario tests | `framework/tests/tests/<target>.rs`, one target per area: `agents`, `attach`, `cli`, `help`, `keeper`, `lifecycle`, `machines`, `mcp`, `messages`, `protocol`, `recovery`, `reliability`, `resume`, `upgrade` and others |
| Scenario support | `framework/tests/src/` (homes, terminals, machines, MCP and provider helpers); golden files in `framework/tests/golden/` |
| The test CLI and the stress test | `framework/tests/src/bin/facade-fakecli.rs`, `facade-stress.rs`; the test CLI's rule is `framework/crates/drivers/src/fake/fake.json`, which the build includes when debug assertions are enabled or the `perf` feature is on |
| CI policy and acceptance catalog | `ci/*.py`, their tests `ci/test_*.py`, and `ci/cases.json` |

The drivers tests in `input_box.rs` and the actor tests replay recorded frames with long
messages, scrolling, folds, repeated text and changed footers. They check where the box is,
what it holds, where the symbol landed and whether the message left the box separately.
The actor also exercises output arriving before a write, a human edit and the return of
a previously visible frame. The `probes.rs` scenarios verify that delivery never types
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
For the old v1 route and Shell checks, set `FACADE_TEST_RELEASE_003` to the absolute path of the
verified 0.0.3 `facade` program with its adjacent relay. Run the ignored startup queue cases in
`machines` and `prompts` through `cargo test -- --ignored --exact`, in an isolated home as for
the other real-build checks. The old Shell scenario stamps the candidate with the workspace
version and a dated build. It checks the daemon PID and build before and after filling the slot
and again after the prior Shell receives its reply. The previous intermediary's method refusal
must leave the final start reply intact.

### How to add a test

1. Pick the lowest layer that can see the behavior: a unit test for one island's logic, a recorded screen for a CLI's
   reader, a scenario for anything that crosses a process or protocol boundary (ENG-19).
2. Keep a boundary case only for behavior the interface promises, at the entry point that exposes it (ENG-18).
3. In a scenario, make the Facade home inside the test's `TMPDIR` with the helpers in `framework/tests/src/home.rs`;
   never touch the person's home (ENG-21, ENG-23). Use the test CLI, never a real one (ENG-24).
4. Name the test for the behavior it proves, as the existing ones do, and cite a rule ID from the specs in its name
   or comment where one applies.
5. Run it alone, then the crate's tests, then `scripts/test-all.sh`.
