# Drivers

Each built-in CLI has a driver in `framework/crates/drivers/src/<cli>/`. The driver tells the kernel how to
start the CLI, configure its tools and hooks, read its state and resume its sessions.

Read this page before you add a CLI or change how Facade Framework works with one.

## What it owns

Keep data in the [CLI rule file](../spec/interfaces/cli-rule-format.md) and use Rust for behavior the file cannot
describe. The driver knows the CLI's file formats, environment variables and session history.

| File | What it holds |
| --- | --- |
| `<cli>.json` | The CLI's rules. Patterns are Rust regular expressions. |
| `settings.jsonc` | The CLI's section of the settings template. Every CLI that ships has one. |
| `mod.rs` | The private `Driver` struct, its `Program` and `Reading` implementations and code shared by its modules. |
| `launch.rs` | The `Launch` implementation. |
| `session.rs` | The `Session` implementation and, for some CLIs, code that extracts session data from hooks. |
| `tools.rs` | Grok Build and Muse Code implement `Tools` here. Other drivers implement it in `mod.rs`. Devin, Grok Build and Kiro also define shared project entries here. |
| `cases/` | Recordings for tests. |

Declare additional Rust files as private modules in `mod.rs`. Keep `launch` and `session` independent of each other.

## Boundaries

The kernel owns shared behavior and supplies the run's paths and the screen
[`Frame`](../../../framework/crates/kernel/src/interface/reading.rs). Drivers start no programs, make no daemon
connections and never write to the terminal. The actor owns each run's tool startup plan and checks
the driver's requests before issuing them. In this crate, only tests and their helpers use
`facade-screen`.

Use base's `system::SYSTEM` to select platform data, `env_var`, `set_env_var` and `remove_env_var` for the CLI's
environment, and `home_folder_in` for its home folder. Preserve the person's settings. Change or remove only entries
Facade Framework wrote.

The [boundary tests](../../../framework/crates/drivers/tests/boundary.rs) check ARCH-6. The source checks scan
production Rust tokens without expanding macros or evaluating expressions.

| Where | What fails the check |
| --- | --- |
| `build.rs` and shared driver code | A whole string literal naming a CLI or an identifier naming a generated driver module |
| A CLI's folder | Any generated driver module name, even its own, `crate`, `Catalog`, `catalog()` or a string literal with `..` as a path component |
| Kernel and daemon | A CLI name, a long option from a rule's `launch` or `session` section, or `facade_drivers` |
| Daemon and `facade` | The token `profile` or `Profile` |
| Kernel schema | A field outside `own` used by fewer than two shipping CLIs without an explanation in `SHARED`, or an entry in `SHARED` missing from the schema |

## Interface

