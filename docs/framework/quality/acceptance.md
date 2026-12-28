# Acceptance

This page explains how to prepare, run, assess and record checks that need real CLIs, real terminals or several
machines.

Read this page before you run a check for an item (REL-13), for the Verification section of a record (REL-17) or at the
owner's request (REL-29). See [testing](testing.md) for checks that need no real CLI and [performance](performance.md)
for speed and memory measurements.

## Prepare

- **Approval.** A real CLI starts only after the owner approves the run. Ask through the TPM (ENG-24).
- **Isolation.** Give each independent run a new `FACADE_HOME`, its own work folders and its own CLI state. Keep clear
  of the person's `~/.facade`, editor windows and agents (ENG-23). Never write to the person's CLI settings. For
  conflicting settings, failed logins or settings the CLI might save, use copies or files in the work folder. Compare
  each settings file's hash before and after the check. Only the
  [check from the home folder](#each-cli-from-the-home-folder) uses the person's own files. Use only approved test
  accounts. Give the editor temporary user-data and extensions folders and separate windows.
- **Terminal.** Open the terminal app as the person would, with the same profile, login shell and CLI installation. Keep
  settings specific to the test tool out of the terminal. Clear a variable such as `NO_COLOR` only if the tool set it.
  Add arguments, variables or preferences only if the approval covers them. Use the real mouse, keyboard and clipboard.
- **Baseline.** First run the CLI alone in that terminal, and note its title, colors, input box and terminal modes.

On macOS and Linux, install the candidate into a new home from a new shell window. Set `qa_installer` and `qa_archive`
to the installer and the archive, and keep `SHA256SUMS` beside the archive:

```sh
qa_scope=$(mktemp -d) &&
  export FACADE_HOME="$qa_scope/facade" &&
  sh "${qa_installer:?}" --package "${qa_archive:?}" --install-root "$FACADE_HOME" --no-path --no-activate &&
  qa_shell="$FACADE_HOME/framework/bin/facade" &&
  "$qa_shell" --version &&
  "$qa_shell" status
stty size
```

On Windows, set `$env:FACADE_HOME` to a new absolute path and `$QaArchive` to the archive path. Run
`.\install.ps1 -Package $QaArchive -InstallRoot $env:FACADE_HOME -NoPath -NoActivate`.

On every platform, substitute the installed program's full path for `facade` in the checks below.

## What to run

Start with everyday use (ENG-1). Check installation, `machine add`, local and remote starts for each CLI, messages and
replies, `list`, `status`, `screen`, Attach, stop, resume, sleep and wake, and late replies and notices. Choose further
checks based on what the change affects.

| What varies | Where to get the evidence |
| --- | --- |
| One CLI | Run the relevant parts of [one CLI's journey](#the-journey-of-one-cli) and [other entry points](#other-entry-points) with that CLI. Recheck each failure with the CLI that showed it |
| Shared behavior, including Shell and MCP calls, receipts, addresses and services | Use one suitable CLI. Add a second if the check compares drivers or sends messages between CLIs |
| The environment | Each terminal, width, system, login shell, network path or package that affects the path. Group editor terminals by the terminal modes that the CLI turns on |

In every check:

- Use a unique marker for each message. For each delivery, verify exactly one submission, one matching user message in
  the CLI's own record and one matching receipt.
- Check the same agent immediately and again after 60 seconds. Within a run, check the same process both times.
- Compare the reference, CLI, folder, machine, session and state in `list`, `status`, `screen`, the MCP tools and the
  terminal title with what the CLI itself shows.
- At the end, check the last screen, the services' logs, the store if the run used it, and the processes and handles
  that are left. [`leftovers.sh`](../../../framework/scripts/leftovers.sh) and
  [`leftovers.ps1`](../../../framework/scripts/leftovers.ps1) list the processes. End only the services and agents that
  your run started (ENG-25).

### The journey of one CLI

Use a terminal with 24 rows and 80 columns (`stty size` reports `24 80` on Unix). On macOS, use Terminal.app. Work in
the test account's home folder. While the first shell is attached, inspect the agent and send messages from a second
shell with the same `FACADE_HOME`. Check the CLI's help for menu names and exit commands.

| Step | Do | Check |
| --- | --- | --- |
| Start | `facade start <CLI>` in the foreground. Send a marker while the agent is Starting, if you can reach that state. In another run, exit the CLI while it is Starting. A person answers questions about trust, login and permissions | The input box, tools, launch notes and state of the same run |
| Send while Idle | `facade send -w -t 90 <AGENT> "<MARKER>"`, then `facade send -r <AGENT> "<PROMPT>"` | One delivery, then one linked reply through MCP, with the right sender, reply address, session and receipts |
| Send while Working | Start a task that you can watch, leave the input box empty and send a message | Enter was written before the task ended. The CLI's record and the receipt agree |
| Menu and draft | Open a CLI menu in one run and leave a draft in the input box in another. In each run, send a marker and keep the menu or draft in place until the delivery deadline | No text is typed. The menu or draft stays intact. The sender sees the withdrawal and receives the notice. The person can still use the menu. A new message arrives once the input box is empty |
| Long input | Send a fixed 40-line message with Unicode, tabs, quotes and line breaks. Send another just below the length limit and a third just above it. Repeat at the relevant width, such as 120 columns by 24 rows for a wide redraw | The CLI receives each accepted message in full as one submission, even if it folds the text on screen. Facade Framework refuses the overlong message |
| Attach | `facade attach <AGENT>`. Type, paste, scroll, select, copy and resize, with a second viewer. Press Ctrl+] during a task. Attach again and type, for example with `facade type <AGENT> "<DRAFT>" -k Left` | The first redraw, title, colors and key order. After Ctrl+]: exit code 0, the task goes on, and the shell has its scrollback and terminal modes back |
| Stop | Run `facade stop <AGENT>`, then `facade screen -n 40 <AGENT>` and `facade attach <AGENT>`. Try the stop options on agents in the test home | Check the reason shown for Ended. Verify separately that the CLI process exits. Check that `facade resume` lists the resumable agent and that Attach refuses the connection without typing anything |
| Resume | `facade resume <AGENT>` in the foreground | The same reference and session in a new process, a fresh screen, title and colors, and one new message with its linked reply |
| Exit in the CLI | The CLI's own way to exit | Its exit code, Ended, the last screen, the restored terminal, nothing left running, and unchanged settings files |

