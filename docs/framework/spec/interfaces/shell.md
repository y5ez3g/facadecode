# Shell

Use SHELL for command syntax, exits, output and environment variables. See [lifecycle](../lifecycle.md) and
[messaging](../messaging.md) for the effects. Check help changes against the expected output (`framework/tests/golden/help/`).

## Rules

| ID | Rule |
| --- | --- |
| SHELL-1 | THE Shell MUST offer the public commands start, stop, list, resume, rename, attach, send, screen, type, status, machine (add, connect, list, remove, rename) and upgrade, each in one root help group. |
| SHELL-2 | WHEN help is asked in any supported form, THE Shell MUST print the one matching page to standard output and exit 0. |
| SHELL-3 | WHEN a command that needs arguments runs without any, THE Shell MUST print its help to standard error and exit 2. |
| SHELL-4 | WHEN the version is asked, THE Shell MUST print `facade <build>` and exit 0; IF a command or option is unknown, THEN THE Shell MUST print an error with a tip and exit 2; THE Shell MUST NOT reach Facade Framework in either case. |
| SHELL-5 | THE Shell MUST pass every word after the CLI name to the CLI unchanged and MUST NOT pass a Facade Framework option placed after the SSH arguments to `ssh`. |
| SHELL-6 | WHEN a command ends, THE Shell MUST exit with code 0 for success, 1 for failure and 2 for a usage error or `invalid_argument`. WHEN the run watched by a foreground `start`, `resume` or `attach` ends, THE Shell MUST instead use the CLI's exit code if known, otherwise 128 plus the signal number if known, otherwise 1. WHEN the attached agent is removed or the Shell can no longer reach it, THE Shell MUST exit with code 1. |
| SHELL-7 | THE Shell MUST write results and receipts to standard output and guidance, diagnostics, progress and errors to standard error. IF standard output closes early, THEN THE Shell MUST end with code 0. |
| SHELL-8 | WHEN a command fails, THE Shell MUST print the cause in the service's words and the next step where one exists. |
| SHELL-9 | Retired. See LIFE-44. |
| SHELL-10 | WHEN `start` or `resume` runs, THE Shell MUST carry its UTF-8 environment and folder, and MUST name the variables it left out. |
| SHELL-11 | WHEN `start -d` succeeds, THE Shell MUST print the agent's name and reference; IF no CLI is given, THEN THE Shell MUST list the CLIs it can start and exit 2; IF `--workdir` is empty, THEN THE Shell MUST refuse it. |
| SHELL-12 | IF `list`, `stop` or `resume` gets two scopes, a scope with agents, or a resume scope with a reference or `-d`, THEN THE Shell MUST exit 2 without starting Facade Framework. |
| SHELL-13 | WHEN `stop` receives all target receipts, THE Shell MUST print each accepted target. IF any target failed, THEN THE Shell MUST report all failures after printing the accepted targets and exit with code 1. |
| SHELL-14 | Retired. See LIFE-26. |
| SHELL-15 | IF `screen -n` specifies a line count N outside the range 1–2,000, THEN THE Shell MUST refuse the command. IF `-n` is omitted, THEN THE Shell MUST use 50 for N. WHEN `screen` has output to display, THE Shell MUST print the last N logical lines from the agent's screen and scrollback combined as plain text ending in a line break. IF the agent has no terminal output, THEN THE Shell MUST print "<agent> has no terminal output yet." on standard error. |
| SHELL-16 | WHEN `type` receives valid input, THE Shell MUST send all supplied text and keys (`-k` or `--key`) in argument order in a single call. IF a text argument is empty or contains a control character, a key is unknown, the command specifies more than 100 keys or the input exceeds 1 MiB, THEN THE Shell MUST exit with code 2 without contacting the daemon. |
| SHELL-17 | IF `send` combines `-w` and `-r`, specifies a timeout outside the range of 1 to 300 seconds or supplies message text that violates MSG-3, THEN THE Shell MUST exit 2; WHEN a wait expires, THE Shell MUST report the known outcome and exit 1. IF the send call reaches the Shell deadline without a delivery or reply receipt, THE Shell MUST identify the wait, explain that delivery is unknown and give the screen command to check a managed recipient. |
| SHELL-18 | WHEN `status` runs without an agent, THE Shell MUST start the local Facade Framework if it sleeps and print the state, home, Guest MCP launcher and each machine's CLIs. WHEN `status AGENT` shows a running agent whose input state is unknown, THE Shell MUST show the input reader's finding. |
| SHELL-19 | IF the `--home` path supplied to `machine add` or `machine connect` is not absolute, THEN THE Shell MUST reject it before running SSH. |
| SHELL-20 | IF a new machine name holds anything but lowercase letters, digits and hyphens, THEN THE Shell MUST refuse it before contacting Facade Framework, and THE daemon MUST refuse it too. |
| SHELL-21 | IF `upgrade --version` is not three decimal numbers, THEN THE Shell MUST exit 2 before any download. |
| SHELL-22 | WHEN `daemon`, `keeper`, `hook`, `machine serve` or `machine ssh-admin` fails, THE Shell MUST print `facade: <error>`; WHEN a hook runs, THE Shell MUST exit 0 and MUST NOT start Facade Framework. |