[`catalog()`](../../../framework/crates/drivers/src/lib.rs) returns the kernel's `Catalog`. The `facade` program
installs it at startup. The daemon's tests and scenario tests use it directly. Tests and builds with the
`test-support` feature also expose `test_support`. Production callers use the [kernel interface](kernel.md#interface)
to ask about a CLI.

### A CLI's driver

Each driver implements five kernel traits. Only `Launch::prepare` and `Session::history` lack defaults.

| Trait | Operations | Why the driver supplies them |
| --- | --- | --- |
| [`Program`](../../../framework/crates/kernel/src/interface/mod.rs) | `installed`, `command`, `check_version` | An installer may put the program in a folder that is not on `PATH`. A wrapper can specify the path to an installed executable. Only the driver knows which versions it supports and how to determine the installed version. |
| [`Launch`](../../../framework/crates/kernel/src/interface/launch.rs) | `prepare` | The program defines its server format, which existing entries conflict and how it reports its session. Merging arguments and settings must preserve the person's own options, and an effort can be kept to one run only by overriding settings. |
| | `setting` | A configuration override can select the model or reasoning effort or set a key that Facade Framework manages. Only the driver knows the CLI's keys and value formats. It can also explain why a managed run cannot use an option. |
| | `on_start`, `on_end` | Some CLIs read MCP server, hook or agent definitions only from their own configuration files and those in the project. The driver adds shared entries to the project files and removes them when the last run of that CLI in the project ends. |
| | `leave_run` | A child launch must inherit neither the path to a run's private folder nor the run's inline settings. Some CLIs combine settings for one run with the person's own settings in a single environment variable. |
| [`Tools`](../../../framework/crates/kernel/src/interface/tools.rs) | `on_hook` | A CLI can report its session through a custom event. The same hook may also run for a subagent's session, a background job or another run. A tool approval must use the CLI's reply format. |
| | `start_tools` | A CLI may wait for an interactive command before starting its tool servers. The driver can return a `ToolStartup` plan to request the command and check the result. The default returns no plan. |
| | `relay_owner` | A CLI can start a relay through helper processes and identify the relay's session in the call metadata or the relay's environment. By default, a relay without a run credential does not belong to the run. |
| [`Session`](../../../framework/crates/kernel/src/interface/session.rs) | `history`, `read_reported` | Each CLI chooses where and how to store sessions. A reported transcript path can identify a saved session directly. |
| | `canonical_id` | A CLI can use session IDs other than UUIDs. |
| | `session_to_resume` | If a CLI cannot reopen an unsaved session, its driver decides whether to start a new session or refuse the resume. |
| [`Reading`](../../../framework/crates/kernel/src/interface/reading.rs) | `state`, `still_starting`, `rewrite_report` | Some CLIs use distinctive screen layouts or wording to report their state. |
| | `answers_ask`, `answer_rows` | A CLI may use the same wait report for an interactive prompt and a finished reply. `answers_ask` identifies the wait kind and the state to record when ordinary input returns. `answer_rows` checks whether the CLI redrew the required rows in the same frame. This distinguishes a fresh prompt from one left on screen. |
| | `status_glyph` | A CLI may omit its status glyph from the window title when the terminal accepts its status reports. The driver chooses the glyph and how long to display it. |

## How it works

1. [`build.rs`](../../../framework/crates/drivers/build.rs) generates a `Registration` for each CLI in display order
   (SET-6). It binds the name and `Driver` type to the embedded rule file and settings template. Test-only CLIs have
   no template and require debug assertions or the `perf` feature. Program names and display orders must be unique.
2. On first use, the catalog parses the rule files. The `cli` key must match the file name. The kernel checks the
   shared sections and reads `own` into `Driver`. Reject unknown fields and use an empty struct if there is no
   `own` section. A bad rule makes `Catalog::get` fail for that CLI alone (SET-9).
3. The kernel reads arguments according to `launch.arguments`. The driver identifies managed options through
   `Launch::setting` and fills in a `LaunchPlan` through `Launch::prepare`. The
   [startup rules](../spec/startup.md#rules) cover argument order (START-7 and START-8), wrappers (START-21),
   hooks (START-23), session selection (START-64) and version checks (START-68). See also
   [LIFE-48](../spec/lifecycle.md#rules) for Grok Build's session ID.

In the kernel's [`launch.rs`](../../../framework/crates/kernel/src/interface/launch.rs), `arguments` inserts `args.late`
just before the person's `--` or at the end if there is no `--`. If a tool option would consume the person's arguments
because it comes immediately before them, the kernel moves the entire group of tool arguments after `args.late`.
It inserts the startup arguments last, still before any `--`. When the person supplies `--mcp-config`, Claude Code's
driver puts the run's `--mcp-config` in `args.late`.

### Starting tools before the first turn

Antigravity's `ToolStart` in `agy/mod.rs` checks the cursor row before requesting `/mcp` (START-47).
When the actor sends the command to the terminal, the plan saves the contents of the cursor row.
It waits for a fresh echo on that row, even if the row moves. The echo must remain visible for 200 ms
before Enter. The driver requests Escape only when a single complete frame shows both the open
panel and the server's ready status. The pause starts when the terminal finishes writing Escape.
If setup times out, the person can type. Messages still wait while the command or panel remains.

## Change guide

- Follow [Adding a CLI](../../../CONTRIBUTING.md#adding-a-cli). For screen readings, see
  [terminal input](kernel-agent.md#terminal-input) and [recordings](../quality/testing.md#recordings).
- From `framework/`, run `scripts/test-all.sh target/drivers.log -- --locked -p facade-drivers`. For launch changes,
  also run the scenarios that start the test CLI. For changes affecting a real CLI, follow
  [acceptance](../quality/acceptance.md) with the owner's prior approval (ENG-24).
- Update [startup](../spec/startup.md) for launch and tools, [messaging](../spec/messaging.md) for delivery and this
  page for driver interfaces.