For color changes, use both light and dark profiles. For drawing or input changes, group runs by alternate screen,
mouse, paste, focus and keyboard modes. Include xterm, SSH on Linux and Windows consoles.

### Other entry points

| Entry point | Check |
| --- | --- |
| Shell `-d` | Run `facade start -d <CLI>` and `facade resume -d <AGENT>`. Check the printed reference, CLI arguments and session, settings, relay, tools after 60 seconds, one delivery and any startup questions answered automatically. Compare a clean project with one that has competing settings. Include a linked worktree or second installation if relevant. Try a login, a permission question and a failed start in separate runs |
| MCP from a managed agent | Use `start_agent` with a first prompt. Check the CLI, folder, options, prompt delivery, the new agent's tools and permissions, its creator's terminal colors (also over a route) and one linked reply. Arrange the CLIs in a ring so each sends once and receives once |
| MCP from a Guest | Put the Guest launcher shown by `facade status` in a private project setting. Start the CLI outside Facade Framework. Use `list_agents`, `send_message` and `read_messages` to verify that the Guest appears, acceptance and delivery are distinguishable, an unread message is withdrawn when the Guest leaves and the Guest disappears on disconnect. An agent started by the Guest uses the CLI's default colors. A CLI started inside another CLI gets its own Guest. Repeat with a second installation's relay if the setting can name one |

### Checks for single rules

| Rules | Check |
| --- | --- |
| START-39, STORE-16 | Move a project file that the driver modified and create a folder at the file's original path. End the last run of that CLI in the project. Check that the daemon logs the path. Remove the empty folder, put the file back and restart the daemon with the agent still listed. Compare the file byte for byte with its contents before the run |
| SEC-25, MCP-4 | On macOS, Linux and Windows, test Devin and Muse Code in a project with an MCP entry. Also test Qoder. In a separate Facade home, start with 0.1.1 and use a tool. Upgrade the daemon while the keeper, CLI and relay keep running. Use a tool again. Verify that the reply identifies the same agent and all three process identities are unchanged. Stop only the new daemon and repeat the tool check |
| NET-15, NET-33 | Connect through a saved hop. Change its SSH address and leave its old address accepting TCP connections without answering the login. Verify that a direct call, a call through the hop and the local machine list report the same machine, old address and deadline. Add the hop at its new address. Restart the services and verify that the IDs and saved routes still work |
| SEC-13 | Cause each documented SSH failure with OpenSSH. Compare the reason and advice that the person gets with the fixed cause that an agent gets. Paths from private SSH options appear in neither the output nor the daemon's log |
| NET-4, STORE-2 | Publish a topology. Verify that names, remembered paths and each online machine's last contact come from one snapshot and are written in one transaction. Interrupt a write and restart the daemon. Verify that it has a complete version, including retired paths |
| NET-4, NET-35 | Start with a home of 0.1.1 that remembers a path to an old machine ID and one through it to a third machine. A new home has the same name and a saved path to it. Remove the old hop, and compare three `facade list` and one `facade status` with `facade machine list`. After the upgrade, opening the first hop retires both paths, the queries no longer warn, and the new ID is reachable after the machines slept. Repeat with the old ID still saved: it stays available for an explicit wake. An incomplete machine table leaves saved paths alone |
| LIFE-2, NET-27, DAPI-19 | While watching `agents`, add a machine with a name already in use, then rename one of the two machines. Verify that both the existing watch and a new watch show the new addresses for the same agents. Send a message to a new address and check delivery. If the name also matches the local machine's name, check that its rows refresh too |

