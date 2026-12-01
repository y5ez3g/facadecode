# Startup

## Guide

Startup covers everything between a request to start or resume an agent and the agent being ready
for work. That includes how the daemon decides the origin, the unattended mode and YOLO; what it
adds to each CLI's command line, environment and files; how the CLI gets Facade Framework's MCP
server and proves the agent's identity; how readiness is judged in the first 30 seconds; how a
resume finds a CLI's sessions; and what is cleaned up when a run ends. Every fact names its code as a
file path from the repository root plus its function, test or rule key, without line numbers. The
Reference holds the same rules in EARS form with their implementation, covering test and status.

```mermaid
flowchart TD
  A["Request: facade start, start -d, resume, resume -d, MCP start_agent, Facade Extension"] --> B["Daemon decides origin, unattended, YOLO (destination facade.json)"]
  B --> C["Preparation: clean environment, run folder, new run credential"]
  C --> D{"Built-in rule?"}
  D -- "custom program" --> K["Keeper starts the program as given"]
  D -- "yes" --> E["Compose: rule arguments, YOLO, tools, merged settings, session report, person's words, unattended additions"]
  E --> F["Write run-private files; Kiro profile or Devin-on-Windows entry in the project"]
  F --> K
  K --> G["CLI starts facade-mcp with --run-credential"]
  G --> H{"Relay identity"}
  H -- "credential verifies" --> I["Managed connection: instructions and tools"]
  H -- "process and session evidence" --> I
  H -- "neither" --> J["Guest"]
  K --> R["Readiness: 30-second bound, questions, tools, Antigravity /mcp, trust answer"]
  R --> P["start_agent prompt is typed"]
  K --> X["Run ends: workspace file, private plugin and shared entry released"]
```

### Rules