### Details

- (SHELL-2) The Shell parses its arguments before it opens any connection, so help and usage errors never wake a
  machine.
- (SHELL-5) Even an option such as `-m` goes to the CLI if it follows the CLI name.
- (SHELL-6) The Shell exits with code 1 if a stop or send fails in part. If a signal ends Attach itself, the Shell
  exits with 128 plus the signal number. The hidden command `machine serve --no-start` exits with code 3 if the daemon
  is not running.
- (SHELL-11) If `start -d` creates a worktree, it also prints the worktree's path.
- (SHELL-13) If a route supplies only the final response, `stop` waits for that response (DAPI-21).
- (SHELL-16) With one text argument and no keys, `type` still accepts `--enter` after the text as an alias for
  `-k Enter`. The help omits this older form.
- (SHELL-17) The `send -t` timeout covers the entire command. The default timeout is 30 seconds. If delivery is
  unknown, the message may be unsaved, queued or already delivered. Check with the recipient before sending it again.
- (SHELL-20) A machine name must also start with a letter or digit.
- (SHELL-22) The hidden command `machine link` reports errors the same way as public commands.

## Output

- **`list`** shows running managed agents and connected Guests, newest first. Its `Session` column has the session's
  saved native name, a preview of an unnamed session, or `-`.
- **`status`** without an agent shows versions, the active agent count, the Facade home and settings file, the daemon
  and keeper process IDs and the Guest launcher. It lists local CLIs first, then each remote machine's CLIs or the
  reason that machine did not answer. For an agent, **Launch notes** report anything Facade Framework could not provide
  and any settings that do not apply to the run or conflict with it.
- **`resume`** without a reference shows `Ended` rows for managed agents and `Saved` rows for sessions in CLI history
  for the current folder. A `Saved` row uses the first eight characters of the session ID if they form a unique, valid
  reference that needs no normalization. Otherwise it uses the full ID.

## Environment variables

| Variable | Read or set by | Meaning |
| --- | --- | --- |
| `FACADE_HOME` | Shell, relay, services | Absolute path to the Facade home. If unset or empty, use the installation's home if available, otherwise `~/.facade`. A relative path is an error. |
| `HOME`, `USERPROFILE` | Shell, relay | The home folder that holds the default `.facade` when no installation home applies |
| `FACADE_AGENT` | Set for managed runs. Among Shell commands, only `facade hook` reads it. | Agent ID for the run |
| `FACADE_RUN` | Set by Facade Framework in a managed Kiro run; read by `facade hook` | The path of the run's folder (START-36) |
| `FACADE_RUN_TOKEN` | Set for runs that need it | Private credential for the run's relay. A new run never inherits it. |
| `OSC7577_TOKEN` | Set for runs of built-in CLIs | The token that the CLI signs its OSC 7577 reports with (START-16). A new run never inherits it. |
| `FACADE_STARTUP_SELECT_HOME`, `FACADE_STARTUP_REPORT`, `FACADE_EDITOR_STARTUP_REPORT`, `FACADE_UPGRADE_REPORT` | Facade Framework's own launchers | Internal handshakes between the relay, editor, upgrade and `facade daemon`; not for people |
| `FACADE_TEST_*` | Builds with debug assertions | Test hooks |

## Not done

- No shell completion command, no `ls`, `rm`, `remove`, `inspect` or `version` command; these are unknown commands.
- No machine-readable output format.
- Commands read settings from `facade.json`. There is no per-command configuration file.

## Change guide

- After a change to the help, regenerate the golden pages from `framework/` with
  `FACADE_REGENERATE=1 cargo test --locked -p facade-scenarios --test commands`.
- Run the `facade` unit tests and the `cli` and `commands` scenarios.
