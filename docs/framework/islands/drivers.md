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
| `settings.jsonc` | The CLI's section of the settings template. A CLI without one is for tests and never ships. |
| `mod.rs` | The private `Driver` struct, its `Program` and `Reading` implementations and code shared by its modules. |
| `launch.rs` | The `Launch` implementation. |
| `session.rs` | The `Session` implementation and, for some CLIs, code that extracts session data from hooks. |
| `tools.rs` | Grok Build and Muse Code implement `Tools` here. Other drivers implement it in `mod.rs`. Devin, Grok Build, Kimi Code and Kiro also define shared project entries here. |
| `cases/` | Recordings for tests. |
| `tests/` | Tests that replay the CLI's recordings against a running agent. The kernel runs each file's tests in the kernel module with the same file name. |

Declare additional Rust files as private modules in `mod.rs`. The build script declares the files in `tests/`. Keep
`launch` and `session` independent of each other.

## Boundaries

The kernel owns shared behavior and supplies the run's paths and the screen
[`Frame`](../../../framework/crates/kernel/src/interface/reading.rs). Drivers start no programs, make no daemon
connections and never write to the terminal. A driver can plan keys for a start (START-73); the actor checks each
request before it writes. In this crate, only tests and their helpers use `facade-screen`.

Use base's `system::SYSTEM` to select platform data, `env_var`, `set_env_var` and `remove_env_var` for the CLI's
environment, and `home_folder_in` for its home folder. Preserve the person's settings. Change or remove only entries
Facade Framework wrote.

The [boundary tests](../../../framework/crates/drivers/tests/boundary.rs) check ARCH-6. The source checks scan
production Rust tokens without expanding macros or evaluating expressions.

| Where | What fails the check |
| --- | --- |
| `build.rs` and shared driver code | A whole string literal naming a CLI or an identifier naming a generated driver module |
| A CLI's folder | Any generated driver module name, even its own, `crate`, `Catalog`, `catalog()` or a string literal with `..` as a path component |
| Kernel, daemon, keeper, relay and screen | A CLI name, a long option from a rule's `launch` or `session` section, or `facade_drivers` |
| Daemon and `facade` | The token `profile` or `Profile` |
| Kernel schema | A field outside `own` that fewer than three shipping CLIs use and `SHARED` does not list |
| The five traits a driver implements | A method that fewer than three shipping CLIs implement and `SHARED` does not list |
| `SHARED` | An entry for a field or method that no longer exists or that at least three shipping CLIs use. The tests count how many drivers implement each method. They skip `SHARED` entries that cover only part of a method or one value of a field. |

## Interface