1. **START-1** Every run starts from the requester's environment without an enclosing agent's identity, session or terminal variables, and gets `TERM`, `COLORTERM`, `PWD`, `FACADE_HOME` and `FACADE_AGENT`.
2. **START-2** A run of a built-in CLI gets a new private run folder, `<Facade home>/framework/runs/<agent>/<16 hex>`, for its files.
3. **START-3** Each run gets a fresh credential that only its relay carries, as `--run-credential <token>`; the relay entry names no agent.
4. **START-4** A relay whose credential verifies is the run's own connection; one without a credential counts only when its process ancestry and session evidence match; anything else is a Guest.
5. **START-5** The managed instructions come from the MCP server, except for Antigravity, Muse Code and Pi, which get them from a hook or extension.
6. **START-6** No skill file is installed; the old skill path is only removed where found.
7. **START-7** A start's command line has a fixed order: program, rule arguments, YOLO's options, tools, merged settings, session report, the person's words; unattended additions end the person's options.
8. **START-8** A resume puts the CLI's resume arguments right after the program and is otherwise composed like a start.
9. **START-9** MCP `start_agent` is an unattended agent start; `facade start -d` and `facade resume -d` are unattended person starts; foreground Shell and Facade Extension starts are attended.
10. **START-10** Updater controls (variables, arguments, settings) are added only to unattended launches, in either YOLO mode.
11. **START-11** With YOLO on, each launch gets the CLI's work options; with YOLO off, nothing is added except Oh My Pi's `--approval-mode always-ask`.
12. **START-12** Startup controls (folder trust, warning suppression) are added only when YOLO is on and the launch is unattended.
13. **START-13** Facade Framework answers a CLI's on-screen trust question only for an unattended start or `resume -d` with YOLO on, and never after a daemon recovery.
14. **START-14** YOLO comes only from the destination machine's `facade.json` (default on), read at every start and resume.
15. **START-15** An agent whose run has YOLO off reaches only its creation tree; people and YOLO-on agents reach every agent.
16. **START-16** Every built-in CLI reports its session into the run's `session` file; a session the CLI has not saved yet does not count.
17. **START-17** The session hook writes only into its own agent's run folder, skips Claude Code background jobs and ignores Muse Code sessions other than the run's.
18. **START-18** When the tools cannot be given (a `facade` server of the person's own, an unreadable configuration, no `facade-mcp`), the agent still starts and the reason is recorded.
19. **START-19** Every run records visible launch notes describing what the rule changed.
20. **START-20** Facade's tools are pre-approved for nine CLIs, approved through a hook for Muse Code, and not approved for Cursor and Pi.
21. **START-21** A known wrapper on `PATH` (npm shims; on Windows Pi's and Muse Code's `.cmd`) is replaced by what it runs.
22. **START-22** On Windows a `.cmd` or `.bat` program runs through `cmd.exe` and an argument cmd.exe would read refuses the start; `.ps1` is refused.
23. **START-23** Hook commands are written in the form each CLI's shell passes intact: POSIX, cmd.exe or encoded PowerShell.
24. **START-24** A custom program runs as given with only the environment of START-1; it takes no model, effort, prompt or resume.
25. **START-25** Claude Code gets a run MCP file, `--allowedTools mcp__facade` and one inline `--settings`; a `--settings` that is not a JSON object gets nothing added.
26. **START-26** Codex gets its server as `-c` overrides with tools approved, a 10-second startup grace and a trusted `SessionStart` hook.
27. **START-27** Antigravity reads the run's plugin from a private workspace root in the run folder and its credential from `FACADE_RUN_TOKEN`; nothing is written in the workspace.
28. **START-28** Antigravity's run settings merge the person's settings with Facade's permission and title command, or are dropped whole when something cannot be carried.
29. **START-29** Muse Code gets an optional server by `-c` and its hooks in one `-c hooks=`; a `facade` entry of this installation in its settings is reused, one of another installation is guarded.
30. **START-30** A Muse Code effort is applied for one run as temporary overrides, or the start is refused.
31. **START-31** OpenCode gets the server and its allow rule in `OPENCODE_CONFIG_CONTENT` and its session plugin in `OPENCODE_CLI_CONFIG_CONTENT`.
32. **START-32** Pi gets a run extension that registers the server and adds the instructions, and another that reports the session.
33. **START-33** Oh My Pi gets a run plugin, a settings overlay with Facade's tools allowed and in-process MCP, and an extension that reports session and turn state.
34. **START-34** Copilot gets `--allow-tool=facade`, an additional MCP file that keeps the tools loaded, and a run plugin with its session hook.
35. **START-35** Cursor gets a run plugin with the server, an always-applied instructions rule and a session hook.
36. **START-36** Kiro gets a profile projected into the project's `.kiro/agents`, with the credential only in a private launcher; a profile the person selects means no Facade tools.
37. **START-37** Qoder gets a run MCP file with the server trusted and run settings with `SessionStart` and `UserPromptSubmit` hooks.
38. **START-38** On macOS and Linux, Devin gets a private configuration root in the run folder and `--config`.
39. **START-39** On Windows, Devin's runs in a folder share one `facade` entry in `.devin/mcp_config.local.json` that holds no identity; a file Facade cannot write back whole, or a `facade` server of the person's own, means no Facade tools, and the person's file gets back its earlier content after the last run.
40. **START-40** An agent that starts another through `start_agent` becomes its creator; a person's start has no creator.
41. **START-41** `start_agent` starts the CLI from the starter's own process environment, without its identity and wiring, in the starter's folder by default.
42. **START-42** Only `start_agent` carries a first prompt; it waits for the tools to settle and is then typed before any other message.
43. **START-43** A creator gets a 🔔 notice when its child has waited for input of a known kind or been in Error for 30 seconds, and when the child ends unless the creator stopped it.
44. **START-44** A CLI that shows nothing its rule recognizes within 30 seconds of its start becomes Error (`NotReady`) and keeps running.
45. **START-45** A recognized question during startup shows as Waiting for you and pauses the 30-second bound until it is answered.
46. **START-46** Tools that were given must connect within 30 seconds and stay connected, or the agent shows Error (`ToolsUnavailable`).
47. **START-47** For Antigravity, Facade Framework opens `/mcp`, waits for the run's server to show ready and closes the panel before the first turn.
48. **START-48** `facade resume` lists ended agents from any folder and unheld saved sessions of the current folder; other machines add ended agents only.
49. **START-49** A resume reference names an agent first, then a session ID in the current folder; ambiguous or unknown references are refused.
50. **START-50** A resumed agent keeps its ID, name and record; a running agent, a missing session or folder, or a session in use is refused.
51. **START-51** Copilot and Cursor resume only a session saved in the CLI's history.
52. **START-52** A saved session that no agent holds resumes as a new agent with person origin.
53. **START-53** A resume reuses the folder, words, model and effort, but takes YOLO, the CLI entry and the environment from now.
54. **START-54** Agents cannot resume.
55. **START-55** When a run ends, the workspace file it owns, its private Antigravity plugin and its plugin and shared-entry claims are released.
56. **START-56** The run folder lives while the agent is listed and goes on resume, removal, 30-day expiry, recovery of an unrecorded run, or a failed start.
57. **START-57** A start from inside a run first undoes that run's wiring and launch settings in the inherited environment.
58. **START-58** A start or a resume onto another machine installs Facade Framework there where it is missing, or upgrades it where it is older, but only over a direct connection; a machine reached through another only wakes (route rules are in `network.md`).

### Per-CLI tables

What each CLI gets. Details and code locations follow in the next three tables.

| CLI | MCP server delivery | Identity | Skill and instructions | Tool permissions | YOLO on / off | Project files written | Windows differences |
| --- | --- | --- | --- | --- | --- | --- | --- |
| claude | `--mcp-config <run>/mcp.json` | `--run-credential` in the server's args | MCP server | `--allowedTools mcp__facade` | On: bypass and sandbox off; unattended also skips the bypass warning and answers folder trust. Off: nothing | None | Hook stays POSIX (Git Bash); `.claude.json` key also checked with `/` |
| codex | `-c mcp_servers.facade.*` | `--run-credential` in the server's args | MCP server | `default_tools_approval_mode = "approve"` | On: bypass; unattended also trusts the folder and sets migration notices. Off: nothing | None | Hook encoded PowerShell; trust key lowercased; trust path `C:\<session-flags>` |
| agy | Plugin in `<run>/agy-plugin` via `--add-dir` | `FACADE_RUN_TOKEN`, turned into `--run-credential` by the plugin launcher | PreInvocation hook prints `<run>/instructions.md` | `mcp(facade_facade/*)` allowed in run settings | On: `accept-edits` and bypass, terminal sandbox off; unattended also trusts the workspace. Off: nothing | None | Launcher encoded PowerShell; hooks in cmd.exe form; quoted title command drops run settings |
| muse | `-c mcpServers.facade=` or the person's own entry for this installation | `--run-credential`; else process and `MUSE_SESSION_ID` evidence | SessionStart hook prints `<run>/instructions.md` | PermissionRequest hook approves Facade's tools | On: approval and sandbox off; unattended also trusts the workspace. Off: nothing | None | `.cmd` wrapper replaced or run by cmd.exe; effort refused where cmd.exe cannot carry it |
| opencode | `OPENCODE_CONFIG_CONTENT` | `--run-credential` in the server's command | MCP server | `facade_*` allowed after the person's rules | On: `--auto`. Off: nothing. No startup controls | None | None found |
| pi | Run extension `facade-pi.mjs` | `--run-credential` in the registered server | System prompt section from the extension | None | On: `--approve` only when unattended. Off: nothing | None | `pi.cmd` replaced by Node and `pi-launcher.js` |
| omp | `--plugin-dir <run>/omp-facade` | `--run-credential` in the plugin's server | MCP server | `tools.approval` allow per Facade tool | On: `--approval-mode yolo`. Off: `--approval-mode always-ask` | None | None found |
| copilot | `--additional-mcp-config=@<run>/copilot-mcp.json` | `--run-credential` in the server's args | MCP server | `--allow-tool=facade` | On: `--allow-all`; unattended also answers folder trust. Off: nothing | None | Hook has bash and PowerShell forms |
| agent (Cursor) | `--plugin-dir <run>/cursor-plugin` | `--run-credential` in the plugin's server | Plugin rule `facade.mdc` and MCP server | None | On: `--force --sandbox disabled`; unattended also `--trust`. Off: nothing | None | Hook encoded PowerShell |
| kiro-cli | Profile in the workspace, `--agent <name>` | Credential only in a private launcher script | Profile `prompt` and MCP server | Profile rule allows `<profile>/*` | On: `--trust-all-tools`; unattended also `--trust-workspace` and answers the warning. Off: nothing | `.kiro/agents/facade-<hash>-<run>.json` | Launcher is a PowerShell script |
| qoder | `--mcp-config <run>/mcp.json` | `--run-credential` in the server's args | MCP server | Server `trust: true` | On: `bypass_permissions`; unattended also `trustDirectories`. Off: nothing | None | None found |
| devin | Private config root via `XDG_CONFIG_HOME` and `--config` | `--run-credential` in the server's args | MCP server | `mcp__facade__*` allowed | On: `dangerous`; unattended also skips workspace trust. Off: nothing | Windows only: `.devin/mcp_config.local.json` | Shared project entry; credential in `FACADE_RUN_TOKEN` |
| custom program | None | `FACADE_AGENT`, `FACADE_HOME` in the environment only | None | None | No effect | None | `.cmd`/`.bat` through cmd.exe |

Arguments, variables and run-private files (`<run>` is the run folder):

| CLI | Always | Tools and session | Variables | Run-private files | Code |
| --- | --- | --- | --- | --- | --- |
| claude | none | `--mcp-config <run>/mcp.json --allowedTools mcp__facade`; inline `--settings` with `SessionStart` hook, `disabledMcpjsonServers: ["facade"]`, YOLO settings | none | `mcp.json` | `framework/crates/rules/src/wiring/run_tools.rs` `claude_run()`, `framework/crates/rules/src/wiring/session_report.rs` `claude_settings()`, `framework/crates/rules/src/wiring/conflicts.rs` `claude_servers()` |
| codex | `--no-daemon` | `-c mcp_servers.facade.{command,args,env,startup_timeout_sec=30,tool_timeout_sec=3660,default_tools_approval_mode}`, `-c mcp_optional_startup_grace_ms=10000`, `-c hooks={…}` | none | none | `framework/rules/codex.json` `launch.args`, `framework/crates/rules/src/wiring/run_tools.rs` `codex_run()`, `framework/crates/rules/src/wiring/servers.rs` `codex_entry()`, `framework/crates/rules/src/wiring/session_report.rs` `codex_hooks()` |
| agy | none | `--add-dir <run>/agy-plugin`, `--settings <run>/settings.json` (permission rules and title command) | `FACADE_RUN_TOKEN` | `agy-plugin/.agents/plugins/facade/{plugin.json,mcp_config.json,hooks.json}` (or `facaderun` plus a discovery filter), `settings.json`, `instructions.md` | `framework/crates/rules/src/wiring/plugin.rs` `isolate_agy_plugin()`, `framework/crates/rules/src/wiring/plugin.rs` `plugin_files()`, `framework/crates/rules/src/wiring/run_tools.rs` `agy_managed()`, `framework/crates/rules/src/wiring/settings.rs` `agy_settings()` |
| muse | none | `-c mcpServers.facade={…,"mode":"optional"}`; `-c hooks=` with SessionStart (instructions, session) and PermissionRequest (approve), plus PreToolUse when renamed | none | `instructions.md` | `framework/crates/rules/src/wiring/muse.rs` `tools()`, `framework/crates/rules/src/wiring/muse.rs` `run()`, `framework/crates/rules/src/wiring/mod.rs` `report_session()` |
| opencode | `--standalone` | server and `permission["facade_*"]="allow"` in `OPENCODE_CONFIG_CONTENT`; session plugin and `tabs.enabled=false` in `OPENCODE_CLI_CONFIG_CONTENT` | the two above, `FACADE_LAUNCH_ENV` | `facade-session/{package.json,tui.mjs}`, `wiring-input.json` | `framework/rules/opencode.json` `launch`, `framework/crates/rules/src/wiring/run_tools.rs` `opencode_run()`, `framework/crates/rules/src/wiring/session_report.rs` `opencode_plugin()`, `framework/crates/daemon/src/runs/preparation/environment.rs` `apply()` |
| pi | none | `-e <run>/facade-pi.mjs` (server with `exposure: "deferred"`, prompt section), `-e <run>/facade-session.mjs` | none | `facade-pi.mjs`, `facade-session.mjs` | `framework/crates/rules/src/wiring/run_tools.rs` `pi_run()`, `framework/crates/rules/src/wiring/servers.rs` `pi_entry()`, `framework/crates/rules/src/wiring/session_report.rs` `pi_extension()` |
| omp | `--allow-home` | `--plugin-dir <run>/omp-facade`, `--config <run>/omp-settings.yaml` after the person's, `--extension <run>/facade-omp.mjs` | none | `omp-facade/.claude-plugin/plugin.json`, `omp-facade/.mcp.json`, `omp-settings.yaml`, `facade-omp.mjs` | `framework/rules/omp.json` `launch.args`, `framework/crates/rules/src/wiring/omp.rs` `tools()`, `framework/crates/rules/src/wiring/omp.rs` `settings()`, `framework/crates/rules/src/wiring/omp.rs` `hook()` |
| copilot | none | `--allow-tool=facade`, `--plugin-dir=<run>/copilot-session`, `--additional-mcp-config=@<run>/copilot-mcp.json` last | none | `copilot-mcp.json` (`tools: ["*"]`, `deferTools: "never"`), `copilot-session/.plugin/plugin.json`, `copilot-session/hooks/hooks.json` | `framework/crates/rules/src/wiring/copilot.rs` `tools()`, `framework/crates/rules/src/wiring/copilot.rs` `report()`, `framework/crates/rules/src/wiring/copilot.rs` `settings()` |
| agent (Cursor) | none | `--plugin-dir <run>/cursor-plugin` | none | `cursor-plugin/{.cursor-plugin/plugin.json,.mcp.json,rules/facade.mdc,hooks/hooks.json}` | `framework/crates/rules/src/wiring/cursor.rs` `tools()`, `framework/crates/rules/src/wiring/cursor.rs` `report()` |
| kiro-cli | `chat --v3` | `--agent facade-<16 hex>` (hash of the agent's folder) | none | `kiro-relay.sh` or `kiro-relay.ps1`, `workspace-file.json` | `framework/rules/kiro-cli.json` `launch`, `framework/crates/rules/src/wiring/kiro.rs` `tools()`, `framework/crates/rules/src/wiring/kiro.rs` `profile()`, `framework/crates/rules/src/wiring/kiro.rs` `agent_name()`, `framework/crates/rules/src/wiring/kiro.rs` `launcher()` |
| qoder | none | `--mcp-config <run>/mcp.json`, `--settings <run>/settings.json` (person's settings plus hooks) | none | `mcp.json` (`trust: true`), `settings.json` | `framework/crates/rules/src/wiring/qoder.rs` `tools()`, `framework/crates/rules/src/wiring/qoder.rs` `hook()` |
| devin | `--process-model in-process` | `--config <run>/devin-config/devin/config.json` (permission, `SessionStart` hook) | macOS/Linux: `XDG_CONFIG_HOME=<run>/devin-config`, `FACADE_DEVIN_ORIGINAL_CONFIG_HOME`; Windows: `FACADE_RUN_TOKEN` | `devin-config/devin/{config.json,mcp_config.json}` and links to the person's other entries (macOS/Linux) | `framework/rules/devin.json` `launch.args`, `framework/crates/rules/src/wiring/devin.rs` `tools_on()`, `framework/crates/rules/src/wiring/devin.rs` `settings()` |

Every built-in run also gets `session` and `launch-notes.json` in its run folder
(`framework/crates/daemon/src/runs/preparation/mod.rs` `compose()`).

YOLO and unattended additions:

| CLI | YOLO on, every launch | YOLO off | Unattended and YOLO on (startup) | Unattended, either mode (updater) | Code |
| --- | --- | --- | --- | --- | --- |
| claude | `--dangerously-skip-permissions`, `sandbox.enabled=false` | none | `skipDangerousModePermissionPrompt=true`; trust question answered with `Down`, `Enter` | `DISABLE_AUTOUPDATER=1` | `framework/rules/claude.json` `launch.agent_env`, `framework/rules/claude.json` `yolo` |
| codex | `--dangerously-bypass-approvals-and-sandbox` | none | `-c projects={<folder> = {trust_level = "trusted"}}`, `-c notice.model_migrations={…}` | `-c check_for_update_on_startup=false` | `framework/rules/codex.json` `launch.unattended_args`, `framework/rules/codex.json` `yolo` |
| agy | `--mode accept-edits --dangerously-skip-permissions`, `enableTerminalSandbox=false` | none | `trustedWorkspaces: [<folder>]` | `AGY_CLI_DISABLE_AUTO_UPDATE=true` | `framework/rules/agy.json` `launch.agent_env`, `framework/rules/agy.json` `yolo` |
| muse | `--disable-approval --disable-sandbox` | none | `--trust-workspace` | `MUSE_NO_AUTO_UPDATE=1`, `MUSE_LAUNCHER_INSTALL=0` | `framework/rules/muse.json` `launch.agent_env`, `framework/rules/muse.json` `yolo` |
| opencode | `--auto` | none | none | `OPENCODE_DISABLE_AUTOUPDATE=1` | `framework/rules/opencode.json` `launch`, `framework/rules/opencode.json` `yolo.work` |
| pi | none | none | `--approve` | `PI_SKIP_VERSION_CHECK=1` | `framework/rules/pi.json` `launch.agent_env`, `framework/rules/pi.json` `yolo.startup` |
| omp | `--approval-mode yolo` | `--approval-mode always-ask` | none | `startup.checkUpdate=false`, `update.auto=false`, `marketplace.autoUpdate="off"` | `framework/rules/omp.json` `yolo`, `framework/crates/rules/src/wiring/omp.rs` `settings()` |
| copilot | `--allow-all` | none | trust question answered with `Enter` on "1. Yes" | `COPILOT_AUTO_UPDATE=false` | `framework/rules/copilot.json` `launch.agent_env`, `framework/rules/copilot.json` `yolo` |
| agent (Cursor) | `--force --sandbox disabled` | none | `--trust` | `--disable-auto-update` | `framework/rules/agent.json` `launch.unattended_args`, `framework/rules/agent.json` `yolo` |
| kiro-cli | `--trust-all-tools` | none | `--trust-workspace`; trust-all-tools warning answered with `Down`, `Enter` | `KIRO_NO_AUTO_UPDATE=1` | `framework/rules/kiro-cli.json` `launch`, `framework/rules/kiro-cli.json` `yolo` |
| qoder | `--permission-mode bypass_permissions` | none | `permissions.trustDirectories: [<folder>]` | `general.enableAutoUpdate=false` | `framework/rules/qoder.json` `yolo`, `framework/crates/rules/src/wiring/qoder.rs` `hook()` |
| devin | `--permission-mode dangerous` | none | `--respect-workspace-trust=false` | `auto_update=false` | `framework/rules/devin.json` `yolo`, `framework/crates/rules/src/wiring/devin.rs` `settings()` |

Windows differences:

| Where | Difference | Code |
| --- | --- | --- |
| Program start | `.exe`/`.com` start directly; `.cmd`/`.bat` run through `cmd.exe /d /s /c` and an argument holding a character cmd.exe would read refuses the start; `.ps1` is refused | `framework/crates/base/src/platform/programs/windows.rs` `quoted_command()` |
| Pi, Muse Code | The installer's `.cmd` is replaced by Node and `pi-launcher.js`, or by `muse-bin-<version>.exe`, when it matches exactly | `framework/crates/rules/src/wrappers.rs` `direct_command()`, `framework/crates/rules/src/wrappers.rs` `muse_command()` |
| Muse Code effort | An effort that cmd.exe cannot carry refuses the start: "This launch cannot set Muse's effort for one run" | `framework/crates/daemon/src/runs/preparation/mod.rs` `compose()` |
| Hooks | POSIX for Claude Code (Git Bash), cmd.exe form for Antigravity's hooks, encoded PowerShell for every other hook and Antigravity's title command | `framework/crates/rules/src/formats.rs` `facade_hook()` |
| Codex | Hook trust path `C:\<session-flags>\config.toml` whatever the drive; trusted folder key lowercased | `framework/crates/rules/src/wiring/session_report.rs` `codex_hooks()`, `framework/crates/rules/src/formats.rs` `toml_folder()` |
| Antigravity | Plugin launcher is encoded PowerShell; a person's title command with `"`, CR or LF drops the whole run settings file | `framework/crates/rules/src/wiring/servers.rs` `windows_launcher()`, `framework/crates/rules/src/wiring/settings.rs` `agy_settings()` |
| Kiro | The relay launcher is `kiro-relay.ps1` run through encoded PowerShell | `framework/crates/rules/src/wiring/kiro.rs` `launcher()` |
| Devin | Shared `facade` entry in `.devin/mcp_config.local.json`, a launcher that needs `FACADE_RUN_TOKEN`; a file that is not plain JSON or names the person's own `facade` server leaves the run without tools | `framework/crates/rules/src/wiring/devin.rs` `tools_on()`, `framework/crates/rules/src/wiring/devin.rs` `ProjectEntry::add()`, `framework/crates/rules/src/wiring/servers.rs` `windows_launcher()` |
| Claude Code | `.claude.json` project keys are also checked with `/` | `framework/crates/rules/src/wiring/conflicts.rs` `claude_servers()` |
| Variables, folders | Variable names compare without case; folders compare lowercased with `\` | `framework/crates/daemon/src/runs/preparation/environment.rs` `remove()`, `framework/crates/base/src/platform/files/windows.rs` `folder_key()` |
| Facade Extension | Reads the `windows` terminal settings; variable names without case | `extension/src/host/terminals.ts` `settingsPlatform()`, `extension/src/base/terminalEnvironment.ts` `caseless()` |

### Start modes

| Mode | Origin | Unattended | Terminal | Environment the CLI starts from |
| --- | --- | --- | --- | --- |
| `facade start <cli> [args]` | Person | No | Attached; needs a TTY | The shell's, with an enclosing run's wiring undone, plus the entry's `env` |
| `facade start -d` | Person | Yes | Not attached | Same |
| MCP `start_agent` | Agent | Yes | Not attached | The starter's CLI process environment without `FACADE_AGENT` and its wiring |
| `facade resume <ref>` | Person | No | Attached | The shell's environment and `PWD`, plus the current entry's `env` |
| `facade resume -d <ref>` | Person | Yes | Not attached | Same |
| Facade Extension | Person | No | An editor terminal tab attached to the daemon's screen | The extension host's terminal environment, `TERM_PROGRAM=vscode`, `FACADE_HOME`, `CLAUDE_CODE_IDE_SKIP_AUTO_INSTALL=1` |

Sources: `framework/crates/daemon/src/service.rs` `start_request()`,
`framework/crates/daemon/src/service.rs` `shell_unattended()`,
`framework/crates/base/src/start.rs` `carry_unattended()`,
`framework/crates/daemon/src/operations.rs` `resume()`,
`framework/crates/facade/src/main.rs` `require_console()`,
`framework/crates/daemon/src/command_line.rs` `launch_context()`,
`framework/crates/daemon/src/command_line.rs` `creator_environment()`,
`extension/src/host/framework/agents.ts` `startRecord()`, `extension/src/host/framework/connection.ts` `attempt()`,
`extension/src/host/framework/environment.ts` `startEnvironment()`.

### Where resume finds sessions

| CLI | Store | Eligible | Resume arguments |
| --- | --- | --- | --- |
| claude | `$CLAUDE_CONFIG_DIR` or `~/.claude`, `projects/<folder>/<uuid>.jsonl` (`framework/crates/rules/src/sessions/history/claude.rs` `project_name()`) | not a sidechain, team or daemon child, not continued elsewhere (`framework/crates/rules/src/sessions/history/claude.rs` `conversation()`) | `--resume <id>` (`framework/rules/claude.json` `session.resume`) |
| codex | `$CODEX_HOME` or `~/.codex`: `state_5.sqlite`, then unindexed rollouts (`framework/crates/rules/src/sessions/history/codex.rs` `read_threads()`) | not archived, not a subagent (`framework/crates/rules/src/sessions/history/codex.rs` `read_threads()`) | `resume <id>` (`framework/rules/codex.json` `session.resume`) |
| agy | `~/.gemini/antigravity-cli/conversation_summaries.db` (`framework/crates/rules/src/sessions/history.rs` `read_sessions()`) | root conversation of the folder's workspace (`framework/crates/rules/src/sessions/history/indexes.rs` `antigravity()`) | `--conversation <id>` (`framework/rules/agy.json` `session.resume`) |
| muse | `$XDG_DATA_HOME/muse` or `~/.local/share/muse`, `session-index.db` (`framework/crates/rules/src/sessions/history/indexes.rs` `muse()`) | root session with a prompt (`framework/crates/rules/src/sessions/history/muse.rs` `sessions()`) | `resume <id>` (`framework/rules/muse.json` `session.resume`) |
| opencode | `$OPENCODE_DB` or `<data>/opencode/opencode.db` (`framework/crates/rules/src/sessions/history.rs` `read_sessions()`) | no parent, not archived (`framework/crates/rules/src/sessions/history/indexes.rs` `opencode()`) | `--session <id>` (`framework/rules/opencode.json` `session.resume`) |
| pi | `--session-dir`, `PI_CODING_AGENT_SESSION_DIR`, `sessionDir`, default (`framework/crates/rules/src/sessions/history/pi.rs` `list()`) | header folder matches | `--session <id>` (`framework/rules/pi.json` `session.resume`) |
| omp | as Pi, plus profile and `PI_CONFIG_DIR` locations (`framework/crates/rules/src/sessions/history/omp.rs` `list()`) | header folder matches | `--session <id>` (`framework/rules/omp.json` `session.resume`) |
| copilot | `--config-dir`, `COPILOT_HOME`, `~/.copilot` (`framework/crates/rules/src/config_dirs.rs` `copilot_config_dir()`) | visible primary user message (`framework/crates/rules/src/sessions/history/copilot.rs` `user_message_log()`) | `--resume=<id>`, saved session required (`framework/rules/copilot.json` `session`) |
| agent (Cursor) | `CURSOR_CONFIG_DIR`, `$XDG_CONFIG_HOME/cursor`, `~/.cursor` (`framework/crates/rules/src/sessions/history/cursor.rs` `config_root()`) | has a conversation, not a subagent | `--resume <id>`, saved session required (`framework/rules/agent.json` `session`) |
| kiro-cli | `KIRO_HOME` or `~/.kiro` (`framework/crates/rules/src/sessions/kiro_settings.rs` `kiro_config_root()`) | no parent, non-empty messages (`framework/crates/rules/src/sessions/history/kiro.rs` `list()`) | `--resume-id <id>` (`framework/rules/kiro-cli.json` `session.resume`) |
| qoder | `--config-dir`, `QODER_CONFIG_DIR` or `~/.qoder` (`framework/crates/rules/src/sessions/history/qoder.rs` `config_dir()`) | has a resumable row (`framework/crates/rules/src/sessions/history/qoder.rs` `conversation()`) | `--resume <id>` (`framework/rules/qoder.json` `session.resume`) |
| devin | `DEVIN_SESSIONS_DIR`, `CHISEL_SESSION_DB` or `cli/sessions.db` (`framework/crates/rules/src/sessions/history/devin.rs` `list()`) | not hidden | `--resume <id>` (`framework/rules/devin.json` `session.resume`) |

All readers match the folder as written or as its real path, and title a session by the CLI's own
title, else the first prompt (`framework/crates/rules/src/sessions/history.rs` `Folder::matches()`,
`framework/crates/rules/src/sessions/history.rs` `title()`).

### Scenarios

- You run `facade start claude` with YOLO on. Facade Framework adds `--dangerously-skip-permissions` and the run's MCP file, but no startup controls (START-11, START-12). You see Claude's folder-trust question and answer it yourself (START-13).
- An agent calls `start_agent` for `codex` with YOLO on. The start is unattended: Facade Framework adds the trust override, the migration notices and `check_for_update_on_startup=false` (START-9, START-10, START-12). The new agent starts without a trust question and the starter becomes its creator (START-40).
- An agent starts Claude with YOLO off and Claude asks whether to trust the folder. That menu has no wait kind, so the agent shows plain Waiting for you and the creator gets no notice (START-43, START-45; question 21).
- You start `kiro-cli --agent mine`. Facade Framework does not project its profile, so the run has no Facade tools and no session report. You see a launch note saying Kiro uses the selected agent (START-36).
- You start Devin on Windows in a folder. Facade Framework adds a `facade` entry to `.devin/mcp_config.local.json` if missing, and after the last Devin run there ends the file gets back what it held before (START-39, START-55). A Devin session you start there yourself meanwhile sees a `facade` server that does not start; the launch notes say so.
- Codex is still at its sign-in menu 30 seconds after an agent started it. The agent shows Waiting for you (sign-in), the bound is paused, and the creator gets a 🔔 notice (START-43, START-45).
- You run `facade resume a7` for an ended agent. It keeps its ID and name, gets a new run folder and a new credential, and runs with today's YOLO setting and your shell's environment (START-50, START-53).
- An agent runs `facade start codex` in its own shell instead of calling `start_agent`. The start is recorded as from the command line: no creator, no notices, attended (START-40; question 13).

### Why it works this way

- **Per-run files, not the person's configuration.** Every CLI is given its server in a run file, a
  run override or an environment overlay, so the person's own files are never edited
  (`framework/crates/rules/src/wiring/mod.rs` module comment). The only project writes are where the CLI reads
  no other place: Kiro reads profiles from the workspace, and Devin on Windows takes its
  configuration folder from no variable (`framework/crates/rules/src/wiring/kiro.rs` module comment,
  `framework/crates/rules/src/wiring/devin.rs` module comment).
- **The credential is an argument.** The relay forwards its arguments and environment to the
  daemon, which verifies the credential; a project file can then hold no identity
  (`framework/crates/relay/src/main.rs` `main()`, `framework/crates/rules/src/wiring/plugin.rs` `plugin_files()`).
- **Antigravity needs its own workspace root.** It reads MCP servers only from plugins and its
  global configuration, and names a plugin's server `<plugin>_<server>`
  (`framework/crates/rules/src/wiring/plugin.rs` module comment).
- **Copilot's tools stay loaded.** When Copilot defers tools behind tool search, a later turn no
  longer lists tools an earlier turn loaded, and the model says it has no `send_message`
  (`framework/crates/rules/src/wiring/copilot.rs` `tools()`).
- **Muse Code's server is optional.** Muse Code fails a whole session over a required server that
  does not start (`framework/crates/rules/src/wiring/servers.rs` `muse_guest_entry()`).
- **Oh My Pi runs MCP in its own process and never idles it out**, so the run's relay stays alive,
  and it disables an imported Codex `facade` relay that has no credential and would join as a
  Guest (`framework/crates/rules/src/wiring/omp.rs` `settings()`).
- **Qoder reports the session twice.** It can fire `SessionStart` before a new folder is trusted,
  so the first submitted prompt reports it again (`framework/crates/rules/src/wiring/qoder.rs` `hook()`).
- **Trust and updates are left to a present person.** Startup controls and updater controls are
  for launches nobody watches (`framework/crates/rules/src/compose.rs` `LaunchPolicy`,
  `framework/crates/rules/src/compose.rs` `LaunchPolicy::startup_folder()`).

### Not done

- No skill file is installed and no file of the person's CLI configuration is written
  (`framework/crates/rules/src/wiring/mod.rs` `SKILL_FILE`).
- Update prompts are never answered; the 30-second bound never stops a CLI
  (`framework/crates/daemon/src/agent/state.rs` `read()`).
- A custom program gets no tools, instructions, session report, YOLO options, prompt or resume
  (`framework/crates/daemon/src/runs/preparation/mod.rs` `compose()`).
- `facade start` never types a prompt; words after the CLI name go to the CLI unchanged
  (`framework/crates/facade/src/help.rs` `START`).
- The original launch environment is not stored for resume (`framework/crates/daemon/src/store/mod.rs` `LaunchDetails`).
- Agents cannot resume (`framework/crates/daemon/src/resume.rs` `api_resume()`).
- No operation but `machine add`, a start onto a machine or a resume onto it installs Facade
  Framework on another machine (`framework/crates/daemon/src/machine_service.rs` `ensure_machine_route()`).

## Reference

### Rules

| ID | Rule (EARS, RFC 2119) | Implementation | Test | Status |
| --- | --- | --- | --- | --- |
| START-1 | WHEN the daemon prepares any run, THE daemon MUST drop inherited agent, session and terminal variables and MUST set `TERM=xterm-256color`, `COLORTERM=truecolor`, `PWD`, `FACADE_HOME` and `FACADE_AGENT`. | `framework/crates/daemon/src/runs/preparation/environment.rs` `build()` | `framework/crates/daemon/src/runs/preparation/environment.rs` `agent_environment_removes_session_state_and_preserves_user_settings` | implemented |
| START-2 | WHEN the daemon prepares a run of a built-in CLI, THE daemon MUST write its files into a new owner-only folder `<home>/framework/runs/<agent>/<16 hex>` before the CLI starts. | `framework/crates/daemon/src/runs/preparation/folder.rs` `RunFiles::new()`, `framework/crates/daemon/src/runs/preparation/folder.rs` `RunFiles::create()` | `framework/crates/daemon/src/runs/preparation/folder.rs` `a_run_s_folder_is_new_and_private_and_only_one_counts` | implemented |
| START-3 | WHEN the daemon prepares a run of a built-in CLI, THE daemon MUST create a new 64-hex credential, pass it to the relay as `--run-credential`, and give the relay entry only `FACADE_HOME`. | `framework/crates/daemon/src/runs/preparation/mod.rs` `compose()`, `framework/crates/daemon/src/runs/preparation/mod.rs` `new_credential()`, `framework/crates/rules/src/wiring/mod.rs` `wire_managed()` | `framework/crates/rules/src/compose/tools_tests.rs` `claude_gets_a_server_file_of_the_run_its_tools_allowed_and_no_project_facade_server` | implemented |
| START-4 | WHEN a relay connects, THE daemon MUST bind it to the run whose credential it carries; IF it carries none, THEN THE daemon MUST bind it only on matching process ancestry and session evidence, and otherwise MUST treat it as a Guest. | `framework/crates/daemon/src/relays.rs` `relay_run()`, `framework/crates/daemon/src/relays.rs` `native_relay_run()` | `framework/tests/tests/mcp.rs` `a_server_started_before_its_agent_is_listed_serves_the_installed_run`, `framework/tests/tests/mcp.rs` `a_native_relay_binds_only_to_the_cli_that_is_its_exact_parent` | implemented |
| START-5 | WHEN a managed relay initializes, THE daemon MUST return the run's instructions, unless the rule sets `managed_instructions_from_hook`, WHERE the run's hook or extension MUST give them. | `framework/crates/daemon/src/relays.rs` `relay()`, `framework/crates/facade/src/hooks.rs` `print_run_start()` | `framework/tests/tests/yolo.rs` `a_child_joins_its_creator_s_tree_and_the_person_s_start_heads_its_own`, `framework/tests/tests/mcp.rs` `the_instructions_hook_gives_the_run_s_own_session_its_agent_s_instructions` | implemented |
| START-6 | THE wiring MUST NOT install a skill file and MUST remove the old `skills/facade/SKILL.md` entry from inherited OpenCode configuration. | `framework/crates/rules/src/wiring/mod.rs` `SKILL_FILE`, `framework/crates/rules/src/wiring/run_tools.rs` `unwire()` | `framework/crates/rules/src/compose/tools_tests.rs` `opencode_keeps_the_person_s_instructions_and_unwires_the_old_skill` | implemented |
| START-7 | WHEN a start is composed, THE rules MUST order program, `launch.args`, YOLO's `work.args` or `off_args`, tool arguments, merged settings, session-report arguments and the person's words, and MUST place unattended additions at the end of the person's options before their `--`. | `framework/crates/rules/src/compose.rs` `start_managed_launch_command()`, `framework/crates/rules/src/compose.rs` `place_overrides()` | `framework/crates/rules/src/compose/session_tests.rs` `a_start_runs_the_program_the_rule_s_arguments_the_hook_then_the_person_s_words` | implemented |
| START-8 | WHEN a resume is composed, THE rules MUST put the rule's `session.resume` arguments right after the program. | `framework/crates/rules/src/compose.rs` `resume_managed_launch_command()`, `framework/crates/rules/src/lib.rs` `resume_args()` | `framework/crates/rules/src/compose/session_tests.rs` `a_resume_names_the_session_first_and_keeps_no_words_of_the_earlier_start` | implemented |
| START-9 | THE daemon MUST treat `start_agent` as an unattended Agent-origin launch, Shell `start -d` and `resume -d` as unattended Person-origin launches, and other Shell and Facade Extension launches as attended Person-origin launches. | `framework/crates/daemon/src/service.rs` `start_request()`, `framework/crates/daemon/src/service.rs` `shell_unattended()` | `framework/tests/tests/yolo/launch.rs` `detached_shell_starts_apply_unattended_policy_and_keep_their_source`, `framework/tests/tests/yolo/launch.rs` `attended_shell_starts_leave_trust_and_updates_to_the_person` | implemented |
| START-10 | WHILE a launch is unattended, THE rules MUST add `launch.agent_env`, `launch.unattended_args` and the CLI's updater settings in either YOLO mode; WHILE it is attended, THE rules MUST NOT add them. | `framework/crates/rules/src/compose.rs` `wire()`, `framework/crates/rules/src/compose.rs` `place_overrides()` | `framework/tests/tests/yolo/launch.rs` `mcp_starts_apply_updater_policy_in_both_yolo_modes_and_gate_startup`, `framework/crates/rules/src/compose/session_tests.rs` `cursor_and_qoder_resumes_use_their_run_update_settings` | implemented |
| START-11 | WHERE YOLO is on, THE rules MUST add the rule's `work` arguments, variables and settings to every launch; WHERE YOLO is off, THE rules MUST add only `off_args`. | `framework/crates/rules/src/compose.rs` `rule_args()`, `framework/crates/rules/src/compose.rs` `wire()` | `framework/crates/rules/src/compose/session_tests.rs` `person_yolo_adds_each_cli_s_work_arguments_and_settings` | implemented |
| START-12 | WHEN a launch is unattended and YOLO is on, THE rules MUST add the rule's `startup` arguments and settings; otherwise THE rules MUST NOT add them. | `framework/crates/rules/src/compose.rs` `LaunchPolicy::startup_folder()`, `framework/crates/rules/src/compose.rs` `place_overrides()` | `framework/tests/tests/yolo/launch.rs` `mcp_starts_apply_updater_policy_in_both_yolo_modes_and_gate_startup` | implemented |
| START-13 | WHEN a rule has `yolo.question` and an unattended start or `resume -d` has YOLO on, THE daemon MUST press the rule's keys once on the selected trusting answer; THE daemon MUST NOT answer on any other start or after a daemon recovery. | `framework/crates/daemon/src/agent/readiness.rs` `Readiness::begin()`, `framework/crates/daemon/src/operations.rs` `start_in()`, `framework/crates/daemon/src/operations.rs` `resume()`, `framework/crates/daemon/src/agent/mod.rs` `spawn()` | `framework/tests/tests/yolo.rs` `a_detached_shell_start_answers_claude_trust_with_yolo_on`, `framework/tests/tests/yolo.rs` `shell_and_ide_starts_leave_claude_trust_to_the_person_with_yolo_on`, `framework/crates/daemon/src/agent/tests.rs` `only_an_allowed_run_answers_and_only_the_trust_question_with_its_selection_on_yes` | implemented |
| START-14 | WHEN a start or resume is prepared, THE daemon MUST read YOLO from the destination machine's `facade.json`, default on. | `framework/crates/base/src/settings.rs` `Settings::yolo`, `framework/crates/daemon/src/operations.rs` `start_in()`, `framework/crates/daemon/src/operations.rs` `resume()` | `framework/tests/tests/yolo.rs` `each_launch_reads_yolo_from_the_settings_file_and_keeps_it_for_its_run`, `framework/tests/tests/yolo/launch.rs` `a_forwarded_mcp_start_keeps_agent_policy_and_uses_the_destination_yolo` | implemented |
| START-15 | WHERE an agent's run has YOLO off, THE daemon MUST limit its reach to its creation tree. | `framework/crates/daemon/src/records.rs` `Reach` | `framework/crates/daemon/src/records.rs` `yolo_off_reaches_the_creation_tree_and_yolo_on_and_the_person_reach_every_agent` | implemented |
| START-16 | WHEN a built-in CLI starts, THE daemon MUST give the run a `session` file and the CLI a hook, plugin or extension that writes it; IF the file names a path that does not exist yet, THEN it MUST read as no session. | `framework/crates/daemon/src/runs/preparation/mod.rs` `compose()`, `framework/crates/rules/src/wiring/session_report.rs` `install_hook()`, `framework/crates/rules/src/sessions.rs` `read_session_file()` | `framework/crates/rules/src/sessions.rs` `a_session_file_reads_as_its_session_none_missing_or_unreadable`, `framework/tests/tests/resume.rs` `a_session_counts_once_its_cli_saved_it` | implemented |
| START-17 | WHEN `facade hook session-start` runs, THE Shell MUST write only into its agent's single run folder, MUST skip Claude Code background jobs and MUST ignore Muse Code sessions other than `MUSE_SESSION_ID`. | `framework/crates/facade/src/hooks.rs` `session_folder()`, `framework/crates/facade/src/hooks.rs` `write_own_session()` | `framework/tests/tests/resume.rs` `a_hook_from_an_earlier_run_cannot_reach_the_resumed_run`, `framework/tests/tests/resume.rs` `a_session_a_subagent_of_muse_code_starts_is_not_the_run_s` | implemented |
| START-18 | IF the person's own `facade` server would take the run's place, the configuration cannot be read, or `facade-mcp` is missing, THEN THE daemon MUST start the CLI without Facade's tools and MUST record the reason in the launch notes and the log. | `framework/crates/rules/src/wiring/conflicts.rs` `persons_server()`, `framework/crates/rules/src/wiring/conflicts.rs` `codex_conflict()`, `framework/crates/daemon/src/runs/preparation/mod.rs` `compose()`, `framework/crates/daemon/src/runs/preparation/mod.rs` `with_tools()` | `framework/crates/rules/src/compose/tools_tests.rs` `a_facade_server_of_the_person_s_own_withholds_tools_only_where_it_conflicts`, `framework/crates/rules/src/compose/tools_tests.rs` `codex_withholds_the_tools_beside_a_facade_server_of_a_trusted_project` | implemented |
| START-19 | WHEN a run is prepared, THE daemon MUST write `launch-notes.json` describing what the rule changed. | `framework/crates/daemon/src/runs/preparation/mod.rs` `compose()`, `framework/crates/rules/src/compose/launch_notes.rs` `configuration()` | `framework/crates/rules/src/compose/tools_tests.rs` `every_builtin_describes_the_launch_it_composes`, `framework/crates/facade/src/tests/output.rs` `inspect_lists_launch_notes_separately_from_the_agent_state` | implemented |
| START-20 | THE wiring MUST pre-approve Facade's tools for Claude Code, Codex, Copilot, OpenCode, Qoder, Antigravity, Devin, Oh My Pi and Kiro, MUST approve them through a hook for Muse Code, and adds no approval for Cursor and Pi. | `framework/crates/rules/src/compose/launch_notes.rs` `configuration()`, `framework/crates/rules/src/wiring/muse.rs` `run()` | `framework/crates/rules/src/compose/tools_tests.rs` `every_builtin_describes_the_launch_it_composes` | implemented |
| START-21 | WHEN the program on the run's `PATH` is an npm shim or, on Windows, Pi's or Muse Code's exact installer `.cmd`, THE daemon MUST start what it runs. | `framework/crates/daemon/src/runs/preparation/mod.rs` `started_directly()`, `framework/crates/rules/src/wrappers.rs` `direct_command()` | `framework/crates/rules/src/wrappers.rs` `pi_s_wrapper_runs_its_launcher_with_the_node_it_chooses`, `framework/crates/rules/src/wrappers.rs` `muse_code_s_wrapper_starts_its_selected_native_program` | implemented |
| START-22 | WHERE the platform is Windows, THE keeper MUST run `.cmd` and `.bat` programs through `cmd.exe /d /s /c`, MUST refuse an argument cmd.exe would read, and MUST refuse `.ps1`. | `framework/crates/base/src/platform/programs/windows.rs` `quoted_command()` | none | implemented |
| START-23 | THE wiring MUST write hook commands in POSIX form on macOS and Linux and for Claude Code on Windows, in cmd.exe form for Antigravity's hooks on Windows, and as encoded PowerShell for every other Windows hook. | `framework/crates/rules/src/formats.rs` `facade_hook()` | `framework/tests/tests/resume.rs` `a_codex_session_start_hook_runs_in_powershell_and_the_session_resumes`, `framework/tests/tests/resume.rs` `antigravity_s_title_command_reports_the_session_through_cmd_s_standard_quoting` | implemented |
| START-24 | WHEN a `custom` entry starts, THE daemon MUST start its program and arguments as given with only the START-1 environment, and MUST refuse a model, an effort, a prompt and a resume. | `framework/crates/daemon/src/runs/preparation/mod.rs` `compose()`, `framework/crates/daemon/src/operations.rs` `check_local_start()`, `framework/crates/daemon/src/operations.rs` `resume()` | `framework/tests/tests/rules.rs` `a_rule_s_name_runs_its_cli_and_a_custom_program_runs_as_given`, `framework/tests/tests/resume.rs` `resume_refuses_a_running_agent_one_without_a_rule_and_one_without_a_session` | implemented |
| START-25 | WHEN Claude Code starts, THE wiring MUST add the run's `--mcp-config` after the person's, `--allowedTools mcp__facade` and one inline `--settings`; IF the person's `--settings` is not a JSON object, THEN it MUST add no `--settings`. | `framework/crates/rules/src/wiring/run_tools.rs` `claude_run()`, `framework/crates/rules/src/wiring/session_report.rs` `claude_settings()` | `framework/crates/rules/src/compose/tools_tests.rs` `claude_gets_a_server_file_of_the_run_its_tools_allowed_and_no_project_facade_server`, `framework/crates/rules/src/compose/session_tests.rs` `claude_settings_facade_cannot_read_start_unchanged_without_a_hook` | implemented |
| START-26 | WHEN Codex starts, THE wiring MUST give the server through `-c mcp_servers.facade.*` with approval mode `approve`, a 10-second startup grace and a trusted `SessionStart` hook in one `-c hooks=`. | `framework/crates/rules/src/wiring/run_tools.rs` `codex_run()`, `framework/crates/rules/src/wiring/session_report.rs` `codex_hooks()` | `framework/crates/rules/src/compose/tools_tests.rs` `codex_gets_overrides_with_its_tools_approved_and_a_longer_wait_for_the_server`, `framework/crates/rules/src/compose/session_tests.rs` `codex_trusts_its_session_start_hook_by_the_hash_at_its_group_s_place` | implemented |
| START-27 | WHEN Antigravity starts, THE daemon MUST put the run's plugin under `<run>/agy-plugin` named by `--add-dir`, MUST write nothing in the workspace, MUST name it `facaderun` where the project has a `facade` plugin, and MUST pass the credential in `FACADE_RUN_TOKEN`. | `framework/crates/rules/src/wiring/plugin.rs` `isolate_agy_plugin()`, `framework/crates/rules/src/wiring/run_tools.rs` `agy_managed()` | `framework/crates/rules/src/wiring/plugin.rs` `an_isolated_plugin_uses_its_own_root_without_touching_user_arguments`, `framework/crates/rules/src/compose/tools_tests.rs` `antigravity_gets_the_plugin_and_its_tools_allowed_beside_the_person_s_own_rules` | implemented |
| START-28 | WHEN Antigravity starts, THE wiring MUST merge the person's settings and permission rules with Facade's into `<run>/settings.json`; IF something of the person's cannot be read, or on Windows their title command holds `"`, CR or LF, THEN it MUST add no run settings. | `framework/crates/rules/src/wiring/settings.rs` `agy_settings()` | `framework/crates/rules/src/compose/tools_tests.rs` `antigravity_s_settings_reach_it_in_a_file_of_the_run_s_never_on_its_command_line`, `framework/crates/rules/src/compose/tools_tests.rs` `antigravity_reports_its_conversation_through_its_title_command_and_runs_the_person_s_own` | implemented |
| START-29 | WHEN Muse Code starts, THE wiring MUST give an optional server by `-c` and its hooks in one `-c hooks=`; WHERE its settings hold a `facade` entry of this installation, it MUST reuse that entry; WHERE the entry points elsewhere, it MUST register the run's server under another name and guard the other tools. | `framework/crates/rules/src/wiring/muse.rs` `tools()`, `framework/crates/rules/src/wiring/muse.rs` `run()` | `framework/crates/rules/src/compose/tools_tests.rs` `muse_code_s_run_is_served_by_facade_s_guest_entry_where_the_settings_hold_it`, `framework/crates/rules/src/compose/tools_tests.rs` `muse_code_gives_the_run_its_own_server_when_user_settings_point_elsewhere` | implemented |
| START-30 | WHEN a Muse Code start asks for an effort, THE wiring MUST apply it as temporary `-c` overrides, and THE daemon MUST refuse the start when the model or a saved effort cannot be found or, on Windows, cmd.exe cannot carry it. | `framework/crates/rules/src/wiring/muse.rs` `scope_effort()`, `framework/crates/daemon/src/runs/preparation/mod.rs` `compose()` | `framework/crates/rules/src/compose/tools_tests.rs` `muse_uses_a_temporary_effort_for_the_requested_or_saved_model`, `framework/crates/rules/src/compose/tools_tests.rs` `muse_refuses_effort_when_no_model_can_be_determined` | implemented |
| START-31 | WHEN OpenCode starts, THE wiring MUST put the server and a `facade_*` allow rule after the person's rules into `OPENCODE_CONFIG_CONTENT` and its session plugin into `OPENCODE_CLI_CONFIG_CONTENT`, and THE daemon MUST record the replaced value for child launches. | `framework/crates/rules/src/wiring/run_tools.rs` `opencode_run()`, `framework/crates/rules/src/wiring/session_report.rs` `opencode_plugin()`, `framework/crates/daemon/src/runs/preparation/environment.rs` `apply()` | `framework/crates/rules/src/compose/tools_tests.rs` `opencode_gets_the_server_in_the_person_s_own_inline_configuration_after_their_rules`, `framework/crates/daemon/src/runs/preparation/environment.rs` `opencode_child_launch_restores_the_original_inline_configuration` | implemented |
| START-32 | WHEN Pi starts, THE wiring MUST give a run extension that registers the server with deferred exposure and adds the instructions, and one that reports the session; WHERE the person's configuration registers `facade`, the run's server MUST take another name. | `framework/crates/rules/src/wiring/run_tools.rs` `pi_run()`, `framework/crates/rules/src/wiring/session_report.rs` `pi_extension()`, `framework/crates/rules/src/wiring/mod.rs` `wire_managed()` | `framework/crates/rules/src/compose/tools_tests.rs` `pi_gets_an_extension_of_the_run_that_registers_the_server_and_its_instructions`, `framework/crates/rules/src/compose/session_tests.rs` `pi_reports_its_session_through_an_extension_of_the_run` | implemented |
| START-33 | WHEN Oh My Pi starts, THE wiring MUST give a run plugin, a settings overlay that allows each Facade tool and sets `mcp.shared=false` and `mcp.idleStopMinutes=0`, and an extension that reports session and turn state; WHERE the launch folder's `.codex/config.toml` has an enabled `facade-mcp` server, the overlay MUST disable `mcp:facade`. | `framework/crates/rules/src/wiring/omp.rs` `tools()`, `framework/crates/rules/src/wiring/omp.rs` `settings()`, `framework/crates/rules/src/wiring/omp.rs` `hook()` | `framework/crates/rules/src/compose/tools_tests.rs` `oh_my_pi_does_not_start_the_codex_facade_entry_it_imports_in_the_home_folder`, `framework/tests/tests/providers.rs` `oh_my_pi_s_extension_reports_its_turns_and_its_session` | implemented |
| START-34 | WHEN Copilot starts, THE wiring MUST add `--allow-tool=facade`, `--additional-mcp-config` with `deferTools: "never"` after the person's options, and a run plugin with its `SessionStart` hook. | `framework/crates/rules/src/wiring/copilot.rs` `tools()`, `framework/crates/rules/src/wiring/copilot.rs` `report()`, `framework/crates/rules/src/wiring/copilot.rs` `settings()` | `framework/crates/rules/src/compose/tools_tests.rs` `copilot_keeps_facade_tools_out_of_tool_search`, `framework/crates/rules/src/compose/tools_tests.rs` `copilot_is_given_the_tools_beside_a_selected_plugin_that_is_not_on_the_machine` | implemented |
| START-35 | WHEN Cursor starts, THE wiring MUST give a run plugin with the server, an always-applied instructions rule and a `sessionStart` hook. | `framework/crates/rules/src/wiring/cursor.rs` `tools()`, `framework/crates/rules/src/wiring/cursor.rs` `report()` | `framework/tests/tests/providers.rs` `cursor_starts_takes_messages_and_resumes_its_session` | implemented |
| START-36 | WHEN Kiro starts with no agent, profile, mode or default agent selected, THE daemon MUST project a Facade profile into `.kiro/agents/` whose relay is a private launcher holding the credential, and pass `--agent`; IF one is selected, THEN Kiro MUST start without Facade's tools. | `framework/crates/rules/src/wiring/kiro.rs` `selected_profile()`, `framework/crates/rules/src/wiring/kiro.rs` `profile()`, `framework/crates/daemon/src/runs/preparation/projection.rs` `Projection::create()` | `framework/tests/tests/providers.rs` `a_kiro_session_can_recreate_its_facade_profile_under_a_new_agent` | implemented |
| START-37 | WHEN Qoder starts, THE wiring MUST add `--mcp-config` with the server trusted and `--settings` holding the person's settings with `SessionStart` and `UserPromptSubmit` hooks. | `framework/crates/rules/src/wiring/qoder.rs` `tools()`, `framework/crates/rules/src/wiring/qoder.rs` `hook()` | `framework/crates/rules/src/compose/session_tests.rs` `qoder_reports_the_session_at_start_and_on_a_submitted_prompt` | implemented |
| START-38 | WHERE the platform is macOS or Linux, WHEN Devin starts, THE wiring MUST point `XDG_CONFIG_HOME` at a private root holding the person's servers plus `facade` and pass `--config` with Facade's permission and hook. | `framework/crates/rules/src/wiring/devin.rs` `tools_on()`, `framework/crates/rules/src/wiring/devin.rs` `settings()` | `framework/tests/tests/providers.rs` `devin_starts_takes_messages_and_resumes_its_session`, `framework/tests/tests/providers.rs` `an_agent_devin_starts_gets_the_person_s_configuration_folder` | implemented |
| START-39 | WHERE the platform is Windows, WHEN Devin starts, THE rules MUST give the run one `facade` entry without identity shared by the folder's Devin runs in `.devin/mcp_config.local.json`; IF that file is not a plain JSON object or names a `facade` server of the person's own, THEN the run MUST get no Facade tools with the reason in its launch notes; THE daemon MUST add the entry where missing, count runs by the folder's real path, and after the last run restore an unchanged file's earlier bytes or take out only its entry. | `framework/crates/rules/src/wiring/devin.rs` `tools_on()`, `framework/crates/rules/src/wiring/devin.rs` `ProjectEntry::add()`, `framework/crates/daemon/src/runs/preparation/entry.rs` `Entries::hold()`, `framework/crates/daemon/src/runs/preparation/entry.rs` `Entries::released()`, `framework/crates/daemon/src/runs/mod.rs` `Runs::start()` | `framework/crates/rules/src/wiring/devin.rs` `devin_on_windows_shares_a_project_entry_without_the_run_s_identity`, `framework/crates/daemon/src/runs/preparation/entry.rs` `the_person_s_file_and_folder_stay_as_they_were`, `framework/crates/daemon/src/runs/preparation/entry.rs` `a_file_facade_cannot_read_or_a_server_of_the_person_s_keeps_the_entry_out`, `framework/crates/daemon/src/runs/preparation/entry.rs` `runs_naming_one_folder_differently_share_one_entry`, `framework/crates/daemon/src/runs/preparation/folder.rs` `a_refused_entry_shows_in_the_launch_notes` | implemented |
| START-40 | WHEN an agent starts another through `start_agent`, THE daemon MUST record it as creator and give the new agent its root; WHEN a person starts one, THE daemon MUST record no creator. | `framework/crates/daemon/src/operations.rs` `start_in()`, `framework/crates/daemon/src/operations.rs` `StartOrigin::source()` | `framework/tests/tests/yolo.rs` `a_child_joins_its_creator_s_tree_and_the_person_s_start_heads_its_own` | implemented |
| START-41 | WHEN `start_agent` runs, THE daemon MUST start the CLI from the starter's process environment without its identity and wiring, in the starter's folder by default. | `framework/crates/daemon/src/command_line.rs` `creator_environment()`, `framework/crates/daemon/src/service.rs` `start_request()` | `framework/crates/daemon/src/command_line.rs` `a_creator_s_environment_comes_without_what_its_rule_added`, `framework/tests/tests/configuration.rs` `an_agent_starts_agents_with_its_own_environment` | implemented |
| START-42 | WHEN `start_agent` carries a prompt, THE daemon MUST hold it until the tools stop connecting or a live relay has initialized at a ready composer, then MUST type it before other messages within a 29.5-second delivery window. | `framework/crates/daemon/src/agent/actor.rs` `start_prompt_ready()`, `framework/crates/daemon/src/delivery.rs` `send_start_prompt()`, `framework/crates/daemon/src/lib.rs` `DELIVERY_TIME` | `framework/crates/daemon/src/agent/tests.rs` `a_start_prompt_waits_for_the_tools_and_messages_sent_meanwhile_wait_behind_it`, `framework/tests/tests/prompts.rs` `start_agent_s_prompt_goes_first_without_a_success_notice` | implemented |
| START-43 | WHILE a started agent has waited for input of a known kind or been in Error for 30 seconds, THE daemon MUST send its creator one 🔔 notice, and WHEN it ends THE daemon MUST notify the creator unless the creator stopped it; a wait without a kind MUST NOT notify. | `framework/crates/daemon/src/waits.rs` `WAIT_REPORT_DELAY`, `framework/crates/daemon/src/waits.rs` `Trouble::observe()`, `framework/crates/daemon/src/waits.rs` `creator_end_notice()` | `framework/tests/tests/notices.rs` `a_startup_permission_wait_and_prompt_failure_share_the_reserved_notice`, `framework/tests/tests/notices.rs` `a_creator_stop_is_silent_and_another_agents_stop_reports_the_end_once` | implemented |
| START-44 | IF a CLI with a rule has shown nothing its rule recognizes 30 seconds after its start or resume, THEN THE daemon MUST show it as Error with reason `NotReady` and MUST keep it running. | `framework/crates/daemon/src/agent/mod.rs` `START_TIMEOUT`, `framework/crates/daemon/src/agent/state.rs` `read()` | `framework/crates/daemon/src/agent/state.rs` `a_cli_started_by_its_rule_that_shows_nothing_within_its_start_s_bound_is_an_error` | implemented |
| START-45 | WHILE a recognized native question is on screen during startup, THE daemon MUST show Waiting for you with its kind and pause the start bound, and MUST restart a 30-second window once it is answered. | `framework/crates/daemon/src/agent/state.rs` `read()`, `framework/crates/daemon/src/agent/state.rs` `deadline()` | `framework/crates/daemon/src/agent/state.rs` `a_question_on_the_screen_waits_for_the_person_and_holds_the_bounds`, `framework/crates/daemon/src/agent/state.rs` `a_startup_confirmation_restarts_the_bound_after_the_person_answers` | implemented |
| START-46 | WHEN tools were given, THE daemon MUST show them connecting until the relay answers `tools/list`, and unavailable (agent in Error) when not given, not connected within 30 seconds, or disconnected; Cursor's first connection MAY be replaced inside the start window. | `framework/crates/daemon/src/agent/state.rs` `tool_reading()`, `framework/crates/daemon/src/agent/state.rs` `read()` | `framework/crates/daemon/src/agent/state.rs` `tools_given_to_a_run_must_connect_and_stay_connected`, `framework/crates/daemon/src/agent/state.rs` `a_native_catalog_reconnect_uses_the_existing_startup_deadline` | implemented |
| START-47 | WHEN a rule has `ready_tools` and tools were given, THE daemon MUST type `/mcp` into the empty composer, wait for the server to show ready and press Escape within the start bound, holding the person's keys and calls meanwhile. | `framework/crates/daemon/src/agent/readiness.rs` `input()`, `framework/rules/agy.json` `ready_tools` | `framework/crates/daemon/src/agent/tests.rs` `a_start_readies_antigravity_s_tools_before_its_first_turn`, `framework/crates/daemon/src/agent/tests.rs` `keys_and_calls_wait_while_a_start_readies_the_tools` | implemented |
| START-48 | WHEN `facade resume` lists, THE daemon MUST list ended agents from any folder and unheld saved sessions of the current folder, other machines MUST add ended agents only, and Copilot and Cursor agents MUST be listed only with a saved session. | `framework/crates/daemon/src/resume.rs` `local_resume_candidates()`, `framework/crates/daemon/src/resume.rs` `api_resume_candidates()` | `framework/tests/tests/resume.rs` `resume_lists_a_stopped_agent_and_reuses_its_launch_choices` | implemented |
| START-49 | WHEN `facade resume <ref>` runs, THE daemon MUST resolve an agent first, then a session ID (`cli:id`, full or 8-character prefix) in the current folder, and MUST refuse an ambiguous or unknown reference. | `framework/crates/daemon/src/resume.rs` `resume_request()` | `framework/tests/tests/resume.rs` `a_saved_row_s_reference_resumes_its_session_where_managed_sessions_share_its_prefix`, `framework/tests/tests/resume.rs` `an_ended_agent_s_session_id_resumes_that_agent` | implemented |
| START-50 | WHEN an ended agent resumes, THE daemon MUST keep its ID, name and record and replace its run folder, and MUST refuse a running agent, a missing session or folder, or a session another running agent holds. | `framework/crates/daemon/src/operations.rs` `resume()`, `framework/crates/daemon/src/operations.rs` `claim_session()` | `framework/tests/tests/resume.rs` `a_resumed_agent_keeps_its_id_name_and_session_and_starts_with_an_empty_screen`, `framework/tests/tests/resume.rs` `resume_refuses_a_running_agent_one_without_a_rule_and_one_without_a_session` | implemented |
| START-51 | WHERE the rule sets `resume_requires_saved_session`, THE daemon MUST refuse a resume whose session is not in the CLI's history. | `framework/crates/daemon/src/operations.rs` `resume()` | `framework/tests/tests/providers.rs` `cursor_cannot_resume_a_startup_id_without_a_saved_conversation` | implemented |
| START-52 | WHEN a saved session that no agent holds is resumed, THE daemon MUST start it as a new agent with Person origin. | `framework/crates/daemon/src/resume.rs` `resume_request()` | `framework/tests/tests/resume.rs` `resuming_a_saved_session_after_removal_creates_a_new_agent`, `framework/tests/tests/yolo/launch.rs` `opening_a_native_saved_session_as_a_new_agent_uses_person_policy` | implemented |
| START-53 | WHEN an agent resumes, THE daemon MUST reuse its folder, words, model and effort, and MUST take YOLO, the CLI entry and the environment from the current settings and the resuming shell. | `framework/crates/daemon/src/operations.rs` `resume()`, `framework/crates/daemon/src/command_line.rs` `resume_entry()` | `framework/tests/tests/resume.rs` `resume_lists_a_stopped_agent_and_reuses_its_launch_choices`, `framework/tests/tests/yolo/launch.rs` `shell_resumes_use_their_own_policy_and_keep_the_creator` | implemented |
| START-54 | IF an agent asks to resume or list resume candidates, THEN THE daemon MUST refuse. | `framework/crates/daemon/src/resume.rs` `api_resume()`, `framework/crates/daemon/src/resume.rs` `api_resume_candidates()` | none | implemented |
| START-55 | WHEN a run's process exits, THE daemon MUST remove the workspace file the run still owns if unchanged and its private Antigravity plugin, and release its plugin and shared-entry claims. | `framework/crates/daemon/src/runs/mod.rs` `Runs::release()`, `framework/crates/daemon/src/runs/preparation/folder.rs` `retire_run_files()`, `framework/crates/daemon/src/runs/preparation/projection.rs` `retire()` | `framework/crates/daemon/src/runs/preparation/projection.rs` `a_retired_projection_leaves_the_workspace_as_it_was`, `framework/crates/daemon/src/runs/preparation/plugin.rs` `a_0_0_1_plugin_goes_with_the_last_run_that_uses_it` | implemented |
| START-56 | THE daemon MUST keep a run folder while its agent is listed and MUST delete it on resume, removal, 30-day expiry of a stopped agent, recovery without a record, or a failed start. | `framework/crates/daemon/src/runs/preparation/mod.rs` `replace_folders()`, `framework/crates/daemon/src/operations.rs` `remove_stopped()`, `framework/crates/daemon/src/operations.rs` `expire_agents()`, `framework/crates/daemon/src/runs/mod.rs` `Runs::start()` | `framework/crates/daemon/src/runs/preparation/folder.rs` `a_run_without_a_record_loses_its_private_folder` | implemented |
| START-57 | WHEN a launch reuses a run's environment, THE daemon MUST restore the inputs that run's launch settings replaced and remove its wiring before applying the destination's entry. | `framework/crates/daemon/src/runs/preparation/environment.rs` `restore_launch_environment()`, `framework/crates/rules/src/wiring/mod.rs` `remove_wiring_environment()` | `framework/tests/tests/yolo/launch.rs` `shell_start_and_resume_from_a_managed_run_keep_only_explicit_updater_values`, `framework/crates/rules/src/compose/tools_tests.rs` `what_a_launch_added_to_the_environment_comes_out_again`, `framework/crates/rules/src/compose/tools_tests.rs` `a_child_launch_does_not_carry_the_run_s_token` | implemented |
| START-58 | WHEN a start or a resume targets another machine, THE daemon MUST open the route with the one route that can install, which installs or upgrades Facade Framework over a direct connection only; IF the machine is reached through another and has no Facade Framework, THEN THE daemon MUST refuse and install nothing. | `framework/crates/daemon/src/machine_service.rs` `ensure_route_to_run()`, `framework/crates/daemon/src/network/wake.rs` `RouteAttempt::passing_through()`, `framework/crates/daemon/src/service.rs` `start_request()`, `framework/crates/daemon/src/resume.rs` `forward_resume()` | `framework/tests/tests/machines.rs` `a_start_through_another_machine_installs_nothing_behind_it` | implemented |

### Invariants

- A relay entry never holds an agent name; only a run's credential identifies it, and a project
  file never holds a credential (`framework/crates/rules/src/wiring/mod.rs` `wire_managed()`,
  `framework/crates/rules/src/wiring/devin.rs` `shared_entry()`, `framework/crates/rules/src/wiring/kiro.rs` module comment).
- Launch notes and the shown command never contain the credential
  (`framework/crates/daemon/src/runs/preparation/mod.rs` `compose()`,
  `framework/crates/daemon/src/runs/preparation/mod.rs` `shown_command()`).
- Facade Framework changes only entries it wrote: a server whose program is `facade-mcp`, a hook
  that runs `facade hook`, a workspace file whose digest still matches, a shared entry that still holds
  exactly what was written (`framework/crates/rules/src/wiring/servers.rs` `runs_facade_mcp()`,
  `framework/crates/daemon/src/runs/preparation/projection.rs` `remove_matching()`,
  `framework/crates/daemon/src/runs/preparation/entry.rs` `Entries::released()`).
- Startup controls are a subset of YOLO on: `startup_folder()` is `None` whenever YOLO is off
  (`framework/crates/rules/src/compose.rs` `LaunchPolicy::startup_folder()`).
- A session counts only once the CLI saved it, for every CLI (`framework/crates/rules/src/sessions.rs` `read_session_file()`).

### Change guide

- **A CLI's arguments, YOLO or updater options:** edit `framework/rules/<cli>.json`; the parts are
  checked by `framework/crates/rules/src/command_line/yolo.rs` `YoloRule::check()`. Run
  `cargo test -p facade-rules` and `framework/tests/tests/yolo.rs`, `framework/tests/tests/yolo/launch.rs`.
- **How a CLI gets the tools or reports its session:** `framework/crates/rules/src/wiring/mod.rs` `wire_managed()`,
  `framework/crates/rules/src/wiring/mod.rs` `report_session()`, the CLI's file under
  `framework/crates/rules/src/wiring/`, and its notes in
  `framework/crates/rules/src/compose/launch_notes.rs` `configuration()`. Tests:
  `framework/crates/rules/src/compose/tools_tests.rs`, `framework/crates/rules/src/compose/session_tests.rs`,
  `framework/tests/tests/providers.rs`.
- **Run folder, environment, project files:** `framework/crates/daemon/src/runs/preparation/`.
- **Readiness and the 30-second bound:** `framework/crates/daemon/src/agent/state.rs`,
  `framework/crates/daemon/src/agent/readiness.rs`, tests in `framework/crates/daemon/src/agent/tests.rs`.
- **Resume:** `framework/crates/daemon/src/resume.rs`, `framework/crates/rules/src/sessions/history/`,
  tests in `framework/tests/tests/resume.rs`.
- **Docs to update:** this file, `docs/framework/islands/rules.md`, `docs/framework/islands/daemon.md`,
  `docs/extension/engineering/CLIS.md`.

### Pitfalls

- Copilot deferred Facade's tools behind tool search and a later turn lost `send_message`; the
  run's server now sets `deferTools: "never"` (commit 3e32e35b4,
  `framework/crates/rules/src/wiring/copilot.rs` `tools()`).
- Oh My Pi imported the person's Codex `facade` relay, which had no credential and joined as a
  Guest; the run's overlay now disables it (commit 9b25ad53a, `framework/crates/rules/src/wiring/omp.rs` `settings()`).
- Devin on Windows had no way to get a per-run server; it now uses a shared project entry without
  identity (commit 40bc8d087, `framework/crates/rules/src/wiring/devin.rs` `tools_on()`). A refused
  entry was then silent, and the last run's cleanup could lose the person's content; now the run
  shows tools not given with the reason, and the file gets back its earlier bytes (commit 25e738ed1,
  `framework/crates/daemon/src/runs/preparation/entry.rs` `Entries::released()`).
- Antigravity's plugin once lived in the workspace (Facade Framework 0.0.1); it now lives in the
  run folder and the old one is retired after its last run (commit be5e8d7a2,
  `framework/crates/daemon/src/runs/preparation/plugin.rs` module comment).
- Codex trusts a hook by a synthetic path that is a literal `C:\` on Windows whatever the drive
  (commit eb0f22683, `framework/crates/rules/src/wiring/session_report.rs` `codex_hooks()`).
- Qoder fires `SessionStart` before folder trust; the session is reported again on the first
  prompt (commit fdbfc1797, `framework/crates/rules/src/wiring/qoder.rs` `hook()`).
- Muse Code on Windows once got its server another way; it now gets it by `-c` as elsewhere
  (commit a8955e685, `framework/crates/rules/src/wiring/muse.rs` `run()`).

### Inconsistencies and open questions

Each item gives the current behavior, its effect for a person, and options. No option is chosen.

1. **Startup trust only for unattended starts.** Startup controls and the trust answer need YOLO on and an unattended launch (`framework/crates/rules/src/compose.rs` `LaunchPolicy::startup_folder()`, `framework/crates/daemon/src/operations.rs` `start_in()`). Effect: with YOLO on, foreground Shell, `facade resume` and Facade Extension starts still show folder-trust prompts and Claude's bypass warning. Options: apply them to every YOLO start; keep; include editor starts.
2. **Pi's YOLO does nothing in the foreground.** Pi's rule has only a startup part (`framework/rules/pi.json` `yolo.startup`). Effect: YOLO on and off give the same foreground Pi command line. Options: add a work control if Pi has one; document it.
3. **Oh My Pi is forced to always-ask with YOLO off.** It is the only rule with `off_args`, and `--approval-mode` is reserved (`framework/rules/omp.json` `arguments.reserved`, `framework/rules/omp.json` `yolo.off_args`). Effect: the person's own OMP approval setting is overridden. Options: drop `off_args`; keep; let the person's setting win.
4. **Facade's tools are not pre-approved for Cursor and Pi** (`framework/crates/rules/src/compose/launch_notes.rs` `configuration()`, `framework/crates/rules/src/wiring/cursor.rs` `tools()`). Effect: with YOLO off, Cursor can stop at "Run this MCP tool?" on its first `send_message` (`framework/rules/agent.json` `input.menus` ("Run this MCP tool?")). Options: add an allowlist to Cursor's plugin if supported; document.
5. **Instructions arrive twice for Cursor and Kiro**: from the MCP server and from a rule file or profile prompt (`framework/crates/daemon/src/relays.rs` `relay()`, `framework/crates/rules/src/wiring/cursor.rs` `tools()`, `framework/crates/rules/src/wiring/kiro.rs` `tools()`); `docs/framework/islands/rules.md` section "wiring" says only Muse Code, Pi and Antigravity get them elsewhere. Options: set `managed_instructions_from_hook`; drop the duplicate; update the document.
6. **Four identity paths**: relay argument; environment variable read by a launcher (Antigravity, Devin on Windows); private launcher script (Kiro); none when Muse Code reuses the person's entry (`framework/crates/rules/src/wiring/plugin.rs` `plugin_files()`, `framework/crates/rules/src/wiring/kiro.rs` `launcher()`, `framework/crates/rules/src/wiring/muse.rs` `tools()`). Effect: each path needs its own tests per platform. Options: keep; converge.
7. **Kiro writes a per-run file into the project** (`framework/crates/rules/src/wiring/kiro.rs` `profile()`). Effect: an untracked `.kiro/agents/facade-*.json` while the run lives. Options: keep; check whether Kiro reads profiles from a private place.
8. **Kiro without tools.** A selected agent, profile, mode, `KIRO_MODE` or default agent leaves the run without tools or session report, with only a note (`framework/crates/rules/src/wiring/kiro.rs` `selected_profile()`). Options: keep; merge Facade's server into that profile; refuse the start. No test covers this branch.
9. **Claude Code `--settings` as a file** gets nothing added, while Antigravity and Qoder read settings files (`framework/crates/rules/src/wiring/session_report.rs` `claude_settings()`, `framework/crates/rules/src/wiring/settings.rs` `agy_settings()`, `framework/crates/rules/src/wiring/qoder.rs` `flag_settings()`). Effect: no resume, and a project `.mcp.json` `facade` server can ask about itself. Options: read the file; keep.
10. **Antigravity on Windows with a quoted title command** loses the whole run settings file (`framework/crates/rules/src/wiring/settings.rs` `agy_settings()`). Effect: no tool permission, no YOLO workspace trust, no session report. Options: drop only the title merge; keep.
11. **Devin's shared entry is visible to the person's own Devin sessions** in that folder while Facade runs use it: its launcher starts no relay without `FACADE_RUN_TOKEN`, so such a session sees a `facade` server that does not start, as the launch note says (`framework/crates/rules/src/wiring/servers.rs` `windows_launcher()`, `framework/crates/rules/src/compose/launch_notes.rs` `configuration()`). `docs/PRODUCT.md` and `docs/framework/FEATURES.md` describe it. Options: keep; find a per-run route.
12. **Muse Code on Windows through cmd.exe** refuses a per-run effort when the wrapper is not recognized (`framework/crates/rules/src/wrappers.rs` `muse_command()`, `framework/crates/daemon/src/runs/preparation/mod.rs` `compose()`). Options: keep the refusal; resolve more wrapper forms.
13. **An agent using the Shell is not its child's creator**: the Shell always connects as a terminal client (`framework/crates/base/src/protocol/api_v1/daemon_client.rs` `connect()`). Effect: no notices for the agent. Options: record the agent from `FACADE_AGENT`; keep.
14. **Resume takes today's environment, entry and YOLO** (`framework/crates/daemon/src/operations.rs` `resume()`, `framework/crates/daemon/src/store/mod.rs` `LaunchDetails`). Effect: a resumed agent can run differently from its first run. Options: store the launch environment; document.
15. **A disabled `facade` server** means no tools for Codex and Devin but only a note for Copilot, whose tools still count as given (`framework/crates/rules/src/wiring/conflicts.rs` `codex_mcp_conflict()`, `framework/crates/rules/src/wiring/devin.rs` `effective_relay()`, `framework/crates/rules/src/wiring/copilot.rs` `disabled_notice()`). Whether Copilot's additional MCP file re-enables it is not settled in code. Options: align.
16. **Update prompts in attended starts**: updater controls are unattended only (`framework/crates/rules/src/compose.rs` `wire()`), so Codex's "Update available" menu can appear (`framework/rules/codex.json` `input.menus` ("Update available")). Options: keep; apply to every start.
17. **`CLIS.md` §6.3 is behind**: it omits the unattended startup controls of Cursor, Kiro, Qoder and Devin (`docs/extension/engineering/CLIS.md` section "6.3 Startup policy", `framework/rules/agent.json` `yolo.startup`, `framework/rules/kiro-cli.json` `yolo.startup`, `framework/rules/qoder.json` `yolo.startup`, `framework/rules/devin.json` `yolo.startup`). Options: update the table.
18. **Custom program comment**: `entries.rs` says a custom entry adds nothing, but START-1's variables are set (`framework/crates/rules/src/command_line/entries.rs` `PROGRAM_TYPE`). Options: fix the comment.
19. **`daemon.md` is behind on the trust answer**: it says a person's start or resume leaves the question to the person (`docs/framework/islands/daemon.md` section "readiness"), but `start -d` and `resume -d` with YOLO on answer it (`framework/crates/daemon/src/operations.rs` `resume()`). Options: update the document; change the code.
20. **Only agent creators hear of a blocked start** (`framework/crates/daemon/src/waits.rs` `Trouble::observe()`). Effect: after `facade start -d` a person must look at `facade list`. Options: keep; report blocked background starts to the person.
21. **Waits without a kind notify nobody** (`framework/crates/daemon/src/waits.rs` `Trouble::observe()`): Claude's folder-trust and MCP-server menus, Codex's update menu, Pi's "Press any key", Oh My Pi's setup menu (`framework/rules/claude.json` `input.menus` (folder trust), `framework/rules/claude.json` `input.menus` ("Use this MCP server"), `framework/rules/codex.json` `input.menus` ("Update available"), `framework/rules/pi.json` `input.menus` ("Press any key"), `framework/rules/omp.json` `input.menus` (setup menu)). Effect: an agent's child can wait silently. Options: give these menus a kind; notify for unknown waits; keep.
22. **An agent asking to resume gets a misleading refusal**: "only a person can change machine connections" (`framework/crates/daemon/src/resume.rs` `api_resume()`, `framework/crates/daemon/src/network_operations.rs` `require_person()`). Options: a resume-specific message; keep.
23. **Rules without a covering test**: START-22 (Windows `cmd.exe` refusals and `.ps1`) and START-54 (agents cannot resume) have none; START-36's selected-profile branch and START-56's 30-day expiry are not covered by the cited tests. Options: add tests; accept.