### Networks

Choose routes that cover every pair of values across the source OS, destination OS, hop count and remote login shell.
Include a local route as a control. Record the request direction, the SSH connection direction and the hop whose shell
you tested. List missing pairs and explain each omission. Test forwarding, SSH ProxyJump and SOCKS on real routes of
each kind.

On each route, test cold and warm connections, both Shell and MCP starts, delivery and replies in the allowed
directions, Attach, resume, stop and cleanup. Include affected SSH bootstraps, authentication methods and shell
environments. Cover one-way access, fan-out and alternate routes. If the owner approved cutting a link, check the broken
route, a working route, reconnection and the single outcome of each pending message. Recheck any failure with the same
topology and direction.

### Speed and a soak

Use the [performance method](performance.md#method). In a full round, also run the checks below.

- Use the same CLI, action and input locally and remotely. Measure LAN, WAN, relayed, ProxyJump and SOCKS routes
  separately. Before and after testing each route, record round-trip time and packet loss with `ping -c 10 <target>` and
  login time with `/usr/bin/time -p ssh <target> true`.
- Take at least 30 warm samples each for `send -w`, `start -d` to Idle, an Attach keystroke, a screen update, `list` and
  `list --local`. Report p50 and p95. Measure the CLI's own startup time separately. Use one clock or record the offset
  between the machines' clocks.
- Expect direct delivery to take the local delivery time plus one or two round trips. Allow about one round trip for an
  Attach echo and half a round trip for a pushed screen update. Expect `list` to take roughly as long as its slowest
  path. Identify the transport or wait responsible for any extra time.
- Run a two-hour soak with every supported CLI. Include a link failure, a daemon restart and a takeover by a newer build
  while a message is pending. At the start and end, check each CLI's readiness, tools and one round trip. Verify that
  the keeper, CLIs and sessions continue and each message has one outcome. Sample daemon and keeper CPU use, memory and
  handle counts. Analyze minutes with faults separately. At idle, CPU use should be near zero and memory and handle
  counts should stay flat. Report the CLIs tested and actual duration.

### Every state and action

For each supported CLI, test nine actions in each of six states. The states are Starting, Idle, Working, Waiting for
you, Error and Ended. The actions are send, type, exit in the CLI, Ctrl+], stop, resume, attach, rename and screen.
Recreate the starting state for each of the 54 cases. Check immediately and again after 60 seconds. Verify that a
refusal leaves the state unchanged. Explain any unavailable state or action.

For each affected CLI, check menus, login, permission questions, input while Working, exit and resume. Even when several
CLIs share a result, record evidence that each reached the state under test.

### Interfaces and documents

- **Shell.** Take the commands from the installed `facade --help`, and run each option, alias and example. Check
  standard output, standard error and the exit code (SHELL-6).
- **MCP.** For both a managed agent and a Guest, retrieve the instructions and `tools/list` through the installed relay.
  Exercise each tool and each argument. Check permissions, argument refusals, waits, addresses and receipts against
  [MCP](../spec/interfaces/mcp.md).
- **Documents.** Compare each statement and example in the [Shell interface](../spec/interfaces/shell.md), the
  [product description](../../product.md) and the extension's [overview](../../extension/spec/overview.md) with observed
  behavior. Try each documented installation and upgrade path. Record the platform and architecture. List any claims you
  could not verify.
