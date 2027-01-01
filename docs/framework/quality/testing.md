# Testing Facade Framework

Choose the test that can disprove the claim. For a regression, reproduce the failure through
the original entry point. Keep the launch source, build, terminal, width, settings and route that
mattered. See [live acceptance](#live-acceptance) for claims that require a real device.

## Where a test goes

Start at the first applicable row. Paths start at `framework/`.

| What must fail if the change is wrong? | Where to test it |
| --- | --- |
| A person or a protocol client sees the wrong result from running programs | A scenario in `tests/tests/`. Observe the programs from outside. Open the store only for the exceptions in ENG-19. |
| A public contract breaks or the check needs its own executable | The crate's `tests/`. This includes published examples in base, an allocator in screen and comparisons across drivers in drivers. |
| A single driver misreads a screen, launch or session | In that CLI's folder. For actor cases beyond the recording format, match the kernel module name in the CLI's `tests/` so its helpers are available. |
| A default behavior breaks, even with a simulated screen | In the kernel. Exercise actors with real drivers in the separate runtime test target to avoid a production dependency. |
| A local decision is wrong | In the source file's final test module. Keep helpers local until a second file needs them. |

Cover observed failures (ENG-16). Preserve boundary cases across implementations (ENG-18).
Name the test for the outcome and condition. Prefix it with the applicable rule IDs, as in
`msg_60_61_` or `life_5_msg_44_`. Add IDs when moving older tests. Shared helpers belong in the crate's test support or `tests/src/` for
scenarios. Enable `test-support` on a dependency only for tests.

### Cases a normal run can miss

- **Recovery.** Learn a session on the first turn and on Error without submission (DAPI-17).
  Check fresh message headings against 0.0.2. An unfinished 0.0.3 paste must survive untouched and
  unconfirmed (MSG-11, MSG-41). The workspace suite skips
  [checks requiring another build](../engineering.md#compatibility-checks).
- **Checkpoints.** A quiet screen may never emit another byte. Queue it behind busy screens,
  fill the log with both optional slots busy, take over with work pending and include output after
  publication and retry (TERM-48). Verify the quiet screen gets a turn.
- **Remote cancellation.** Silence one peer without closing its link. Time from the outgoing query
  and verify other replies and local work continue (NET-26).
- **Startup.** Control the clock for silent resume with a verified relay, five-second renewals,
  stalls and continuous activity. Try competing starts, cancellation, a refused model call and
  recovery above the current limit (START-44, START-45, START-63). Use a real machine for capacity.

## Recordings

For [a new driver](../drivers/README.md), put data only in its `cases/`. Only that driver's tests
may name a recording by path. Elsewhere use the drivers' shared recording reader.

| What you need to know | What to preserve |
| --- | --- |
| Did the box change? | Feed successive `input/` output to the same terminal. Check the box, contents and symbol position independently. |
| Would a key reach a question? | Start each `dialogs/` recording blank. Vary borders, colors, spacing and distance from the input. The set of missed waits must match `dialog-variants.txt` exactly, empty if absent. False positives fail too. |
| Did the state and action agree? | Check `state/` for the reading and replay `agent/` through the actor. Include a returning frame, scrolling, folds, repeated text, footer changes and output arriving just before a write. |

Before sharing, replace private details throughout logs and checkpoints with equal-width text.
Verify that the screens still read the same. For each new built-in CLI version, get approval and
isolate the run (ENG-23, ENG-24). Check a real agent with and without terminal colors.
Add a recording for each new appearance.

Change one expected answer temporarily. The failure must identify the new case. Restore the answer
and confirm a pass. An aggregate test can pass without loading a recording. For delivery, also compare
the stand-in's raw keys with its actual submissions. Catch test spaces, undo, menu answers and extra
Enters. After an unconfirmed Enter a later submission can include the earlier text (MSG-36, MSG-37).
See [typing checks](../spec/messaging.md#typing-checks).

## Commands

Run from `framework/` on macOS or Linux with the [repository setup](../../../AGENTS.md#commands).
Use the real target branch in place of `origin/main` for a stacked PR. Cargo formatting misses
the driver folders declared by the build script.

```sh
cargo fmt --check
rustfmt --edition 2024 --check crates/drivers/src/*/mod.rs crates/drivers/src/*/tests/*.rs
cargo clippy --workspace --all-targets -- -D warnings
scripts/test-all.sh
base=$(git merge-base origin/main HEAD)
scripts/check-each-commit.sh "$base" HEAD
```

To rerun one scenario, set `target` to the file stem and `case_name` to the complete test name
including modules. Confirm the first run lists exactly one test in `target/one.log.full` before
running the second. An exact filter can pass with zero matches.

```sh
scripts/test-all.sh target/one.log -- --locked -p facade-scenarios --test "$target" "$case_name" -- --exact --list
scripts/test-all.sh target/one.log -- --locked -p facade-scenarios --test "$target" "$case_name" -- --exact
```

On Windows, `.\scripts\test-all.ps1` takes only an optional log path. For a single Windows case,
reproduce its isolated profile, home and temporary paths before using Cargo's exact filter.
Use macOS or Linux for the per-commit check. Run [stress](../../../framework/README.md#build-and-test)
when included in [release scope](../release/process.md#stress-tests).

## Two gates for a real regression fix

At delivery, show the original failure and a working control
at the affected entry point. For a device report use the CI package of the delivery head and
include the companion editor build when applicable. At integration,
identify which of those results still apply and which paths need a new run.

## Scripts

Use the test wrappers (`framework/scripts/`) and create scenario homes under the test's
temporary directory. Use the fake CLI for automation. Its own rule needs debug assertions or the
`perf` feature. Unexpected home writes or leftover processes fail the run even if all assertions
pass. Keep the first failure and rerun it alone before drawing conclusions (ENG-22). A later pass
cannot explain the first failure.

For Linux SSH survival, use the SSH check in the scripts folder on a test host with an approved
noninteractive login. Disconnect an attached client as well as a detached launcher. From a fresh
login verify the original agents, screens, input and eventual service exit. A loopback protocol
test cannot reproduce a lost login terminal.

After [repository checks](../../../AGENTS.md#repository-checks-from-the-root), review three things
the island check cannot establish (ARCH-21).

1. Which caller uses an exposed method.
2. Which methods and fields a caller reaches through a returned value whose type it never names.
3. What a macro actually uses or adds after expansion.

When a conditional local name shadows a module, keep its declaration and uses in one conditional
block to avoid a false report. For PR-only differences check the [acceptance catalog](../../process/ci.md)
against the actual base and use the [release checks](../release/process.md#checks-in-ci) for Ready PRs.
A catalog entry alone proves neither a test binding nor a pass on this build.

## Live acceptance

### Prepare

Follow ENG-23 and ENG-24 before any real CLI run. In release work ask
through the TPM. Agree on the test account, scope and budget. A temporary Facade home leaves the
CLI's own login and settings in play. Isolate its state and project too. Use separate editor windows,
profiles and extension folders. Use copies for conflicting settings, login failures and files the CLI
might save. Compare hashes before and after. The [home-folder check](#each-cli-from-the-home-folder)
needs separate access to the person's files.

Use the candidate installer with its archive and checksums in a fresh home. Avoid activation and PATH
changes (`--no-path --no-activate` or `-NoPath -NoActivate`). Invoke the installed executable by full
path. Compare the CLI alone in the same terminal, login shell and profile. Preserve the person's
modes, title and colors. Remove only test-tool overrides. Get approval for other changes.

Choose the runs that can differ. Reproduce each reported failure on the original CLI alongside
a working control. For shared behavior use one representative CLI. Use two when comparing drivers or testing
an exchange. Cover the terminal modes, widths, systems, routes and builds that affect the result.
For an input complaint, use real keys, mouse and clipboard on every named CLI and have the person
check the fix. Neither synthetic events nor the stand-in establish that result.

### The journey of one CLI

Use an 80-column, 24-row terminal in the test account's home, Terminal.app on macOS. Keep a second
shell on the same test home. Compare the same agent immediately and after 60 seconds. Within a run
verify the same process. Compare identity, folder, machine, session and state across the CLI, title,
Shell, screen and MCP. For **each delivery** match one unique marker to one submission, one native
user message in the intended session and one receipt.

| Exercise | Evidence to check |
| --- | --- |
| Start attached. Send during Starting if reachable. Exit during startup in another run. | The prompt, tools, launch notes and state belong to the same run. Leave trust, login and permission choices to the person. |
| Send with `-w`, then request a reply with `-r`. Repeat a delivery while the CLI works with its box empty. | Check the reply link, sender and address. The busy delivery must press Enter before work finishes. |
| Send a message with a menu open. In a separate run, send one with a draft in the input box. In each run, let the message expire, then close the menu or clear the draft and send again. | The menu stays usable and gets no message keys. The draft stays intact. Check the expected failure or notice, then the fresh delivery. |
| Send 40 lines with Unicode, tabs, quotes and line breaks. Try both sides of the length limit and a wide redraw. | One complete submission even when folded. Refuse the overlong message. |
| Attach two viewers. Type, paste, scroll, select, copy, resize, detach with Ctrl+] mid-task, reattach and use structured keys. | Compare the first redraw, colors, title and key order. Ctrl+] must return zero with modes and scrollback restored while work continues. |
| Exercise stop options, resume and the CLI's own exit separately. | Check exit reason and code, process death, last screen, refused Attach without typing, resume listing, settings and cleanup. Resume needs a new process and screen, the same reference and session, and a fresh linked exchange. |

For color changes use light and dark profiles. For input and drawing, vary alternate screen, mouse,
paste, focus and keyboard modes across xterm, Linux SSH and Windows consoles.

### Other entry points

- **Detached.** Start and resume with `-d`. Compare clean and conflicting settings, launches from
  linked worktrees or another installation when relevant, and separate login, permission and failure
  paths. Verify arguments, reference, relay, startup answers, session, tools after a minute and delivery.
- **Managed MCP.** Start with a first prompt. Verify folder, options, tools, permissions, creator colors
  even across a route, and one linked reply. Arrange a ring so every CLI sends and receives.
- **Guest.** Use the launcher from status in a private project outside Framework. Check visibility,
  acceptance versus reading, withdrawal on departure and disappearance on disconnect. A Guest's child
  uses default colors. A nested CLI gets its own Guest. Try a second relay installation if selectable.

### Checks for single rules

| Risk | Check |
| --- | --- |
| Project cleanup fails (START-39) | Block the original file location with a folder at last exit. Check the logged path, put the file back and restart with the agent listed. Compare bytes with the pre-run copy. |
| An upgrade silently changes identity (SEC-25, MCP-4) | On all three systems use Devin and Muse Code with a project MCP entry, and Qoder. Call a tool on 0.1.1, upgrade the daemon and call again. Stop only the new daemon and retry. Keep the same agent, keeper, CLI and relay identities. |
| A saved hop still accepts TCP at its obsolete address (NET-15, NET-33) | Stall login. Compare the machine, old address and deadline on direct, forwarded and local list calls. Add the new address and restart. IDs and routes must survive. |
| SSH errors or partial revocation (SEC-13, SEC-33, SEC-37) | Compare OpenSSH failures with human advice and fixed agent reasons. Private option paths must stay out of logs and output. Force a lock failure on Unix and retry by ID. On Windows use an isolated protected file and set the test paths only for the test process. Leave the machine's own OpenSSH configuration untouched. Expect `requires_administrator` after bidirectional removal, then retry elevated in the same test home with and without a saved connection. Remove only the selected machine's marked lines. |
| Interrupted topology write (NET-4, STORE-2) | Interrupt publication, restart and require one complete snapshot of names, paths, retired paths and last contacts. |
| A reused machine name hides a new ID (NET-4, NET-35) | Upgrade saved 0.1.1 paths to and through the old hop. With that hop removed, open its replacement. Verify both paths retire. Compare three lists and status with the machine list. Expect no warnings and test the new ID after sleep. With the old ID saved, retain explicit wake. An incomplete table must leave paths intact. |
| A watch outlives an address change (LIFE-2, NET-27, DAPI-19) | Introduce a name collision, rename one machine, compare addresses on existing and fresh watches and deliver to the new address. Include a collision with the local name. |

### Each CLI from the home folder

Before each release, test final packages on Mac, Linux VM and Windows with separate Facade homes.
Get permission before touching the person's home. Record the original bytes and back up
all affected settings, trust files, hooks and project folders before the first launch.

- `~/.grok/config.toml` and `~/.grok/trusted_folders.toml`
- `~/.kiro/agents/`, `~/.devin/` and `~/.copilot/`
- `~/.codex/config.toml`, `~/.claude.json` and `~/.cursor/mcp.json`
- Every project folder a CLI might write in the home folder, including `.grok`, `.kiro`,
  `.devin` and `.agents`

Start each CLI there attached and detached. Send one message, wait for the reply and stop each.
Compare after all exits. Report additions or changes beyond what the CLI saves itself before restoring
anything. Record a missing login as untested.

### A full round

A full round has its own item and DRI. Run on the first candidate and final commit subject to
[reuse of evidence](#judge-and-record). Between them recheck each fix where the failure occurred.

1. Verify packages and hashes and have each CLI answer alone. Have one agent start every CLI on each
   machine. Exercise local and remote detached starts, Shell delivery, MCP starts and a ring across
   all CLIs. Test mouse, keys, selection, copy and scrolling in Terminal.app and VS Code.
2. Try send, type, CLI exit, Ctrl+], stop, resume, Attach, rename and screen separately in Starting,
   Idle, Working, Waiting for you, Error and Ended. Recreate each of the 54 combinations per CLI.
   Refusals leave state unchanged. Record unreachable cases.
3. Cover every pair of source system, destination system, hop count and login shell values. Include
   local, LAN, WAN, forwarded, ProxyJump and SOCKS routes, both cold and warm. Distinguish request
   direction from SSH direction. Check bootstrap, authentication, one-way access, fan-out, alternate
   paths, sleep and wake. Exchange between every machine pair. Exercise list, both kinds of start,
   replies, Attach, resume, stop and cleanup. If approved, break a link, check an unaffected route,
   reconnect and count outcomes. Reproduce failures on the same topology. List uncovered pairs.
4. Follow [performance](performance.md). Include Mac and Linux regions with markedly different RTTs.
   Record loss, RTT and SSH login before and after each path. Take at least 30 warm samples per route
   for delivery, detached readiness, echo, pushed screen, list and local list. Compare p50 and p95
   with the same local action. Separate CLI startup. Investigate excess over one or two round trips
   for delivery, one for echo, half for pushed output or the slowest path for a list.
5. Soak every supported CLI for two hours. Include an approved link failure, daemon restart and
   takeover with delivery pending. Compare tools, readiness and a round trip at each end. Check
   keeper, CLIs, sessions and single outcomes. Separate fault periods from idle CPU, memory and
   handle trends. Report actual duration. Windows has had targeted checks only. Defender quarantined
   unsigned packages during a batch start in 0.0.2. No full Windows round has been established.
6. Check installed Shell help, options, aliases, examples, both output streams and exit codes.
   Exercise installed MCP instructions, tools and arguments as a managed agent and Guest. Check
   permissions, refusals, waits and receipts. Compare public descriptions and installation and
   upgrade instructions with actual platforms and architectures. List unverified claims.

### Judge and record

Keep the original failure and each attempt separately. Cite the evidence by record and commit.
Record the full revision, package and executable hashes, installed programs, CLI and editor builds,
machine role, launch source, terminal, initial state, action, expected and actual result and verdict.
Check the final screen, logs, store when used, handles and remaining processes. End only your own. Keep raw evidence. Remove identities and secrets before
sharing (REL-28). Distinguish replay, stand-in and live results.

Carry a pass forward only after comparing the builds and the entire exercised path, including
configuration, permissions, instructions, dependencies, routes and packaging. Even a one-line change
to the applicable driver rule can invalidate it. Repeat changed, missing, unresolved or failed checks.
Record a blocked check and its reason, or evidence that a check cannot apply. A quota limit leaves a
check blocked. The Release Manager accepts reuse at integration.
For review and approval see the [release process](../release/process.md) (REL-13 through REL-17, REL-29).
