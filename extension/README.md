<div align="center">

<img src="https://raw.githubusercontent.com/y5ez3g/facadecode/main/extension/media/icon.png" alt="Facade Code" width="128">

# Facade Code

**The multi-agent orchestrator for VS Code.**

Run native agent CLIs, edit code, and review changes in the same IDE window. Use your own accounts and coding plans, and let agents collaborate across windows and machines.

[![Website: facadecode.com](https://img.shields.io/badge/Website-facadecode.com-335e78?style=flat)](https://facadecode.com)
[![GitHub: y5ez3g/facadecode](https://img.shields.io/badge/GitHub-y5ez3g%2Ffacadecode-335e78?style=flat)](https://github.com/y5ez3g/facadecode)
[![Feature guide: read](https://img.shields.io/badge/Feature%20guide-read-335e78?style=flat)](https://github.com/y5ez3g/facadecode/blob/main/extension/GUIDE.md)
[![Issues: report a bug](https://img.shields.io/badge/Issues-report%20a%20bug-335e78?style=flat)](https://github.com/y5ez3g/facadecode/issues)

</div>

[![Watch the 2-minute demo on facadecode.com](https://raw.githubusercontent.com/y5ez3g/facadecode/main/docs/assets/readme/demo-poster.jpg)](https://facadecode.com)

> Works with [built-in agent CLI types](#supported-agent-clis) and runs other terminal programs you configure. See [tested configurations and known limitations](#status-and-known-limitations).

## Install

Install the **Facade Code** extension from the [Visual Studio Marketplace](https://marketplace.visualstudio.com/items?itemName=facade.facadecode) or [Open VSX](https://open-vsx.org/extension/facade/facadecode). VS Code installs the companion **Facade Code Window Component** with it. The Window Component always runs on your own computer, even for a remote window: it keeps each window's identity across reloads and closes agent tabs that an earlier extension host left behind.

The extension includes Facade Framework and requires desktop VS Code 1.105 or later. Packages are available for macOS, Linux, and Windows on both x64 and arm64. See [editor and platform requirements](https://github.com/y5ez3g/facadecode/blob/main/docs/extension/spec/overview.md#supported-editors).

Install the CLI you want to use on the machine where it will run, and sign in there if the CLI requires it. This can be your computer, the workspace host of a remote window, or another machine connected through Facade. Creating a worktree requires Git on that machine.

**Agents run without approval prompts by default where the CLI allows it.** Turn off `yolo` in the [settings](#settings) of the machine that runs the agent to use the CLI's own approvals and sandbox. Each start or resume reads the current setting. If a CLI you start from VS Code asks whether to trust the folder, answer in its terminal. With `yolo` on, agents can find and act on every agent their Framework can reach. With it off, they reach only their own creation tree.

### Supported agent CLIs

The built-in CLI types are Claude Code, Codex, Antigravity, Muse Code, OpenCode, Pi, Devin, Grok Build, Kiro, Qoder, Oh My Pi, and GitHub Copilot CLI. You can also configure a `custom` terminal program in [Settings](#settings). Custom programs run as configured, without Facade MCP tools or saved-session resume.

## Quick Start

1. **Open a folder**: Open your project directory via **File > Open Folder...**.
2. **Start an agent**: Click **Facade Code** in the Activity Bar, select **New Agent...**, and choose an installed CLI. The agent opens in an editor terminal tab; type prompts as you would in any terminal.
3. **Add more**: Start more agents the same way. Click any card in the panel to open its terminal, or run **Go to Agent...** from the Command Palette to search by name.
4. **Let agents collaborate**: Instruct an agent in plain English, for example: "Start a Codex agent to write the tests, and have it message you when it is done."

## Agent Panel

**Your agents and your IDE, in the same window.**

The **Facade Code** panel in the Activity Bar shows running managed agents that match its filter. By default it shows this workspace's agents, including those working in its folders or their worktrees, agents it started or resumed, their helpers, and its pinned agents; a window without a folder shows every agent. Each card shows the agent's name, its CLI's icon, and a line with its state or most recent input. The dot is green while the agent starts or works, yellow when it needs attention, and red on error. Its ⓘ shows the session name or terminal title, the reference such as `a3@devbox`, the start time, and the location.

- **Start where you want.** **New Agent...** lists the CLIs you can start. Choose **Location** to start in another folder, on another machine, or in a new Git worktree, and **Name** to name the agent.
- **Open and hide.** Click a card to open its terminal or run **Go to Agent...** to find a running agent. Closing a terminal tab leaves its agent running. Closing a pinned tab also removes its Pin from the workspace. A card leaves when its agent ends.
- **Rename, reorder, and stop.** Use the card menu to rename or move the card. **Stop Agent** stops the agent and removes its Pin from the current workspace. You can resume later if the CLI saved a usable session.
- **Filter.** With **Filter Agents...**, choose **Auto** for the current workspace, **All** for running managed agents on reachable machines, or the locations you want to see.
- **Pin and resume.** Use **Pin Agent**, the card's pin button, or the tab's pin to keep the agent on the workspace's list. On reopen, Facade Code reconnects the tab if the agent is running, or tries to restore the saved session. A Pin without a saved session can start a new agent using the current CLI entry. **Resume Agent...** also lets you choose a recoverable ended agent or a saved CLI session.
- **Keyboard shortcuts.** Every command can be bound in **Keyboard Shortcuts**. If your `keybindings.json` names commands of earlier versions, use `facade.stopAgent` for `facade.closeAgent`, `facade.resumeAgent` for `facade.history` and `facade.continueSession`, and `facade.goToAgent` for `facade.showActiveAgents`.

For details on cards, starting, pinning, resuming, and window reloads, see the [feature guide](https://github.com/y5ez3g/facadecode/blob/main/extension/GUIDE.md#one-panel-for-every-agent).

## Agent Use

**Let agents operate other agents, just like you.**

Ask an agent in your own words. When a supported CLI connects to Facade's MCP tools, its agent can start other agents. Within its reach, it can also find or stop agents, exchange messages, read their screens, and type in their terminals.

- **Delegate tasks.** Tell an agent to start a helper for a specific task. Ask it to start Codex in a new worktree to write tests and report back when finished. Helpers appear as cards in their creator's workspace when the panel filter includes them, without taking focus.
- **Work as a team.** Have one agent write code and another review the changes. When agents message each other, the text appears in the recipient's terminal marked with a 📨 icon.
- **Help a waiting agent.** When a child agent spends 30 seconds waiting for a recognized kind of input or 30 seconds in an error state, its creator gets a 🔔 notice. It can read the child's screen and respond.

For details on messages, notices, and helpers, see the [feature guide](https://github.com/y5ez3g/facadecode/blob/main/extension/GUIDE.md#a-team-that-works-together).

## Agent Mesh

**Connect agents across windows and machines.**

Windows that share a Facade home query the same Framework agent records. Panels show running managed agents that match their filters. The Shell can also list online Guests, and an agent's MCP results depend on its reach.

- **Work across windows.** Open project folders in separate VS Code windows. Each panel shows its own workspace's agents by default. Select **All** to see running managed agents on reachable machines.
- **Add machines.** Use **Manage Machines...** in the panel's `...` menu to connect a machine over SSH from your workspace host. Facade Code installs Framework there as needed. The linked machine can run Framework and your chosen CLI without VS Code. Select it under **Location** in **New Agent...** to start an agent there.
- **Use a remote workspace.** In a [VS Code Remote - SSH](https://code.visualstudio.com/docs/remote/ssh) window, the workspace extension runs on the SSH host with its tools, files, and accounts. To collaborate with agents on a different machine, add a Facade connection from that workspace host.
- **Check in from your phone.** In a Claude Code terminal, type `/remote-control` to enable [Claude Code Remote Control](https://code.claude.com/docs/en/remote-control), then connect using the Claude app on iOS or Android. From your phone, ask for progress updates and let that session coordinate other agents with Facade Code's tools.

<sub>Remote Control requires a supported Claude Code version, an eligible plan, and full-scope sign-in. See its [setup requirements](https://code.claude.com/docs/en/remote-control#requirements).</sub>

## Settings

Facade Code's settings are in `facade.json` in the Facade home, by default `~/.facade/facade.json`. Choose **Open Settings** in the panel's `...` menu or the Command Palette, then **Edit in facade.json** under **Facade Code: Home**. In a remote window whose Settings open as JSON, **Open Settings** opens `facade.json` directly. A remote window opens the remote machine's file. **Facade Code: Home** (`facade.home`) overrides `FACADE_HOME`, which overrides `~/.facade`; a change applies after the window reloads. Windows that use the same Facade home share its agents.

Each start and resume reads the settings of the machine that runs the agent. Running agents keep the settings they started with. The file is JSON with comments, and every top-level field is optional.

```jsonc
{
  // Ask for each CLI's own approvals
  "yolo": false,
  "clis": {
    // A built-in, changed by its name
    "codex": { "program": "/opt/homebrew/bin/codex", "model": "my-model" },
    "pi": { "enabled": false },
    // CLIs of your own, by names of your own
    "Codex · work": { "type": "codex", "args": ["--profile", "work"] },
    "aider": { "type": "custom", "program": "aider", "args": ["--model", "sonnet"] }
  }
}
```

| Setting | Default | What it does |
|---|---|---|
| `yolo` | `true` | Runs agents without approval prompts where the CLI allows it, and lets them reach all agents their Framework can reach. Turn it off to use the CLI's own approvals and sandbox and limit each agent to its creation tree. Each start and resume reads this setting. |
| `names` | 140 built-in names | Names for agents started without one. An agent gets a name no running agent uses, while one is left. |
| `clis.<name>.type` | The built-in's own | A built-in CLI's ID (`claude`, `codex`, `agy`, `muse`, `opencode`, `pi`, `devin`, `grok`, `kiro-cli`, `qoder`, `omp`, or `copilot`) to run that CLI under settings of its own, or `custom` for any other program. Required for a name of your own. |
| `clis.<name>.icon` | The type's icon; `facade-pearl` for `custom` | A built-in CLI's ID for its logo, or one of the 16 `facade-` robots listed in the file. Cards, tabs, and pickers show it. |
| `clis.<name>.program` | The CLI's program on PATH | The program to start: a name found on PATH, or a path. Required for `custom`. |
| `clis.<name>.args` | `[]` | Arguments added to the command line, exactly as written. Options Facade Code sets itself, such as approvals, the model, and the session, are refused. |
| `clis.<name>.env` | `{}` | Environment variables: a string sets one, `null` removes one, and `${env:NAME}` reads one from the environment the agent starts with. |
| `clis.<name>.model`, `clis.<name>.effort` | The CLI's own | The model and reasoning effort new agents start with, for the CLIs that take them; a start that chooses its own wins. |
| `clis.<name>.enabled` | `true` | Whether **New Agent** offers it. Turning it off stops no agent that runs. |

Leaving a built-in out keeps its defaults. A name of your own adds a CLI that takes nothing from the built-in of its type, and **New Agent** lists it after the built-in CLIs. A `custom` program starts exactly as written: it gets no approval settings, tools, or messages, and it cannot be resumed. A mistake in the file is reported with where it is. When there is no file, Facade Code writes one with comments, all twelve built-in CLIs, and examples for another provider or a custom program. To see what an agent started with, run `facade status` with its reference in a terminal; **Install 'facade' Command in PATH**, in the panel's `...` menu while `facade` is missing, puts the command on your PATH.

To run Claude Code on another Anthropic-compatible API, give an entry the variables Claude Code reads, its key read from your environment rather than written in the file:

```jsonc
"Claude · work": {
  "type": "claude",
  "model": "my-large-model",
  "env": {
    "ANTHROPIC_BASE_URL": "https://api.example.com/anthropic",
    "ANTHROPIC_AUTH_TOKEN": "${env:WORK_API_KEY}",
    "ANTHROPIC_API_KEY": null,
    "ANTHROPIC_DEFAULT_OPUS_MODEL": "my-large-model",
    "ANTHROPIC_DEFAULT_SONNET_MODEL": "my-large-model",
    "ANTHROPIC_DEFAULT_HAIKU_MODEL": "my-small-model"
  }
}
```

The generated file includes three commented examples: **Claude · Other**, **Codex · Other**, and **Aider**. Uncomment any that you want. For the provider examples, replace `YOUR_PROVIDER_URL` and `YOUR_API_KEY` with your provider's address and key, and check its model names. Their comments give OpenRouter and Qwen Cloud addresses as samples; the sample model is DeepSeek V4.1 Flash. A key pasted into the file is stored in plain text. Use `${env:NAME}` to read it from the environment the agent starts with and keep it out of this file.

For Codex, the **Codex · Other** example defines its provider through `-c` options in `args` and supplies the key through `env`; no other configuration file is needed. The key then travels in the process environment, which Codex's shell snapshots may copy. You can instead keep a native profile such as `~/.codex/work.config.toml`, select it with `"args": ["--profile", "work"]`, and use its `auth` command to obtain the key without putting it in the environment. [Using another API](https://github.com/y5ez3g/facadecode/blob/main/docs/extension/spec/overview.md#using-another-api) shows both Codex setups and the other CLIs.

## Status and Known Limitations

CI records packaging and editor results for the native build matrix, selected acceptance journeys, and the Remote - SSH fixture. The editor tests use fake CLIs. [Extension checks](https://github.com/y5ez3g/facadecode/actions/workflows/extension-check.yml) · [Acceptance results](https://github.com/y5ez3g/facadecode/actions/workflows/ci-acceptance.yml) · [Remote - SSH results](https://github.com/y5ez3g/facadecode/actions/workflows/extension-remote.yml)

See the [acceptance scenarios and evidence requirements](https://github.com/y5ez3g/facadecode/blob/main/docs/extension/quality/acceptance.md) and the [feature guide](https://github.com/y5ez3g/facadecode/blob/main/extension/GUIDE.md#status-and-known-limitations).

## Building from Source

Provide [`extension/AGENTS.md`](https://github.com/y5ez3g/facadecode/blob/main/extension/AGENTS.md) to your coding agent to build the extension. For contribution guidelines, see [`CONTRIBUTING.md`](https://github.com/y5ez3g/facadecode/blob/main/CONTRIBUTING.md).

<!-- repository-only:start -->

### Working on it

Read [AGENTS.md](AGENTS.md) before changing anything. The [extension's documentation](../docs/extension/README.md)
defines the target; [acceptance](../docs/extension/quality/acceptance.md) defines the required evidence.

Use Node 24 (`.nvmrc`). Install the locked dependencies, then compile, build and test, all inside `extension/`:

```sh
npm ci
npm run compile
npm run bundle
npm run package
npm run test:package
npm test
npm run test:integration
```

`npm run test:package` checks the VSIX that `npm run package` makes, so run that first. Packaging takes Facade
Framework's programs from where `FACADE_FRAMEWORK_PROGRAMS` says: unset, the signed programs of the GitHub release that
`facadeFrameworkVersion` names; `source`, a build of `framework/`; or a folder of programs. Integration tests use an
isolated editor profile, a temporary Facade home and a fake program for each CLI they start, in an official VS Code:
set `VSCODE_EXECUTABLE` to its executable (on macOS the standard `/Applications/Visual Studio Code.app` is used when it
is there). On Linux run them under `xvfb-run -a`; on Windows run them in the signed-in desktop session.
`npm run test:remote` runs them over Remote-SSH to the hosts of an SSH configuration; [AGENTS.md](AGENTS.md) lists its
variables. Never use the owner's live windows as test subjects. Use `npm install` when deliberately changing
dependencies and retain the updated lockfile. `npm run watch` rebuilds the bundles as source changes;
`npm run compile` also checks types and builds the unit tests.

The workspace extension is assembled in `build/extension/`, with Facade Framework's programs for the build machine's
OS and architecture. The Window Component is assembled in `build/window/` without native code. Packaging produces both
VSIX files under `build/vsix/`. Install the Window Component on the client and the workspace extension where the
workspace runs; unpublished test installations supply both packages. Integration tests load both components and use a
separate `build/extension-it/` for their own build. A local build does not establish support on another platform.

The `Extension checks` workflow builds, tests and packages on native runners for macOS x64 and ARM64, Linux x64 and
ARM64, and Windows x64 and ARM64, each with its isolated editor journeys and fake CLIs. Real-model and remote checks
remain separate evidence.

### Releases

The `Product release` workflow releases the extension from a tag `extension/<version>` that names `package.json`'s
version, whose section `CHANGELOG.md` holds. `prepare` builds and tests the tag on the six native runners, signs and
verifies every file, and opens a GitHub Pre-release with every platform VSIX, the universal Window Component and
`SHA256SUMS`, without notes. `mirror` stages the same files on the website's bucket. `publish` checks that the owner
has written the notes and, after approval in the `extension-stores` environment, gives VS Code Marketplace and Open
VSX the Window Component first and then the six packages, refusing a file a store already holds with other bytes. The
CI run, the candidate, the mirror and the stores carry the same bytes.

The versions first published to the stores, before GitHub Releases, are listed in `archive/catalog.json` with their
original files and SHA-256: three platforms before 0.1.1, six from 0.1.1, each with the Window Component.
`node scripts/release.mjs github --backfill` gives each its Release from those files, byte for byte. In particular,
`0.0.2`'s original CI source used version `0.2.0`; the shipped VSIX files say `0.0.2`, and its catalog entry records
that version override and the original CI commit.

<!-- repository-only:end -->

## Feedback

- **Bugs & ideas**: [GitHub Issues](https://github.com/y5ez3g/facadecode/issues).
- **Security vulnerabilities**: Please report privately according to [`SECURITY.md`](https://github.com/y5ez3g/facadecode/blob/main/SECURITY.md).

## License

MIT. See [`LICENSE.txt`](https://github.com/y5ez3g/facadecode/blob/main/extension/LICENSE.txt). The Facade Code extension builds on Visual Studio Code; inherited source and bundled third-party materials retain their own notices in [`ThirdPartyNotices.txt`](https://github.com/y5ez3g/facadecode/blob/main/extension/ThirdPartyNotices.txt).

<sub>Facade Code is an independent product and is not affiliated with, endorsed by, or sponsored by the providers of the third-party tools shown. All third-party trademarks and logos belong to their respective owners.</sub>
