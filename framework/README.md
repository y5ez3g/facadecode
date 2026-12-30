# Facade Framework

Facade Framework runs AI coding CLIs, such as Claude Code and Codex, as agents. Each agent runs in a terminal that you
can open and return to later. Facade Framework reads the screen, types into the terminal, delivers messages between
agents and provides tools through MCP. [What you can do with it](../docs/product.md) shows it in use.

With YOLO on (the default), Facade Framework turns off tool approval prompts and sandboxing where the CLI allows it, and
the agent can reach all agents on reachable machines. With YOLO off, the CLI uses your approval mode and sandbox
settings, and the agent can reach only agents in the same creation tree.

This folder is a Rust workspace. It builds two programs for release:

- `facade`: the commands a person runs, the hooks a CLI runs, and two services, the keeper and the daemon.
- `facade-mcp`: the relay a CLI runs as Facade Framework's MCP server.

[How Facade Framework is built](../docs/framework/README.md) explains the parts and how a message reaches an agent.

## Build and test

With Rust installed through rustup, run these commands from the repository root. `framework/rust-toolchain.toml` selects
the toolchain.

```sh
cd framework
cargo build              # builds the programs and the test tools in target/debug/
scripts/test-all.sh      # runs every test
```

On Windows, run `scripts\test-all.ps1` in PowerShell instead of `scripts/test-all.sh`.

`scripts/test-all.sh` creates a temporary home folder for the test run, and each scenario uses a Facade home of its own.
At the end, it reports anything the tests wrote to the temporary home folder and any process they left running. Tests
that need this isolation refuse to run under a plain `cargo test`.

The scenario tests in `tests/` run the built programs and drive `facade-fakecli`, a test CLI with an input box.

The stress test is a separate program. On macOS or Linux, run it in `framework/`:

```sh
CARGO_PROFILE_RELEASE_DEBUG_ASSERTIONS=true cargo run --release -p facade-scenarios --bin facade-stress
```

## Try it in a temporary Facade home

`FACADE_HOME` picks a Facade home: its own services, agents, agent numbers and logs. Without it, the home is
`~/.facade`. These steps use a temporary home and the test CLI, so they touch no real CLI account or session.

After `cargo build`, run these commands from `framework/`. An agent's terminal inherits the run's environment.
`facade hook` uses `FACADE_AGENT` or `FACADE_RUN` to find the run. MCP server entries can use `FACADE_RUN_TOKEN` to
authenticate the relay.

In an agent's terminal, clear those three variables before setting `FACADE_HOME`. On macOS or Linux, run
`unset FACADE_AGENT FACADE_RUN FACADE_RUN_TOKEN`. Leave `FACADE_LAUNCH_ENV` set. The daemon uses it to undo the
current run's changes to launch settings before starting another agent.

```sh
export FACADE_HOME=$(mktemp -d)
export PATH="$PWD/target/debug:$PATH"
facade --help
facade start --help
facade start fake                          # Ctrl-] detaches and leaves the agent running
facade start -d --name two fake            # starts in the background and prints the name and reference
facade list
facade type two "hello" --enter
facade send two "a message"                # confirms the message was saved to the inbox
facade screen -n 20 two
facade status two                          # state, working directory and launch details
facade stop two                            # ends the CLI and keeps the agent record for 30 days
```

`fake` is the test CLI's rule. Only builds with debug assertions, such as `cargo build`'s, have it. A CLI's rule tells
Facade Framework how to start the CLI, recognize its state and resume its session. The test CLI reports the session that
`FAKECLI_SESSION` names, so this agent can resume:

```sh
FAKECLI_SESSION=86da4482-2bae-4a45-b193-a5664c19826a facade start -d --name three fake
facade status three
```

Once `status` shows the session ID, stop and resume the agent:

```sh
facade stop three
facade resume -d three                    # continues the session and prints the same agent reference
```

Use an agent's name, a bare ID such as `a2`, or its full reference from the list, such as `a2@laptop`.

