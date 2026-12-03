# Acceptance

## Guide

How a Facade Framework candidate is accepted on real devices: real CLIs signed in to real accounts, real terminal apps
with real keyboards and mice, and real machines connected over SSH. Automated tests ([testing](testing.md)) prove the
code; acceptance proves that the everyday paths work for a person on the installed packages. In the [release
process](../release/process.md), each DRI runs its item's real-device checks and reports them with its delivery
(REL-13). Real-CLI runs need the owner's approval through the TPM (ENG-24). A full round, when the scope includes
one, is an item with its own DRI. The Compatibility Reviewer checks
upgrades and mixed versions after code freeze (REL-16), and the owner tries the Pre-release before accepting it
(REL-22). This page describes the design; the results of a round are kept with its evidence, and the latest performance
numbers are in [performance](performance.md).

```mermaid
flowchart LR
    P["prepare: packages, fresh test homes,<br/>machines connected"] --> R1["launch every CLI<br/>on every machine"]
    R1 --> M["messages: fan-out,<br/>ring across machines"]
    M --> R5["latency sets, then a 2-hour soak<br/>with faults injected"]
    R5 --> R6["state x action:<br/>per-CLI flows"]
    R6 --> R7["interfaces and docs"]
    R7 --> F["fix, accept each fix,<br/>relaunch on the final head"]
```

### Principles

1. **Everyday paths first.** Install, `machine add`, starting every CLI locally and on other machines, sending and
   replying on one machine and across machines, `list`, `status`, `screen` and Attach, stop and resume, sleep and
   wake, and late replies and notices. Edge cases come after these work.
2. **One combined round covers many cells.** One agent starts every CLI on every machine; the agents then message
   each other, so a single round covers every CLI × machine pair, a messaging ring and the faults injected into it,
   instead of a ticket per CLI, mode and machine.
3. **Before the fixes and on the final head.** The same round runs on the first candidate to find what is broken and
   again on the final head. Between them, only targeted runs check specific fixes.
4. **Real devices.** Real CLIs, terminals, machines and input devices. A fake CLI or a synthetic event does not
   accept a person's path; an input bug a person reported is fixed only after real input on every CLI it names and
   the reporter's own check.
