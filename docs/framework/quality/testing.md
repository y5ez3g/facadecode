# Testing Facade Framework

Run the code checks for each candidate. When a change affects a real CLI or terminal, verify it through the same
entry point a person uses. The [engineering rules](ENGINEERING.md#tests) cover test isolation and the
[CI policy](../CI.md) defines the automated lanes.

## Code checks

Use the pinned Rust toolchain and run from `framework/`. The
[Framework workflow](../../.github/workflows/framework-check.yml) runs formatting, strict Clippy and the workspace
tests on their assigned hosts. The per-commit job checks out each revision after the base, compiles the workspace
and all targets, and checks that Cargo leaves that revision's lockfile intact.

```sh
cargo fmt --check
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

Run the acceptance policy tests and catalog from the repository root with Python 3.12. The catalog checks
obligations, discovery and bindings. The [acceptance table](../CI-ACCEPTANCE.md) shows what is bound.
On a PR the [shadow workflow](../../.github/workflows/ci-acceptance.yml) also compares the catalog to the
base and checks the generated table. Run `python3 -B ci/acceptance.py catalog --base "$base"` with the PR's
actual base revision for the same comparison locally.

```sh
python3 -B -m unittest discover -s ci
python3 -B ci/acceptance.py catalog
python3 -B ci/acceptance.py table | diff -u docs/CI-ACCEPTANCE.md -
```

## Real CLI acceptance

Use two gates for a real regression fix.

1. **Code gate.** Review the change and its targeted regression checks. Record the candidate's full commit SHA
   from `git rev-parse HEAD`, local check results and required hosted CI results. For a stack, record the base
   revision as well. If hosted CI tests a merge checkout, record its SHA and parents.
2. **Independent QA gate.** Have a reviewer independent of the implementation replay the original failure and
   the positive control on the installed candidate. Bind the result to the same commit SHA as the code gate.
   Record package and executable hashes, the installed `facade` and `facade-mcp` builds, the CLI version, launch
   source, and the terminal and platform. Include the companion Facade Extension build for editor tests.

Keep both gates current after a rebase or a new fix. Rerun affected QA checks and record any evidence carried
forward. Review an assertion at its original width, launch source, terminal, configuration and connection path
when any of those is part of the failure.

### Test state

Use the project's existing approved QA environment when available. Give each independent run a fresh
`FACADE_HOME`, disposable workspaces and test-owned CLI state. Keep the person's CLI configuration read-only.
Use copies or workspace-local fixtures for conflicts, login failures, and settings the CLI may persist. Compare
configuration fingerprints before and after. Use approved test accounts and obtain approval before probing paid
provider accounts. Editor checks use temporary user-data and extensions directories and their own windows.

Open the terminal app normally with its existing profile, login shell and native CLI installation. Keep
executor-only settings in the executor. Clear a setting such as `NO_COLOR` on launch only if it was injected by the
executor. Use any extra terminal arguments, environment overrides or preference changes only when authorized for
the test. Capture a real standalone CLI baseline in that same terminal. Use real mouse input and clipboard
contents for selection and copy checks.

For a fresh macOS or Linux home, set `qa_installer` and `qa_archive` to the matching local installer and
archive. Keep the supplied `SHA256SUMS` beside the archive. Start with a new shell window for the following commands.

```sh
qa_scope=$(mktemp -d) &&
  export FACADE_HOME="$qa_scope/facade" &&
  sh "${qa_installer:?}" --package "${qa_archive:?}" --install-root "$FACADE_HOME" --no-path --no-activate &&
  qa_shell="$FACADE_HOME/framework/bin/facade" &&
  "$qa_shell" --version &&
  "$qa_shell" status
stty size
```

On Windows, set `FACADE_HOME` to a fresh absolute test path and use
`.\install.ps1 -Package $QaArchive -InstallRoot $env:FACADE_HOME -NoPath -NoActivate`. Invoke the resulting
`facade.exe` by its full path. Use the matching relay and native companions from the same package. See
[install and build instructions](FEATURES.md#install-the-standalone-shell).

### What to repeat

Use the [CLI support table](../PRODUCT.md#cli-differences) to identify the supported launch options and paths.

| What varies | Where to get evidence |
| --- | --- |
| The CLI | Run the long journey and the applicable short sessions for each supported CLI. Check its actual input box, menus, readiness, settings precedence, hooks, tool identity, native message record and terminal modes. Repeat known CLI-specific failures on the affected CLI. |
| Shared Facade behavior | Use a representative CLI for common Shell and MCP contracts, message receipts, addresses, and service lifecycle. Pick the representative for the assertion. A second CLI is useful when comparing adapters or sending between them. |
| The environment | Cover real terminal capabilities, width, OS, login shell, topology and packaging as they affect the path. Group editor terminals by the modes the CLI actually enables. Keep separate evidence for environment-specific failures. |

Use a different text marker for each message. Check immediately and again after 60 seconds on the same agent and,
within a run, the same native process. Compare the fields each surface exposes across `list`, `status`, `screen`,
the MCP equivalents and the terminal title. Check the reference, CLI, directory, machine, session and state
against the native screen. A delivery needs one native submission, one matching native user message and a
consistent persisted receipt. Capture the failure on the first attempt and record any rerun separately. At
teardown, check the last screen, service logs, owned processes and handles, and the store's integrity when it
was exercised. End only the services and agents owned by the test. The
[`leftovers.sh`](../../framework/scripts/leftovers.sh) and
[`leftovers.ps1`](../../framework/scripts/leftovers.ps1) scripts can inspect the temporary scope.

### One 80 × 24 journey per CLI

Confirm that the real terminal has 24 rows and 80 columns. Use Terminal.app on macOS. On macOS or Linux,
`stty size` should print `24 80`. Use the approved test login's home as the initial working directory. Run the
CLI alone first and record its title, colors, input and terminal modes. Use the candidate launcher's full path
wherever the table says `facade`. Use a second shell with the same `FACADE_HOME` and launcher for inspection
and sends while the first window is attached.

| Step | Action and expected evidence |
| --- | --- |
| Start | Run `facade start <CLI>` in the foreground. Sample Starting and send a marked probe during native startup when that state is reachable. Exercise native exit during Starting in a separate run where the CLI offers it. Have a person handle native trust, login or permission prompts. Check the settled input box, tools, launch notes and state on the same run. |
| Idle send | Inspect the reference with `facade list` and `facade status <AGENT>`. Use `facade send -w -t 90 <AGENT> "<MARKER>"` to wait for delivery. Use `facade send -r <AGENT> "<PROMPT>"` to request one linked MCP reply. Check the original sender, reply address, session and receipts. |
| Working send | Start an observable native task. With the task still alive and the normal input box empty, send a follow-up. Compare the actual Enter write with the task's completion time. Enter must occur during the task. Check the native record and durable outcome separately. |
| Menu and draft | Open a native model or other selection menu. Then test a separate run with a real unsent draft. Send a fresh marker in each condition and hold the precondition through the delivery deadline. Check zero automatic input, the original menu or draft, and the documented withdrawal and notice. Check manual navigation and a fresh successful delivery after returning to an empty input box. |
| Long input | Send a fixed 40-line message with Unicode, tabs, quotes and newlines. Compare the whole native message, including any collapsed content, and count one submission. Exercise near-limit and oversize input. For width-sensitive cases, repeat at the affected width, such as 120 × 24 for a wide redraw. |
| Attach and detach | Use `facade attach <AGENT>` and compare the first redraw, title and colors. Check typing, key order, paste, scroll, real selection and copy, resize and a second viewer. During an active task, press Ctrl+] and check code 0, continuous work, the shell's old scrollback, restored terminal modes and one detach receipt. Reattach and check keyboard input and an explicit sequence such as `facade type <AGENT> "<DRAFT>" -k Left`. Clear the test draft and return to 80 columns after width tests. |
| Stop and inspect | Use `facade stop <AGENT>`. Check the Ended reason, the stopped process, the `facade resume` listing and `facade screen -n 40 <AGENT>`. Try Attach against the ended record and check the refusal and zero input. Test scoped stop options against agents in the test home. |
| Resume | Use `facade resume <AGENT>` in the foreground. Check the same reference and session history in a new native process, the fresh screen, title and colors, and one new accepted message and linked reply. Check the state again after 60 seconds. |
| Native exit | Use the CLI's own exit action. Check the native exit code, Ended state, final screen, terminal restoration and cleanup. Compare the before and after configuration fingerprints. |

Use the CLI's installed help to find its native menu and exit actions. Include both light and dark terminal
profiles when testing color. Group editor replays by the terminal modes actually in use, including alternate
screen, mouse tracking, paste, focus and keyboard modes. Cover native input and resize in xterm and through
SSH on Linux, and native pseudo consoles on Windows where supported. Use a separate fixture for each original
failure that depends on a particular host, terminal mode or width.

### Short sessions

| Entry point | What to verify |
| --- | --- |
| Shell `-d` | Use `facade start -d <CLI>` and `facade resume -d <AGENT>`. Check the reported reference, native arguments and session, actual run settings and relay, tool readiness at 60 seconds, one delivery and the unattended startup policy. Compare a clean project with an authorized copy of competing configuration. Use a linked worktree or a side-by-side installation where it affects launch. Exercise recognizable login, approval and startup failure on separate test runs when supported. |
| Managed MCP | From a real managed parent, call `start_agent` with a distinct first prompt. Check the selected CLI, folder and supported options, first-prompt delivery, child tools and permissions, and one authenticated linked reply. Verify that the child inherits the parent's terminal colors, including over a routed connection when that path changes. Exercise each CLI as a sender and a recipient. A directed ring gives every CLI one incoming and one outgoing peer. |
| Guest MCP | In a real standalone client that supports MCP, use the Guest command shown by `facade status` in a private project configuration. Call `list_agents` to establish identity, send with `send_message`, and take replies with `read_messages`. Confirm that an agent started by the Guest uses the CLI's default theme. Compare admission with actual delivery, check withdrawal when a Guest leaves a delivery unread, and confirm the Guest leaves the list on disconnect. Repeat with the relay of a side-by-side installation where the configuration can choose one. Verify that a nested native session uses its own Guest identity. |

Compare launch options, settings precedence, distinct relay identities and user-visible diagnostics through the
entry point the fix changes. Use the [Shell behavior](FEATURES.md#agents) and the
[MCP contract](../extension/engineering/MCP.md#7-mcp-through-facade-framework) for the expected result.

## Network coverage

Include a local control and build a pairwise matrix of endpoint OS combinations, Facade hop counts and effective
remote login shells. Include macOS, Linux and Windows endpoints and the supported native login shells. Cover
every feasible pair of factor values. Record the direction of the requested action,
the SSH connection direction, and the hop whose shell is under test. Track missing pairs and their blockers.
Test Facade forwarding, SSH ProxyJump and SOCKS on their actual paths.

For each selected route, check cold and warm discovery, Shell and MCP start, delivery and linked replies in the
allowed directions, Attach echo, resume, stop and cleanup. Add cases for the supported SSH bootstrap and
authentication methods and the remote shell's environment. Keep topology-specific checks for asymmetric
authorization, fan-out and alternate paths. For an authorized interruption, verify the failed path, a healthy
control, reconnection and a single outcome for outstanding messages. Preserve the exact failing topology and
direction for a known regression.

## R5 Performance and stability

Use the same representative CLI, action and input for local and remote measurements. Measure direct LAN, direct
WAN, Facade relay, list fan-out, SSH ProxyJump and SOCKS separately. For each direction, record pre- and
post-run RTT and loss, the cold handshake and warm SSH no-op timing on the configured path. On a Unix test link,
for example, set `qa_peer` to an approved target and use these controls.

```sh
ping -c 10 "${qa_peer:?}"
/usr/bin/time -p ssh "${qa_peer:?}" true
```

Sample `send -w`, `start -d` to readiness, Attach keystroke echo, screen update and `list` against
`list --local`. Use at least 30 warm lightweight samples per operation and report p50 and p95. Time the CLI's own
startup separately. Compare remote minus local time with the measured cost of the serial round trips. Direct
delivery should be near local time plus one or two RTTs, Attach echo near one RTT above local, and fan-out near
the slowest participating path plus fixed overhead. A pushed screen update should add about half an RTT on a
symmetric path. Use one monotonic clock or record clock offsets and uncertainty for cross-host measurements.
Explain any residual by the actual transport or wait.

Soak the installed candidate for two continuous hours with all supported real CLIs running together. Check
readiness, tools and one authenticated round trip for each CLI at the start and end. During the soak, exercise
an authorized link interruption, a daemon restart and a compatible takeover with a pending delivery. Verify
the expected Keeper, CLI process and session continuity and one delivery outcome after recovery. Sample CPU,
RSS and handles for the daemon and Keeper and separate fault windows from idle samples. Check for near-zero
idle CPU and stable memory and handle counts. Then check the store and process cleanup. Record the actual roster
and duration if the run is incomplete.

## R6 State × action

Cross Starting, Idle, Working, Waiting for you, Error and Ended with send, manual input, native exit, Ctrl+],
stop, resume, attach, rename and screen. For the full matrix, exercise all 54 cells for each of the 12 supported CLIs. Reestablish and capture
the exact pre-action state for each cell. Check the immediate result, the state after 60 seconds, and zero side
effects for refusals. Record the reason and installed behavior when a state or action genuinely does not apply.

Use each affected CLI for its own native menus, login and approval, Working input, and exit or resume behavior.
When applying a shared result to another CLI, identify the shared assertion and retain separate evidence for
that CLI's precondition and native action wherever they affect the behavior.

## R7 Interfaces and documentation

- **Shell.** Enumerate commands and subcommands from the installed `facade --help` and each command's help.
  Exercise each option, alias and example with test values. Verify stdout and stderr, success code 0, command
  failure 1, usage error 2, help code 0 and native exit-code passthrough.
- **MCP.** Capture initialization instructions and `tools/list` through the installed relay for managed and
  Guest clients. Call each tool with each applicable argument. Check permissions, rejected arguments, delivery,
  waits, authenticated addressing and receipts. Compare the observed schema and behavior with the
  [published contract](../extension/engineering/MCP.md#7-mcp-through-facade-framework).
- **Docs and packages.** Map each Framework claim and example in [Features](FEATURES.md), the
  [product description](../PRODUCT.md) and the [extension product description](../extension/PRODUCT.md) to an
  observed assertion. Exercise the advertised install, upgrade and compatibility paths with the corresponding
  artifacts. Record the platform and architecture tested, including the scope of hosted CI evidence, and
  identify any claim still missing evidence.

Use the [wire and storage checks](ENGINEERING.md#compatibility-contracts) when an interface or persisted
contract changes. Regenerated files establish schema and example parity. Exercise real old and new builds for
a compatibility claim.

## Carrying evidence forward

For each assertion record the action, precondition, environment, expected and observed results, and source and
candidate SHAs. Check the original artifact hashes and evidence against the proposed scope. Review the actual
diff between the SHAs along the whole path, including the CLI rules, config composition, permissions,
model-facing instructions, terminal, routing, dependencies and packaging. Carry a result forward only when
the assertion, relevant inputs and exercised path are equivalent. Have independent QA accept that mapping.

A limited pass carries only its observed scope. Preserve non-reproduction with its original setup and sample
count. Rerun failures, unresolved reviews, missing coverage and every assertion affected by the diff.
Record unavailable prerequisites as blocked and give a reason for cases that genuinely do not apply. Keep
representative and pairwise evidence scoped to what they exercise. Record any proposed reduction in coverage
for review. Cite published evidence by PR number and commit SHA.