[`catalog()`](../../../framework/crates/drivers/src/lib.rs) returns the kernel's `Catalog`. The `facade` program
installs it at startup. The daemon's tests and scenario tests use it directly. Tests and builds with the
`test-support` feature also expose `test_support`. Production callers use the [kernel interface](kernel.md#interface)
to ask about a CLI.

### A CLI's driver

Each driver implements five kernel traits. Only `Launch::prepare` and `Session::history` lack defaults.

| Trait | Operations | Why the driver supplies them |
| --- | --- | --- |
| [`Program`](../../../framework/crates/kernel/src/interface/mod.rs) | `command` | An installer may put the program in a folder that is not on `PATH`; a wrapper can specify how to run the installed executable directly. |
| [`Launch`](../../../framework/crates/kernel/src/interface/launch.rs) | `prepare` | The program defines its server format, which existing entries conflict and how it reports its session. Merging arguments and settings must preserve the person's own options, and an effort can be kept to one run only by overriding settings. |
| | `setting` | A configuration override can select the model or reasoning effort or set a key that Facade Framework manages. The driver returns the key even when it cannot read the selected value. It can also explain why a managed run cannot use an option. |
| | `on_start`, `on_end` | Some CLIs read MCP server, hook or agent definitions only from their own configuration files and those in the project. The driver identifies the files each run may read. It removes its unchanged entry only when no other run of the same CLI may read that file. |
| | `start_keys` | A CLI may need keys before its first message, such as a command that starts its tool servers. The driver returns a `StartKeys` plan that says what to press and what to wait for. The default returns none. |
| [`Tools`](../../../framework/crates/kernel/src/interface/tools.rs) | `on_hook` | A CLI can report its session through a custom event. The same hook may also run for a subagent's session, a background job or another run. A tool approval must use the CLI's reply format. |
| | `relay_owner` | A CLI can start a relay through helper processes and identify the relay's session in the call metadata or the relay's environment. By default, a relay without a run credential does not belong to the run. |
| [`Session`](../../../framework/crates/kernel/src/interface/session.rs) | `history`, `read_reported` | Each CLI chooses where and how to store sessions. A reported transcript path can identify a saved session directly. |
| | `canonical_id` | A CLI can use session IDs other than UUIDs. |
| [`Reading`](../../../framework/crates/kernel/src/interface/reading.rs) | `on_report` | The driver interprets the report using the screen as it appeared when the report arrived, before any later output. The actor uses that interpretation to check whether the message was delivered. |
| | `state` | Some CLIs use distinctive screen layouts or wording to show their state. Only the Muse Code driver uses `written(row)` in `state` to check whether the CLI redrew the prompt and both borders of the idle input box in a single frame that began after the question report (MSG-30, MSG-48). |
| | `before_typing` | A CLI may report Idle before it can accept a message, or it may need input from its terminal first. Before each message, the kernel asks the driver whether typing can begin. Based on the current frame alone, the driver allows typing, reports that the CLI is still starting (MSG-28) or specifies the bytes the CLI needs first (MSG-33). Only Qwen Code's driver requests bytes. |
| | `shown_wait` | Use `shown_wait` when recognizing a notice depends on its position relative to the input box or when the driver cannot classify a menu as a sign-in, an approval request or a question. The `menus` rules cannot express either case. |
| | `window_title` | A CLI may omit its status glyph from the window title when the terminal accepts its status reports. The driver can return a complete title with the current status glyph or return `None` to keep the CLI's title. |

## How it works

1. [`build.rs`](../../../framework/crates/drivers/build.rs) generates a `Registration` for each CLI in display order
   (SET-6). It binds the name and `Driver` type to the embedded rule file and settings template. A CLI without a
   template is for tests and requires debug assertions or the `perf` feature. Program names and display orders must
   be unique.
2. On first use, the catalog parses the rule files. The `cli` key must match the file name. The kernel checks the
   shared sections and reads `own` into `Driver`. Reject unknown fields and use an empty struct if there is no
   `own` section. A bad rule makes `Catalog::get` fail for that CLI alone (SET-9).
3. The kernel reads arguments according to `launch.arguments`. The driver identifies managed options through
   `Launch::setting` and fills in a `LaunchPlan` through `Launch::prepare`. The
   [startup rules](../spec/startup.md#rules) cover argument order (START-7 and START-8), wrappers (START-21),
   hooks (START-23) and session selection (START-64). See also
   [LIFE-48](../spec/lifecycle.md#rules) for Grok Build's session ID.

In the kernel's [`launch.rs`](../../../framework/crates/kernel/src/interface/launch.rs), `arguments` inserts `args.late`
just before the person's `--` or at the end if there is no `--`. If a tool option would consume the person's arguments
because it comes immediately before them, the kernel moves the entire group of tool arguments after `args.late`.
It inserts the startup arguments last, still before any `--`. When the person supplies `--mcp-config`, Claude Code's
driver puts the run's `--mcp-config` in `args.late`.

## Change guide

- Follow [Adding a CLI](../drivers/README.md#adding-a-cli). For screen readings, see
  [terminal input](kernel-agent.md#terminal-input) and [recordings](../quality/testing.md#recordings).
- From `framework/`, run `scripts/test-all.sh target/drivers.log -- --locked -p facade-drivers`. For launch changes,
  also run the scenarios that start the test CLI. For changes affecting a real CLI, follow
  [acceptance](../quality/acceptance.md) with the owner's prior approval (ENG-24).
- Update [startup](../spec/startup.md) for launch and tools, [messaging](../spec/messaging.md) for delivery and this
  page for driver interfaces. When you change one CLI, update its page in
  [`docs/framework/drivers/`](../drivers/README.md) in the same change.