- **Compatibility.** A changed interface or stored format also needs the
  [compatibility checks](../islands/engineering.md#compatibility-checks) with real old and new builds.

### Each CLI from the home folder

Before every release, on the candidate's final packages, on the Mac, one Linux VM and the Windows machine, each with a
test Facade home:

1. Record the bytes of, and back up, the person's CLI files that a run started in the home folder can touch:
   - Grok Build: `~/.grok/config.toml` and `~/.grok/trusted_folders.toml`.
   - The folders `~/.kiro/agents/`, `~/.devin/` and `~/.copilot/`.
   - Single files: `~/.codex/config.toml`, `~/.claude.json` and `~/.cursor/mcp.json`.
   - Every project folder a CLI may write in the home folder: `.grok`, `.kiro`, `.devin`, `.agents` and the like.
2. In the home folder, start every CLI once in the foreground and once in the background. Send each agent one message,
   wait for its reply, then stop it. A CLI that is not signed in is marked "not tested (not signed in)".
3. After every agent has stopped, compare each recorded file and folder with its record. Nothing may be added or changed
   beyond the settings and sessions the CLI saves itself. Report any difference before changing anything back.

## A full round

A full round has its own item and DRI. One agent starts every CLI on every machine. The agents then exchange messages.
Run the round on the first candidate and again on the final commit, except where
[earlier evidence still applies](#carrying-evidence-forward). Between those rounds, recheck each fix only on the CLI and
machine that showed the problem.

1. Check the packages and hashes, make the test homes, and have every CLI answer one prompt alone.
2. Start each CLI in the home folder on every machine. Run `facade start -d` locally and add `--machine` for remote
   starts. Wait for each agent to reach Idle.
3. Send a Shell message to every agent. Start agents through MCP and ask each a question. Pass messages around a ring
   that includes every CLI.
4. Use the mouse, keys, scrolling, selection and copy with every CLI in Terminal.app and VS Code.
5. Run `list` on each machine. Start an agent on each through Shell and another through MCP. Exchange messages between
   every pair of machines. Test Attach, resume and stop across machines.
6. Run [speed and the soak](#speed-and-a-soak), [every state and action](#every-state-and-action), and
   [the interfaces and documents](#interfaces-and-documents).

Include a Mac and Linux VMs in regions where round-trip times differ by a factor of several. This separates fixed costs
from costs that grow with round-trip time.

## Judge and record

- Verify a person's actions with real input. A fake CLI or synthetic event cannot establish that the problem is fixed.
  For a reported input problem, verify that real input works in every CLI named in the report and that the person has
  checked the fix.
- Keep the first failure intact and record each rerun separately. If the problem does not recur, record the setup and
  number of attempts.
- Count a pass only for what you tested. Mark checks you could not run as blocked and give the reason, such as an
  account with no quota. Provide evidence for each check marked inapplicable.

### Carrying evidence forward

Carry a result from one build to another only if the check, its inputs and the entire path it exercised are unchanged.
Inspect the diff between the two commits along that path. Include the CLI's rule file and driver, settings merge,
permissions, model instructions, terminal, routes, dependencies and packaging. Check the hashes of the packages that
produced the result. The Release Manager accepts the mapping at integration (REL-14). Repeat failed, unresolved and
missing checks and any check whose path changed.

### Examples

- **Passes.** Codex's journey ran on one package, and the next package differs only in `docs/` and in Kiro's
  `framework/crates/drivers/src/kiro-cli/tools.rs`. Nothing on Codex's path changed, so its result counts.
- **Fails.** A reviewer reuses a result for a Codex permission question because the change to
  `framework/crates/drivers/src/codex/codex.json` was small. The check depends on that file, so it must run again.
- **Fails.** A message arrived only on the second try, and the record shows one pass. The first try is missing.
- **Ask the owner, through the TPM.** A CLI that the item changes cannot run because its account has no quota. The check
  stays blocked. Going on without it leaves out a check that the owner asked for (REL-29).

### What a record holds

- **The builds**: each version string, its commit or tree, the packages' hashes, and which checks ran on which build.
- **One row per check** gives the CLI and its version, the machine's role, the initial state, the action, the expected
  and observed results and the verdict. Record the finding for a failure, the reason for a blocked check and the
  evidence for an inapplicable check.
- **The raw data** behind each row: launch logs, screens, receipts, timings and resource samples.

Name machines by role. Remove addresses, host names, accounts and secrets before you share anything (REL-28). Cite
evidence by record and commit SHA.

## Not done

- No full round has run on Windows. In 0.0.2, unsigned CI packages were quarantined by Microsoft Defender after a batch
  of agents started. Windows evidence since then comes from the targeted checks of single items.

## Adding a check

Add the check to the section that already exercises the same path. Specify what to observe, such as a marker in a
message, a time, a screen or a receipt. Put checks specific to one rule under
[Checks for single rules](#checks-for-single-rules). Add an edge case only after someone has seen the problem (ENG-1).