5. **Isolation.** Every machine gets a fresh test Facade home for the round; nobody touches a person's everyday
   `~/.facade`, editor windows or agents ([ENG-23](../islands/engineering.md#safety)).
6. **Recorded, not remembered.** Every result names the build, the machine role, the CLI and its version, and where
   its raw data is. Shared evidence carries no machine addresses, host names, accounts or secrets.

### The fleet

The fleet is the set of machines one round uses. Machines are named by role, never by address. The 0.0.2 rounds used:

| Role | System | Connection in the round |
| --- | --- | --- |
| Mac | macOS on Apple silicon, Terminal.app and VS Code | Runs the person's commands; one-way to each VM with a held `machine connect` |
| US VM | Ubuntu 24.04 | `machine add --bidirectional` with each other VM |
| EU VM | Ubuntu 24.04 | `machine add --bidirectional` with each other VM |
| Asia VM | CentOS Stream 10 | `machine add --bidirectional` with each other VM |

The VMs sit in three regions, so the round-trip times differ by a factor of five, which separates fixed costs from
per-round-trip costs. A Windows machine joins when its packages can run unattended; in 0.0.2 they could not (see
[Not done](#not-done)).

### What each round covers

| Round | Covers | Shape |
| --- | --- | --- |
| R0 | Environment and baseline | Packages and hashes checked, test homes created, every CLI runs alone and answers one prompt |
| R1 | Correct start | Every CLI started from the home directory with Shell `start -d` (remote ones with `--machine`) until Idle; foreground starts, first-run prompts and each CLI's own exit in the per-CLI journey |
| R2 | Correct delivery | Shell `send`, `-w`, `-r` and `-t` to every agent; MCP `start_agent` fan-out with one question per agent; a ring where every CLI sends to the next and receives from the previous |
| R3 | The same experience in every terminal | Mouse, keys, scrolling, selection and copy for every CLI in Terminal.app and VS Code, with real devices |
| R4 | Network and machines | Every topology the fleet allows: `list` on every machine, a start per machine with Shell and MCP, messages between every pair, remote Attach, `resume` and `stop` across machines |
| R5 | Performance and stability | Latency sets per operation and machine, then a two-hour soak with every CLI, with a link cut, a daemon kill and a takeover by a newer build injected; see [performance](performance.md) |
| R6 | State × action | Every state crossed with every action on one CLI in full, and the per-CLI flows on every fleet member |
| R7 | Interfaces and docs | Every help page, option, example, MCP tool and field called; every claim in the Framework docs checked against an observed result |

### Every release: each CLI from the home folder

Before every release, on the candidate's final packages, on the Mac, one Linux VM and the Windows machine, each with
a test Facade home:

1. Record the bytes of, and back up, the person's CLI files that a run started in the home folder can touch:
   - Grok Build: `~/.grok/config.toml` and `~/.grok/trusted_folders.toml`.
   - The folders `~/.kiro/agents/`, `~/.devin/` and `~/.copilot/`.
   - Single files: `~/.codex/config.toml`, `~/.claude.json` and `~/.cursor/mcp.json`.
   - Every project folder a CLI may write in the home folder: `.grok`, `.kiro`, `.devin`, `.agents` and the like.
2. In the home folder, start every CLI once in the foreground and once in the background. Send each agent one message,
   wait for its reply, then stop it. A CLI that is not signed in is marked "not tested (not signed in)".
3. After every agent has stopped, compare each recorded file and folder with its record. Nothing may be added or
   changed beyond the settings and sessions the CLI saves itself. Report any difference before changing anything back.

### Scenarios

- You have a candidate that changes delivery. The round runs R1 and R2 on every CLI and machine, injects the soak's
  faults with deliveries pending, and replays the original failure on the CLI that showed it. You see one table per
  round with each cell's result and the build it ran.
- A round finds a bug. It is fixed on a branch, accepted with a targeted run on the CLI and machine that showed it, and
  the final head runs R1 again on every CLI whose path the fix touched.
- A CLI cannot be tested because an account has no quota or needs the person to sign in. The cell is marked blocked
  with that reason; every other cell still runs.

### Not done

- No full round has run on Windows. In 0.0.2, unsigned CI packages were quarantined by Microsoft Defender after a
  batch of agents started. Windows evidence since then comes from the targeted checks of single items.
- Acceptance does not repeat one CLI in many separate tickets, and does not hunt edge cases nobody has seen
  ([ENG-1](../islands/engineering.md#product-principles)).

## Reference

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
[install and build instructions](../spec/network.md).

### What to repeat

Use the [CLI support table](../spec/startup.md) to identify the supported launch options and paths.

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
[`leftovers.sh`](../../../framework/scripts/leftovers.sh) and
[`leftovers.ps1`](../../../framework/scripts/leftovers.ps1) scripts can inspect the temporary scope.

For a failed project configuration restore (START-39, STORE-16), block replacement of a project file the run
changed. End the run and confirm its backup still holds the original. Restart with the file still blocked and
check that the local Shell's standard error names a private copy with the original bytes. Let replacement
succeed and restart again. Check that the file has its original bytes and the backup and copy are gone.
On Windows the automated check holds the file open.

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
| Native MCP reconnect | On macOS, Linux and Windows, run Devin and Muse with an existing project MCP entry and Qoder with native process proof. In an isolated home start from the released 0.0.3, use a tool while the keeper, CLI and relay are live, and upgrade the daemon. Use a tool again and observe a linked reply from the same agent and processes. Repeat after ending just the candidate daemon. Record each CLI and platform separately (SEC-25, MCP-4). |
| Guest MCP | In a real standalone client that supports MCP, use the Guest command shown by `facade status` in a private project configuration. Call `list_agents` to establish identity, send with `send_message`, and take replies with `read_messages`. Confirm that an agent started by the Guest uses the CLI's default theme. Compare admission with actual delivery, check withdrawal when a Guest leaves a delivery unread, and confirm the Guest leaves the list on disconnect. Repeat with the relay of a side-by-side installation where the configuration can choose one. Verify that a nested native session uses its own Guest identity. |

Compare launch options, settings precedence, distinct relay identities and user-visible diagnostics through the
entry point the fix changes. Use the [Shell behavior](../spec/interfaces/shell.md) and the
[MCP contract](../spec/interfaces/mcp.md) for the expected result.

### Network coverage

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

For a changed saved SSH address, first connect through the saved hop to a machine behind it. Move the hop's test
home to a new SSH address and let the old address accept TCP connections without answering the SSH login.
Check that a direct call, a call through the saved hop and the local machine list report the same machine name,
old SSH address and login deadline. Add the same test home at its new address,
then confirm that the machine IDs and saved routes still work after a local service restart (NET-15, NET-33).
Trigger each documented SSH cause with OpenSSH. Check the person's reason and repair guidance for each case and
compare it with the agent's fixed cause. Check that paths supplied by private SSH options stay out of failure
output and the daemon log (SEC-13).

For a topology publication, check the names and remembered paths from the same snapshot, the last contact
of each online peer and the number of store transactions. Interrupt a write in an isolated home, restart the
daemon and verify it recovers a complete version of the topology, including any path retirements (NET-4,
STORE-2).

Start with a Framework 0.0.3 home that remembers one path to an old machine ID and another through that ID
to a third machine. Give the replacement home the same name and keep a saved wake path to it. Compare three
`facade list` calls and one `facade status` call with `facade machine list` after the old hop is removed.
After upgrading, verify that opening the first hop retires both obsolete paths, that the queries omit
their warnings, and that the current ID can still be reached after the machines sleep. Repeat with the old
ID's saved connection still present and verify that it stays available for an explicit wake. Check that
incomplete machine tables leave saved wake paths intact (NET-4, NET-35).

With an agents watch open, add a peer that shares a machine name, then rename one of the peers. Verify
that the existing watch and a new watch show the current addresses for the same agent references. Check
that a send to the refreshed address reaches the intended agent, and that a conflict involving the local
machine refreshes its rows as well (LIFE-2, NET-27, DAPI-19).

### R5 Performance and stability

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

### R6 State × action

Cross Starting, Idle, Working, Waiting for you, Error and Ended with send, manual input, native exit, Ctrl+],
stop, resume, attach, rename and screen. For the full matrix, exercise all 54 cells for each of the 12 supported CLIs. Reestablish and capture
the exact pre-action state for each cell. Check the immediate result, the state after 60 seconds, and zero side
effects for refusals. Record the reason and installed behavior when a state or action genuinely does not apply.

Use each affected CLI for its own native menus, login and approval, Working input, and exit or resume behavior.
When applying a shared result to another CLI, identify the shared assertion and retain separate evidence for
that CLI's precondition and native action wherever they affect the behavior.

### R7 Interfaces and documentation

- **Shell.** Enumerate commands and subcommands from the installed `facade --help` and each command's help.
  Exercise each option, alias and example with test values. Verify stdout and stderr, success code 0, command
  failure 1, usage error 2, help code 0 and native exit-code passthrough.
- **MCP.** Capture initialization instructions and `tools/list` through the installed relay for managed and
  Guest clients. Call each tool with each applicable argument. Check permissions, rejected arguments, delivery,
  waits, authenticated addressing and receipts. Compare the observed schema and behavior with the
  [published contract](../spec/interfaces/mcp.md).
- **Docs and packages.** Map each Framework claim and example in [Features](../spec/interfaces/shell.md), the
  [product description](../../product.md) and the [extension's overview](../../extension/spec/overview.md) to an
  observed assertion. Exercise the advertised install, upgrade and compatibility paths with the corresponding
  artifacts. Record the platform and architecture tested, including the scope of hosted CI evidence, and
  identify any claim still missing evidence.

Use the [wire and storage checks](../islands/engineering.md#compatibility-contracts) when an interface or persisted
contract changes. Regenerated files establish schema and example parity. Exercise real old and new builds for
a compatibility claim.

### Carrying evidence forward

For each assertion record the action, precondition, environment, expected and observed results, and source and
candidate SHAs. Check the original artifact hashes and evidence against the proposed scope. Review the actual
diff between the SHAs along the whole path, including the CLI rules, config composition, permissions,
model-facing instructions, terminal, routing, dependencies and packaging. Carry a result forward only when
the assertion, relevant inputs and exercised path are equivalent. The Release Manager accepts that mapping at
integration (REL-14).

A limited pass carries only its observed scope. Preserve non-reproduction with its original setup and sample
count. Rerun failures, unresolved reviews, missing coverage and every assertion affected by the diff.
Record unavailable prerequisites as blocked and give a reason for cases that genuinely do not apply. Keep
representative and pairwise evidence scoped to what they exercise. Record any proposed reduction in coverage
for review. Cite evidence by record ID and commit SHA.

### Recording a round

- **Builds.** For each build used: the version string, the source tree or commit it was built from, and which part of
  the round it ran. A round that spans several builds says which cells ran on which.
- **Cells.** One row per CLI × machine × check with its result: pass, fail with the finding, blocked with the reason,
  or not applicable with the evidence that the state or action does not exist.
- **Raw data.** Each result points to its raw files: launch logs, screens, receipts, timing samples and resource
  samples. Addresses, host names, accounts and secrets are replaced before the evidence is shared.
- **Findings.** A failure gets a finding with the build, the steps and the first observed result; a rerun is recorded
  separately. A fix is accepted on the machine and CLI that showed it, and the final head repeats R1 for the paths the
  fixes touched.

### How to add a check to a round

1. Put it in the round that already exercises its path, on the machines and CLIs it affects, rather than in a new
   ticket.
2. Make it observable in the same round: a marker in the message, a timestamp, a screen read or a receipt.
3. Add it to the round's table so the next candidate runs it too, and keep its raw data with the round's evidence.
