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

> Works with Claude Code, Codex, Antigravity, Muse Code, OpenCode, Pi, Devin, Grok Build, Kiro, Qoder, Oh My Pi, and GitHub Copilot CLI, and runs any other terminal program you add. For tested configurations and known limitations, see [Status and Known Limitations](https://github.com/y5ez3g/facadecode/blob/main/extension/GUIDE.md#status-and-known-limitations).

## Install

Install the **Facade Code** extension from the [Visual Studio Marketplace](https://marketplace.visualstudio.com/items?itemName=facade.facadecode) or [Open VSX](https://open-vsx.org/extension/facade/facadecode). VS Code installs the companion **Facade Code Window Component** with it. The Window Component always runs on your own computer, even for a remote window: it keeps each window's identity across reloads and closes agent tabs that an earlier extension host left behind.

Each package carries everything Facade Code needs; there is nothing else to install. Packages are available for macOS (Intel x64 and Apple silicon), Linux (x64 and ARM64), and Windows (x64 and ARM64). Facade Code needs VS Code 1.105 or later.

**Prerequisites**: Install and sign in to at least one supported CLI where your workspace runs: on your own computer for a local folder, or on the remote host for Remote - SSH. Git is needed only to start agents in new worktrees.

**Agents run without approval prompts by default.** `yolo` is on by default in Facade Code's [settings](#settings): agents run commands and change files without asking first, where their CLI allows it. Turn it off to restore each CLI's own approval prompts and sandbox; the change applies to agents started afterwards. A CLI that asks whether to trust a folder still asks in the terminal of an agent you start from VS Code: answer it there. With `yolo` on, agents can also find, message, stop, and type into every agent Facade Code can reach; with it off, only the agents of their own creation tree. `custom` programs start exactly as you wrote them, whatever `yolo` says.

## Quick Start

1. **Open a folder**: Open your project directory via **File > Open Folder...**.
2. **Start an agent**: Click **Facade Code** in the Activity Bar, select **New Agent...**, and choose an installed CLI. The agent opens in an editor terminal tab; type prompts as you would in any terminal.
3. **Add more**: Start more agents the same way. Click any card in the panel to open its terminal, or run **Go to Agent...** from the Command Palette to search by name.
4. **Let agents collaborate**: Instruct an agent in plain English, for example: "Start a Codex agent to write the tests, and have it message you when it is done."

## Agent Panel

**Your agents and your IDE, in the same window.**

The **Facade Code** panel in the Activity Bar shows the running agents. By default it shows this workspace's agents: those working in its folders, those it started and the helpers they started, and its pinned agents. Each card shows the agent's name, its CLI's icon, a dot that lights only when you may need to act, and a line saying what the agent is doing. Its ⓘ shows the agent's terminal title, its reference such as `a3@devbox`, when it started, and where it works.

- **Start where you want.** **New Agent...** lists the CLIs you can start. Choose **Location** to start in another folder, on another machine, or in a new Git worktree, and **Name** to name the agent.
- **Open and hide.** Click a card to open its terminal in an editor tab, or run **Go to Agent...** to search the running agents. Closing the tab only hides it: the agent keeps running, and its card opens the tab again. A card leaves the panel when its agent ends.
- **Rename, reorder, and stop.** A card's gear menu has **Rename Agent...**, **Move Up**, **Move Down**, and **Stop Agent**, which stops the agent at once and keeps its session for later.
- **Filter.** **Filter Agents...** shows **Auto**, the default; **All**, every running agent on every machine; or the locations you check.
- **Pin and resume.** **Pin Agent**, the card's pin button, or the tab's own pin keeps an agent on the workspace's list: when the workspace opens again, the agent is running again. **Resume Agent...** brings back an ended agent, or starts one from a session a CLI saved in your folders.
- **Keyboard shortcuts.** Every command can be bound in **Keyboard Shortcuts**. If your `keybindings.json` names commands of earlier versions, use `facade.stopAgent` for `facade.closeAgent`, `facade.resumeAgent` for `facade.history` and `facade.continueSession`, and `facade.goToAgent` for `facade.showActiveAgents`.

For details on cards, starting, pinning, resuming, and window reloads, see the [feature guide](https://github.com/y5ez3g/facadecode/blob/main/extension/GUIDE.md#one-panel-for-every-agent).

## Agent Use

**Let agents operate other agents, just like you.**

You do not need special commands to have agents collaborate: simply ask any agent in your own words. Facade Code gives every agent tools to find, start, and stop agents, send messages, read screens, and type.

- **Delegate tasks.** Tell an agent to start another agent for a specific task, for example: "Start a Codex agent in a new worktree to write tests, and message me when finished." The new agent appears in the panel without taking focus.
- **Work as a team.** Have one agent write code and another review the changes. When agents message each other, the text appears in the recipient's terminal marked with a 📨 icon.
- **Help stuck agents.** When an agent has waited for an answer for 30 seconds, the agent that started it gets a 🔔 notice. It can read the waiting agent's screen and type the answer, as you would.

For details on messages, notices, and helpers, see the [feature guide](https://github.com/y5ez3g/facadecode/blob/main/extension/GUIDE.md#a-team-that-works-together).

## Agent Mesh

**Connect agents across windows and machines.**

Every VS Code window on your computer that uses the same Facade home works with the same agents. Facade Code connects your machines over SSH, so the agents of other machines appear in the panel too, and you can start new ones there.

- **Work across windows.** Open project folders in separate VS Code windows. Each panel shows its own workspace's agents by default, and **All** shows every agent. With `yolo` on, agents in one window can see, message, and direct agents of any other; with it off, agents reach only their own creation tree.
- **Add machines.** Choose **Manage Machines...** in the panel's `...` menu to add a machine over SSH, sign in to it, rename it, or remove it. The machine needs no VS Code: Facade Framework, the part of Facade Code that runs agents, is installed there when needed. **New Agent...** can then start agents there, and their cards and terminals work as local ones do.
- **Connect over SSH.** In a [VS Code Remote SSH](https://code.visualstudio.com/docs/remote/ssh) window, Facade Code runs on the remote machine: agents run there, with its tools, files, and accounts.
- **Check in from your phone.** In a Claude Code terminal, type `/remote-control` to enable [Claude Code Remote Control](https://code.claude.com/docs/en/remote-control), then connect using the Claude app on iOS or Android. From your phone, ask for progress updates and let that session coordinate other agents with Facade Code's tools.

<sub>Remote Control requires a supported Claude Code version, an eligible plan, and full-scope sign-in. See its [setup requirements](https://code.claude.com/docs/en/remote-control#requirements).</sub>

## Settings

Facade Code's settings are in `facade.json` in the Facade home, by default `~/.facade/facade.json`. Choose **Open Settings** in the panel's `...` menu or the Command Palette, then **Edit in facade.json** under **Facade Code: Home**. In a remote window whose Settings open as JSON, **Open Settings** opens `facade.json` directly. A remote window opens the remote machine's file. **Facade Code: Home** (`facade.home`) overrides `FACADE_HOME`, which overrides `~/.facade`; a change applies after the window reloads. Windows that use the same Facade home share its agents.

Saved changes apply to agents started afterwards; running agents keep their settings. The file is JSON with comments, and every top-level field is optional:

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
| `yolo` | `true` | Runs agents without approval prompts where their CLI allows it, and lets agents reach every agent. Turn off to use each CLI's own approvals and sandbox, with agents reaching only their own creation tree. Applies to new agents only. |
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

For tested configurations and known limitations, see the [feature guide](https://github.com/y5ez3g/facadecode/blob/main/extension/GUIDE.md#status-and-known-limitations).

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
