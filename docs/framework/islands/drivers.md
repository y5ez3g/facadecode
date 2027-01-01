# Drivers

Drivers translate CLI launches, hooks, sessions and screens for the kernel. Use this page to change
an interface or [remove a CLI](#removing-a-cli). To add one follow the [contributor guide](../drivers/README.md).

## What it owns

Keep data in the [CLI rule file](../spec/interfaces/cli-rule-format.md) and use Rust for behavior the file cannot
describe. The driver knows the CLI's file formats, environment variables and session history.

Keep launch and session code independent. Declare helper modules privately. Let the build discover
replay tests.

## Boundaries

The kernel supplies the paths and a screen frame. Drivers never start programs, connect to the
daemon or write to the terminal. The actor checks every startup key a driver proposes (START-73).
Only tests and helpers in this crate may depend on Screen.

Use Base for platform, environment and home selection. Preserve personal settings and remove only
entries the integration wrote.

The boundary checks (`framework/crates/drivers/tests/`) scan production tokens without
expanding macros or evaluating expressions. Check ARCH-6 against the branches the built-in CLIs
actually take. A shared method name alone proves nothing. Retire a `SHARED` exception when its
field or method disappears or three shipping CLIs use it.

## Interface

Production callers use the kernel interface. Keep catalog installation in
the Shell and expose test helpers only to tests and builds with test support.

### A CLI's driver

Each driver implements five kernel traits. Only `Launch::prepare` and `Session::history` lack defaults.

| Trait | Operations | Why the driver supplies them |
| --- | --- | --- |
| `Program` (`framework/crates/kernel/src/interface/mod.rs`) | `command` | An installer may put the program in a folder that is not on `PATH`; a wrapper can specify how to run the installed executable directly. |
| `Launch` (`framework/crates/kernel/src/interface/launch.rs`) | `prepare` | The program defines its server format, which existing entries conflict and how it reports its session. Merging arguments and settings must preserve the person's own options, and an effort can be kept to one run only by overriding settings. |
| | `setting` | A configuration override can select the model or reasoning effort or set a key that Facade Framework manages. The driver returns the key even when it cannot read the selected value. It can also explain why a managed run cannot use an option. |
| | `on_start`, `on_end` | Some CLIs read MCP server, hook or agent definitions only from their own configuration files and those in the project. The driver identifies the files each run may read. It removes its unchanged entry only when no other run of the same CLI may read that file. |
| | `start_keys` | A CLI may need keys before its first message, such as a command that starts its tool servers. The driver returns a `StartKeys` plan that says what to press and what to wait for. The default returns none. |
| `Tools` (`framework/crates/kernel/src/interface/tools.rs`) | `on_hook` | A CLI can report its session through a custom event. The same hook may also run for a subagent's session, a background job or another run. A tool approval must use the CLI's reply format. |
| | `relay_owner` | A CLI can start a relay through helper processes and identify the relay's session in the call metadata or the relay's environment. By default, a relay without a run credential does not belong to the run. |
| `Session` (`framework/crates/kernel/src/interface/session.rs`) | `history`, `read_reported` | Each CLI chooses where and how to store sessions. A reported transcript path can identify a saved session directly. |
| | `canonical_id` | A CLI can use session IDs other than UUIDs. |
| `Reading` (`framework/crates/kernel/src/interface/reading.rs`) | `on_report` | The driver interprets the report using the screen as it appeared when the report arrived, before any later output. The actor uses that interpretation to check whether the message was delivered. |
| | `state` | Some CLIs use distinctive screen layouts or wording to show their state. Only the Muse Code driver uses `written(row)` in `state` to check whether the CLI redrew the prompt and both borders of the idle input box in a single frame that began after the question report (MSG-30, MSG-48). |
| | `before_typing` | A CLI may report Idle before it can accept a message, or it may need input from its terminal first. Before each message, the kernel asks the driver whether typing can begin. Based on the current frame alone, the driver allows typing, reports that the CLI is still starting (MSG-28) or specifies the bytes the CLI needs first (MSG-33). Only Qwen Code's driver requests bytes. |
| | `shown_wait` | Use `shown_wait` when recognizing a notice depends on its position relative to the input box or when the driver cannot classify a menu as a sign-in, an approval request or a question. The `menus` rules cannot express either case. |
| | `window_title` | A CLI may omit its status glyph from the window title when the terminal accepts its status reports. The driver can return a complete title with the current status glyph or return `None` to keep the CLI's title. |

## How it works

Keep names and display order unique (SET-6). A driver without a settings template is for tests
only. Reject unknown fields and mismatched file and CLI names. A malformed rule must leave the
other CLIs usable (SET-9).

Keep late options before the person’s `--`. If a tool option would swallow their arguments, move
the whole group after the late options. Add startup options last, still before `--` (START-7, START-8).
Check START-21 for wrappers, START-23 for hooks and START-64 and LIFE-48 for session selection.

## Change guide

- Follow [Adding a CLI](../drivers/README.md#what-to-put-in-the-pull-request). For screen readings, see
  [terminal input](kernel-agent.md#terminal-input) and [recordings](../quality/testing.md#recordings).
- Use the [driver checks](../drivers/README.md#4-run-the-checks-and-submit-the-pr). Obtain approval
  before any live run (ENG-24).
- Update `../spec/lifecycle.md` for a launch contract and `../spec/messaging.md` for a delivery rule.
  Change this page when responsibilities or driver interfaces change. Keep a CLI-specific behavior on
  its own [driver page](../drivers/).

## Removing a CLI

Removing a CLI is the owner's decision. Record it in the [change register](../changes/README.md).

1. If the driver adds shared entries to project files, decide
   with the owner what happens to the entries left in people's projects. The driver does the cleanup (START-39), so no
   build without it removes them. Name the file in the release notes, or keep the driver for one more release.
2. Delete `framework/crates/drivers/src/<cli>/`. The build registers CLIs by folder, so there is no list to edit.
3. Run the boundary tests (`framework/crates/drivers/tests/boundary.rs`). They name each rule field and each
   question to the drivers that fewer than three CLIs still use. Move what it is for into the drivers that remain
   (ARCH-6). Then run `ci/check_islands.py`. It names the entries of `framework/islands.json` that only this CLI's
   driver used. Obtain the owner's approval before deleting them (REL-27).
4. Search `framework/tests/`, `framework/crates/` and `ci/cases.json` for the CLI's ID and display name. Remove the
   scenarios and stand-ins that exist only for it, and give shared tests another CLI. Update the expected MCP responses,
   because the tool definitions list the built-in CLIs.
5. Remove it from Facade Extension: its icons, its entry in the settings schema and the texts in `extension/l10n/`.
6. Update the documents. Delete the CLI's page. Remove the CLI from the `type` values in
   [settings](../spec/interfaces/settings.md), from the rules that name several CLIs and from the compatibility lists in
   the README and its translations. The root README changes only with the owner's approval. Keep the ID of each rule
   that covered only this CLI, mark it "Retired" and never reuse it. Because the CLI's page goes, list those IDs in
   [startup](../spec/lifecycle.md#start-a-cli-and-release-its-first-prompt) or [security](../spec/security.md), by prefix.
7. Check what people who used the CLI see. An entry in `facade.json` keyed by its ID and without a valid `type` shows as
   unavailable, as `agent` does since Cursor was removed (SET-18). An entry whose `type` is `custom` keeps working.
   Ended agents of the CLI leave the resume list (LIFE-23).
8. Run the [workspace and per-commit checks](../quality/testing.md#commands). Verify that the CLI is
   absent from the shipping catalog and the settings template for a fresh home. Check that existing
   settings are intact and that the remaining drivers still pass their startup and delivery replays.
