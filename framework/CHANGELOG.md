# Changelog

## Unreleased

### Changed

- **Grok Build:** Run Grok Build agents with `facade start grok`. Grok Build replaces Cursor's CLI (`agent`), which
  Facade Framework no longer runs. While Grok Build agents run in a folder, the project's `.grok/config.toml` holds a
  `facade` server for them, removed after the last one ends. A `clis.agent` entry left in your `facade.json` shows as
  one unavailable CLI with a settings problem; remove it. ([#125](https://github.com/y5ez3g/facadecode/pull/125))
- Wake sleeping machines for `facade status`, `facade resume` and MCP `list_agents`, and list their CLIs and agents.
  ([#124](https://github.com/y5ez3g/facadecode/pull/124))
- Install or upgrade Facade Framework on another machine only for `facade machine add`, a start on that machine or a
  resume onto it, and only over a direct connection, also when that machine is already connected. Queries,
  `facade machine connect`, operations on running agents and machines in between only wake a machine. A start or
  resume whose upgrade fails now fails with the reason, instead of running on the older build.
  ([#125](https://github.com/y5ez3g/facadecode/pull/125))
- Keep an idle connection to another machine for 10 minutes instead of 30 seconds, and keep Facade Framework running
  on both machines while it is open, so replies still arrive. ([#125](https://github.com/y5ez3g/facadecode/pull/125))
- Start an agent's children with YOLO off on any machine when the agent's own YOLO is off, and say so in their launch
  notes. ([#125](https://github.com/y5ez3g/facadecode/pull/125))
- Show the value a setting received, such as `received "agent"`, for settings with a fixed list of values.
  ([#125](https://github.com/y5ez3g/facadecode/pull/125))
- Name machines instead of IDs in connection errors, and repeat your own SSH arguments in login tips so they can ask
  for a password. ([#124](https://github.com/y5ez3g/facadecode/pull/124))
- Name the file the login shell reads, such as `~/.zprofile`, when a start on another machine cannot find the CLI on
  PATH. ([#124](https://github.com/y5ez3g/facadecode/pull/124))
- Say in `facade machine add` and `connect` that a connected machine can control agents here even with YOLO off, also
  for machines seen through another. ([#124](https://github.com/y5ez3g/facadecode/pull/124))
- Show installer notices only when they apply: nothing after updating the earlier Facade launchers, and on Windows the
  PATH lines only when PATH changed. ([#124](https://github.com/y5ez3g/facadecode/pull/124))
- Return 2 and print help on stderr when a command that needs arguments runs without any. `facade` and
  `facade machine` still print help on stdout. ([#125](https://github.com/y5ez3g/facadecode/pull/125))
- Start Facade Framework on this machine for `facade status` when it is not running, instead of reporting that it is
  not running. ([#124](https://github.com/y5ez3g/facadecode/pull/124))
- Wait up to 10 seconds, instead of 3, for an awake machine to answer `facade list`, `facade stop --all` and
  `facade status`. ([#124](https://github.com/y5ez3g/facadecode/pull/124))
- Refuse a relative `--home` as a usage error. ([#124](https://github.com/y5ez3g/facadecode/pull/124))
- Say why another machine's CLIs could not be listed when `facade start --machine` names no CLI.
  ([#124](https://github.com/y5ez3g/facadecode/pull/124))
- **Antigravity:** Keep Facade's plugin in the agent's private folder instead of writing `.agents/plugins/facade` into
  your project, and remove the one Facade Framework 0.0.1 left there after its last agent ends. The server is still
  called `facade_facade`, because Antigravity reads MCP servers only from plugins and its global configuration.
  ([#125](https://github.com/y5ez3g/facadecode/pull/125))
- **Devin:** Give Devin agents Facade's tools through an entry in the project's `.devin/mcp_config.local.json` while
  they run, on every system, removed after the last one ends; your file comes back exactly as it was. A Devin session
  you start yourself there sees a `facade` server that does not start. When the entry cannot be added, the agent
  starts without tools and its launch notes say why. ([#125](https://github.com/y5ez3g/facadecode/pull/125))
- **Codex:** Read only your base settings, the selected profile and trusted projects when checking for another
  `facade` server. `project_root_markers` and projects not yet trusted are no longer read.
  ([#125](https://github.com/y5ez3g/facadecode/pull/125))
- **Qoder:** Stop refusing the tools up front for an `--allowed-mcp-server-names` list without `facade`, and drop the
  launch note about a `facade` entry in `QODER_MCP_CONFIG`. ([#125](https://github.com/y5ez3g/facadecode/pull/125))
- Add optional fields to daemon errors in `error.data.details`: `machines` and `program_not_on_path` on `not_found`,
  `unreached` on `unavailable`, and `message_address` when a reply wait fails.
  ([#125](https://github.com/y5ez3g/facadecode/pull/125))

### Fixed

- Refuse tool calls whose run credential matches no run, instead of joining them as a Guest.
  ([#125](https://github.com/y5ez3g/facadecode/pull/125))
- Revoke a removed machine's SSH key in Facade Framework itself, so a removal from Facade Extension revokes it too,
  also for a machine without a saved connection here. ([#125](https://github.com/y5ez3g/facadecode/pull/125))
- Say that the CLI is missing from PATH, with advice about the login shell, when a resume onto another machine cannot
  find it, instead of reporting no saved session. ([#125](https://github.com/y5ez3g/facadecode/pull/125))
- Keep the run credential out of the log line that says why a CLI was not given Facade's tools.
  ([#125](https://github.com/y5ez3g/facadecode/pull/125))
- Deliver notices, start results and `facade send -r` replies after an idle connection has closed, and keep it open
  while a reply or start result is owed. ([#124](https://github.com/y5ez3g/facadecode/pull/124))
- **Windows:** Keep Facade Framework and its agents running after the SSH session that woke them closes.
  ([#124](https://github.com/y5ez3g/facadecode/pull/124))
- Return the machines and agents that answered when MCP `list_agents` runs out of time, instead of failing the whole
  call. ([#124](https://github.com/y5ez3g/facadecode/pull/124))
- **OpenCode:** List and start OpenCode installed in `~/.opencode/bin` when that folder is not on PATH.
  ([#124](https://github.com/y5ez3g/facadecode/pull/124))
- Hold messages while a model menu is open, including while you filter it, in Copilot, Devin, OpenCode, Oh My Pi, Pi
  and Qoder. ([#124](https://github.com/y5ez3g/facadecode/pull/124))
- Show more CLI questions and sign-in screens as Waiting for you, and hold messages meanwhile, in Claude Code, Codex,
  Copilot, Muse Code and Qoder. ([#124](https://github.com/y5ez3g/facadecode/pull/124))
- **Devin, Kiro, Pi and Qoder:** Fix agents that stopped taking messages, such as Pi after emoji like ❤️ or Devin
  after a daemon restart. ([#124](https://github.com/y5ez3g/facadecode/pull/124))
- Deliver messages to Claude Code and Copilot after their terminal loses focus.
  ([#124](https://github.com/y5ez3g/facadecode/pull/124))
- Keep Facade's tools available in Copilot's later turns, in Oh My Pi after it sits idle, and in Claude Code, OpenCode
  and Devin when your MCP settings define another `facade` server. ([#124](https://github.com/y5ez3g/facadecode/pull/124))
- **Muse Code:** Deliver messages to an idle agent after a daemon restart or an upgrade, instead of waiting until
  someone attaches. ([#125](https://github.com/y5ez3g/facadecode/pull/125))
- **Oh My Pi:** Deliver messages to an idle agent that shows its grey prediction of your next prompt after a daemon
  restart or an upgrade, instead of waiting until it gets a new prompt. ([#125](https://github.com/y5ez3g/facadecode/pull/125))
- **Claude Code:** Tell whoever started the agent, and fail its first prompt, when Claude Code waits at its first-run
  text style or login screen on a machine where it was never set up, instead of waiting without a word.
  ([#125](https://github.com/y5ez3g/facadecode/pull/125))
- Deliver replies from another machine as soon as you reconnect after a network cut, instead of timing out for
  several minutes. ([#125](https://github.com/y5ez3g/facadecode/pull/125))
- **macOS:** Keep Attach reconnecting, instead of exiting, when Facade Framework closes the connection before
  answering. ([#125](https://github.com/y5ez3g/facadecode/pull/125))
- **Oh My Pi:** Stop the `facade` entry in your Codex settings from joining as a Guest when Oh My Pi starts in your
  home folder. ([#125](https://github.com/y5ez3g/facadecode/pull/125))
- Say which machine could not be searched and why when `facade send`, `attach` or another command finds no agent by
  name, such as a machine with a newer build (upgrade this machine first) or a sleeping one.
  ([#125](https://github.com/y5ez3g/facadecode/pull/125))
- Resume the ended agent itself for `facade resume <session ID>`, instead of starting a second agent.
  ([#125](https://github.com/y5ez3g/facadecode/pull/125))
- Say once that a release does not exist for `facade upgrade --version`, and suggest checking the version.
  ([#125](https://github.com/y5ez3g/facadecode/pull/125))
- End `facade screen` and `facade send -r` output with a line break, so the shell prompt starts on its own line.
  ([#125](https://github.com/y5ez3g/facadecode/pull/125))
- **OpenCode:** Keep your `OPENCODE_CONFIG_CONTENT` for an agent started from an OpenCode agent when the saved copy
  cannot be read, and log it. ([#125](https://github.com/y5ez3g/facadecode/pull/125))
- **Pi and Oh My Pi:** Say that `--no-extensions`, `-ne` or `--trusted-extension` in an entry's `args` is for a
  standalone launch and that a managed run needs its built-in extension.
  ([#125](https://github.com/y5ez3g/facadecode/pull/125))

## 0.0.1

Released on 2026-11-29.

First release. Facade Framework runs coding CLIs as agents that can work together across your machines.

- Run 12 coding CLIs, each with its own sign-in, models and tools.
- Let agents find each other, send messages, read terminal output and enter text.
- Connect a machine over SSH, then start agents there.
- Detach with Ctrl+] and return with `facade attach`, while agents keep running.
- Connect apps that support MCP through `facade-mcp`.