`facade status` shows the Facade home and, when it responds, this command's version, the running services and the agent
count. A service using a different build shows its build beside its PID. Status makes one connection attempt without
starting or upgrading Facade Framework. The logs are in `$FACADE_HOME/framework/logs/`. `facade --version` prints the
command's version locally.

To clean up this temporary home, stop all running managed agents and wait for the daemon's socket to close before
deleting the folder. The daemon exits 30 seconds after it has no running agent, client or unfinished work. The keeper
exits with it.

```sh
facade stop --all
socket=/tmp/facade-framework-$(id -u)/daemon-$(printf %s "$FACADE_HOME" | shasum -a 256 | cut -c1-10).sock
while [ -e "$socket" ]; do sleep 0.2; done
rm -rf "${FACADE_HOME:?}"
```

On Windows, use the PowerShell commands below. In an agent's terminal, first run
`Remove-Item Env:FACADE_AGENT, Env:FACADE_RUN, Env:FACADE_RUN_TOKEN -ErrorAction Ignore`. Leave `FACADE_LAUNCH_ENV`
set.

```powershell
$env:FACADE_HOME = Join-Path ([IO.Path]::GetTempPath()) "facade-try-$(Get-Random)"
$env:PATH = "$PWD\target\debug;$env:PATH"
facade --help
facade start --help
facade start fake                          # Ctrl-] detaches and leaves the agent running
facade start -d --name two fake
facade list
facade type two "hello" --enter
facade send two "a message"
facade screen -n 20 two
facade status two
facade stop two
$env:FAKECLI_SESSION = '86da4482-2bae-4a45-b193-a5664c19826a'
facade start -d --name three fake
Remove-Item Env:FAKECLI_SESSION
facade status three                       # check for the session ID before stopping
```

Once the session ID appears:

```powershell
facade stop three
facade resume -d three
```

To clean up the temporary home, stop all running managed agents and wait for the keeper's named pipe to close before
deleting the folder:

```powershell
facade stop --all
$sha = [Security.Cryptography.SHA256]::Create().ComputeHash([Text.Encoding]::UTF8.GetBytes($env:FACADE_HOME))
$pipe = "\\.\pipe\facade-framework-keeper-" + (-join ($sha[0..4] | ForEach-Object { $_.ToString('x2') }))
while ([IO.Directory]::GetFiles('\\.\pipe\') -contains $pipe) { Start-Sleep -Milliseconds 200 }
Remove-Item -LiteralPath $env:FACADE_HOME -Recurse -Force
```

## Platforms

Facade Framework builds for macOS and for Linux, each on x64 and arm64, and for Windows 11 or Windows Server 2022 and
later on x64 and Windows 11 on arm64. Linux needs kernel 5.3 or newer, with process descriptors (`pidfd_open`) allowed.
Windows builds with the MSVC toolchain and carries Microsoft's [ConPTY files](vendor/README.md), which the build copies
beside the programs.

On some Linux systems, systemd stops agents started over SSH when the login session ends. See
[SSH session limits](../docs/framework/spec/network.md#not-done).

## What is in this folder

| Folder | What it is |
| --- | --- |
| `crates` | Facade Framework's code: one crate for each of its [eight islands](../docs/framework/README.md#the-eight-islands) |
| `tests` | Scenario tests, the test CLI `facade-fakecli`, and the stress test `facade-stress` |
| `vendor` | The terminal emulator and its parser, with [our changes](vendor/README.md), and Microsoft's ConPTY package for Windows |
| `protocol` | The daemon and keeper protocol files, generated by `crates/base/tests/protocol_files.rs`. Regenerate them after changing the Rust definitions. |
| `scripts` | Scripts to run tests, find leftover processes, check each commit, verify that agents outlive an SSH login, build packages and measure performance |

`islands.json` says what each island is in charge of and which others it may use.

## Read next

- [Documentation by topic](../docs/framework/README.md#documents): behavior, interfaces, islands and checks.
- [How to contribute](../CONTRIBUTING.md): the checks a change needs, and how to add a CLI.
- [Glossary](../docs/framework/glossary.md): the terms used in the code and the guides.
