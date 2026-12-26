# Overview

## Guide

Facade Extension is VS Code's entry point to [Facade Framework](../../framework/spec/overview.md): VS Code's UI for
it, with very little logic of its own. From the editor, a person starts coding CLIs such as Claude Code and Codex as
agents, sees what each agent is doing, opens its terminal in an editor tab and picks its work up later. Facade
Framework, which the extension carries, does everything else, and the extension shows its answers and its words. This
page says what the extension is and what it specifies, who owns what, the principles that decide its behavior, how
remote windows work, which editors it supports and what it does not do. It ends with how to use another API for a
CLI. The other documents specify each part; the [glossary](../glossary.md) gives one word for each thing.

```mermaid
flowchart LR
    P["person"] --> W["VS Code window:<br/>panel, pickers, agent tabs"]
    W --- X["Facade Extension, in the<br/>workspace's extension host"]
    C["Window Component,<br/>where the window is"] -->|"window identity,<br/>stale agent tabs"| X
    X -->|Daemon API| F["Facade Framework of that<br/>machine's Facade home"]
    S["Shell: facade"] --> F
    M["agents and apps:<br/>facade-mcp"] --> F
    F -->|"starts, holds, types into"| L["coding CLIs"]
    F <-->|SSH| G["Facade Framework<br/>on another machine"]
```

### Rules

**What it is**

1. **EXT-1** Facade Extension is VS Code's UI for Facade Framework, with very little logic of its own: from it a
   person starts agents, sees their state, opens their terminals and resumes their work. It runs no CLI itself; every
   start, stop, rename and resume goes to Facade Framework, and the extension shows Facade Framework's answers and
   words.
2. **EXT-2** Facade Extension specifies only what VS Code adds: its views, pickers, commands, settings, editor
   terminals and tabs, the VS Code workspace with its Auto and its Pins, the Window Component, packaging - each
   package carries the Facade Framework programs of its platform ([WIN-2](window.md)) - and the one-time upgrade from
   0.1.5. Among them are the CLIs' icons, whose images the extension carries ([VIEW-15](panel.md),
   [TAB-13](terminals.md)); the summary of a 🔔 result on a card ([VIEW-30](panel.md)); VS Code's editing help for
   `facade.json` ([CMD-14](interfaces/commands.md)); the window's Facade home, by which it reaches Facade Framework
   ([WIN-4](window.md)); and Install 'facade' Command in PATH ([TAB-42](terminals.md)). Everything about agents,
   machines, CLIs, sessions, names, messages, the meaning of `facade.json`, installs and states is Facade Framework's,
   and the extension's documents cite its rules for it.
3. **EXT-3** A window uses the Facade home that Shell and the MCP entry point use
   ([OVR-6](../../framework/spec/overview.md)), so `facade list` in its terminals and every agent's `list_agents` see
   the agents its panel shows. [WIN-4](window.md) says which home a window takes.

**Who owns what**

4. **EXT-4** Facade Framework owns the agents: their processes and terminals, records, sessions, messages, machines and
   the settings file ([who owns what](../../framework/spec/overview.md#who-owns-what)). Facade Extension owns the
   editor's side: the panel, the pickers, the agent tabs, and the workspace's agents and Pins
   ([AGENT-1](workspace-agents.md), [AGENT-17](workspace-agents.md)).
5. **EXT-5** Facade Extension has two parts, installed together. The workspace extension runs in the window's
   workspace extension host and does the work. The Window Component runs where the window is: it gives the window its
   identity and closes stale agent tabs ([WIN-31](window.md), [WIN-34](window.md)).

**Remote windows**

6. **EXT-6** In a remote window - Remote-SSH, WSL or a dev container - the workspace extension runs on the remote
   machine and uses that machine's Facade Framework and Facade home; its agents run there.

**Principles**

7. **EXT-7** Native controls. The extension uses VS Code's own controls: Quick Pick for choices, Input Box for names,
   editor terminals for the CLIs, the editor's menus, view progress, notifications and dialogs. Its panel page holds
   only the cards, their details and the empty and failure pages ([VIEW-6](panel.md)).
8. **EXT-8** A quiet panel. The cards say each agent's state ([VIEW-23](panel.md), [VIEW-25](panel.md)), and the
   activity bar counts the shown agents that require attention or have an error ([VIEW-5](panel.md)). No notification
   reports a routine change, and there is no attention queue.
9. **EXT-9** Every machine, one place to work. The agents and locations of every machine Facade Framework reaches
   come through the same panel, pickers and agent tabs as this machine's, with no view or window per machine.
10. **EXT-10** One notification presentation. Every notification is one line of at most 300 characters, cut with
    `…`. A long reason leaves room for the final instruction. Links and commands in the text are inert.
11. **EXT-11** A notification offers only the actions that resolve what it reports, and dismissing it changes
    nothing.
12. **EXT-12** The words a person sees call the product `Facade Code`, and name Facade Framework or Facade Extension
    only where the person needs to know which part, as for a version, an update, a reinstall or a failed start of Facade
    Framework's program. Commands, titles and buttons are in Title Case, with `...` where another choice follows.
13. **EXT-13** An operation failure identifies the action, target and reason in its first sentence. Its second sentence gives the next step. A specific remedy supplied by the failure takes precedence.
14. **EXT-14** Words a person sees never name internal parts, and product and CLI names are never translated. A
    translation follows its own language's grammar and says what the English says, placeholders and outcome alike.

**The copy's style**

22. **EXT-22** The words are neutral and say only what is known: a state or need says `required`, a result says what
    happened, and no text personifies, narrates or guesses. The English uses the serial comma and direct imperative
    hints, with no I, we or contraction.

**Supported editors**

15. **EXT-15** Facade Extension needs VS Code 1.105 or later, and it is supported on the editors and platforms that
    acceptance has verified.
16. **EXT-16** It does not run in Restricted Mode, in a virtual workspace or in a browser-only editor such as
    vscode.dev, and adds no approvals of its own: YOLO ([SEC-1](../../framework/spec/security.md)) and each CLI's own
    approvals decide what an agent may do.

**What it does not do**

17. **EXT-17** It runs no Git. Facade Framework reads the locations, and makes a worktree when a start asks for one
    ([LIFE-34](../../framework/spec/lifecycle.md)).
18. **EXT-18** It deletes none of the person's work: no folder, worktree, branch or session.
19. **EXT-19** It serves no MCP tools and sends or shows no messages between agents.
20. **EXT-20** It configures no CLI: it has no CLI, model, provider or key settings, adds no CLI argument and writes
    nothing into a CLI's configuration.
21. **EXT-21** It sends nothing off the machine and collects no telemetry.

### Who owns what

| Responsibility | Who owns it |
| --- | --- |
| Models, sign-in, tools and session contents | The CLI |
| CLI installation, accounts, project files and SSH access | You |
| Commits, merges, reviews, branches and worktree removal | Your Git tools. Facade Framework makes a worktree when a start asks for one |
| Agents: processes, terminals, records, sessions, messages and machines | Facade Framework ([who owns what](../../framework/spec/overview.md#who-owns-what)) |
| The settings file, `facade.json`, and how each CLI starts | Facade Framework ([settings](../../framework/spec/interfaces/settings.md)) |
| The panel, the pickers and the agent tabs | Facade Extension |
| The workspace's agents and Pins, the panel's order, filter and selection | Facade Extension, in the workspace ([AGENT-1](workspace-agents.md), [DATA-4](interfaces/storage.md), [DATA-7](interfaces/storage.md)) |
| A window's identity and closing its stale agent tabs | The Window Component ([WIN-31](window.md), [WIN-34](window.md)) |

A window holds one connection to the Facade Framework of its Facade home ([WIN-10](window.md)), the one its terminals'
`facade` reaches too ([TAB-39](terminals.md)). Closing or reloading the window applies its configured stop scope ([WIN-21](window.md)).

### Remote windows

The workspace extension runs where the workspace's extension host runs, as VS Code places a workspace extension. In a
Remote-SSH window that is the remote computer: the panel shows the agents of that computer's Facade home, New Agent
starts them there, and their CLIs run there. A window opened in WSL or in a dev container works the same way there.
Reaching another machine is Facade Framework's ([NET-33](../../framework/spec/network.md)); Manage Machines runs
Shell's `facade machine add` for it ([PICK-49](pickers.md)).

The Window Component always runs on the person's own computer, even for a remote window. It knows the window across
reloads and closes agent tabs that an earlier extension host left behind ([WIN-31](window.md), [WIN-34](window.md)).

### Native controls

| Need | Control |
| --- | --- |
| Choose a CLI, a location, a filter, an agent to resume or go to, a machine | Quick Pick ([pickers](pickers.md)) |
| Type a name, a path or a branch | Input Box, its problems shown under the field |
| Work with an agent | An editor terminal tab, an Attach of the agent ([TAB-1](terminals.md), [TAB-20](terminals.md)) |
| See the agents | The panel: one webview view in its own activity-bar container ([VIEW-1](panel.md)) |
| Act on a card | The card's buttons and its native menu ([VIEW-19](panel.md), [VIEW-44](panel.md)) |
| Wait for the first list | The view's own progress bar ([VIEW-4](panel.md)) |
| Learn of a failure | A notification (EXT-10, EXT-11) |
| Confirm a change to the person's machine | A modal dialog: Install 'facade' Command in PATH ([TAB-42](terminals.md)) and removing a machine's connection ([PICK-52](pickers.md)) |

The page has no popover of its own and no chat box. One look needs more than the public API: Filter Agents and New
Agent's Location step hide the select-all box and show their counts as badges through the Quick Pick's internal
update, and fall back to plain descriptions without it ([PICK-8](pickers.md), [DEV-2](../islands/engineering.md)).

### A quiet panel

The panel says what each agent is doing without asking for attention. A card's dot and second line give its state
([VIEW-23](panel.md), [VIEW-25](panel.md)), and the activity bar's badge counts the shown cards whose dot is yellow or
red ([VIEW-5](panel.md)): a count, not a queue. Nothing is notified when a turn ends, an agent goes idle, a helper ends,
or a CLI asks for sign-in or permission: the card and the terminal show it. There is no "next agent needing attention"
command and no seen or unseen state. No notification reports progress, success or a copy.

These are all the notifications the extension shows:

| Notification | Kind | Actions | Owner |
| --- | --- | --- | --- |
| An action failed. The notification names the action, target, reason and next step (EXT-13). | Error | `Edit in facade.json` where the settings file caused it | [WIN-19](window.md) |
| An agent ended unexpectedly. The notification gives the available reason and names the applicable buttons. | Error | `Resume` where it has a session, `View Output` | [AGENT-15](workspace-agents.md) |
| A pinned agent could not be resumed. The notification gives its name, the reason and the next step. | Error | `Unpin` | [AGENT-28](workspace-agents.md) |
| A Pin's saved session is gone: `Facade Code unpinned {0} because its saved session is no longer available. Start a new agent.` | Information | - | [AGENT-29](workspace-agents.md) |
| Facade Framework could not start, or the Windows Security block | Error | `Reload Window` where a reload helps, `Show Log`, `Open Settings`, `Learn More`, as the failure needs | [WIN-15 to WIN-17](window.md) |
| Agent updates stopped: `Facade Code stopped receiving agent updates: {0}. Open Output and select Facade Code for details.` | Error | - | [WIN-20](window.md) |
| The Facade home changed: `The "facade.home" setting changed. Select Reload Window to apply the change.` | Information | `Reload Window` | [WIN-8](window.md) |
| The first incompatible upgrade from 0.1.5 introduces the Rust engine once per Facade home. | Information | `Learn More` | [WIN-29](window.md) |
| Install 'facade' Command in PATH failed | Error | - | [TAB-42](terminals.md) |

### Notifications

Every notification goes through one presentation (`extension/vscode/src/host/notify.ts`). Its text is one line: line breaks
and runs of spaces become one space. It shows at most 300 characters, counted as Unicode code points; a longer text
keeps its first 299 and ends with `…`. A Markdown link or a `command:`, `vscode:` or `vscode-insiders:` URI in it,
from a name, a path or a CLI's words, is broken with an invisible space so that it can never act. The extension uses
error and informational notifications.

A notification offers only what can resolve its problem, and nothing else: no Retry, no Show, no generic Learn More.
Dismissing it changes no agent and no operation.

| Action | Offered where |
| --- | --- |
| `Reload Window` | A reload resolves it: a changed Facade home, a startup failure a reload can fix |
| `Show Log` | Facade Framework could not start |
| `Open Settings` | `Facade Code: Home` cannot be used ([CMD-10](interfaces/commands.md)) |
| `Edit in facade.json` | The settings file caused the failure ([CMD-11](interfaces/commands.md)) |
| `Learn More` | Windows Security blocked Facade Framework; the upgrade from 0.1.5 |
| `Unpin` | A Pin cannot be resumed |
| `Resume`, `View Output` | An agent ended unexpectedly |

### Words

The extension's activity-bar container, its view, its Output log, its command category and its settings section are all
`Facade Code`. Its store listing is `Facade Code: Your Minimalist Agent Panel`, described as `Run Claude Code, Codex,
and other coding agents in terminals alongside your files.` The Window Component is `Facade Code Window Component`,
described as `Facade Code uses this component to manage agent terminals.` A command has the same title in the Command
Palette, the menus, the buttons and the settings that name it ([CMD-1](interfaces/commands.md)).

Commands, titles and buttons are in Title Case; a command or row that asks for another choice ends with `...`.
Sentences, states and placeholders are in sentence case. Sentences in notifications end with a period; placeholders
and input problems do not. One item takes the singular.

The words are neutral and never personified (EXT-22). A state or need says `required`: `Action required`,
`Action required`, `Sign-in required`. So Facade Framework's `waiting_for_you` is `Action required` on a card,
its second line says `Action required: {0}`, the badge's tooltip says `1 agent requires attention`, and nothing says
"Waiting for you" or "needs you". A 🔔 result's summary says a state or a completed event, such as
`{0} requires attention` or `{0} stopped`, never what an agent "waits for". The words claim only what is known:
input that was sent is never "read", a CLI that has only gone quiet is never "done" (Done is a turn's end,
[VIEW-24](panel.md)), and a lost connection never "exited". An unreadable file shows the underlying reason. A file with invalid contents is described as having an invalid format. The shortest words that say it win.

The English uses the serial comma (a, b, and c) and gives its hints as direct imperatives. A Quick Pick's placeholder
says what choosing does, as in `Select a CLI to start an agent`, or why there is nothing to
choose. An Input Box has no prompt: its words are its placeholder, which shows while the box is empty. A short
status may drop its article, as in `Status unavailable: Check the terminal`. No text says I or we, and none uses a
contraction.

An operation failure starts with `Facade Code could not {action} {target}: {reason}.` A second sentence tells the person how to continue.

| Part | Written |
| --- | --- |
| `{target}` | An agent's name without quotes; `{name} · {reference}` where another agent has the same name; its CLI's name, such as `Claude Code`, where it has no name; a machine's or a file's name |
| `{reason}`, from Facade Framework | Its English as it gave it, its closing period removed, never translated |
| `{reason}`, the extension's own | In the person's language, in lower case, with no second negative: `unable to reach {0}` ([CALL-13](interfaces/framework.md)) |

The reason reads as part of the sentence, and a window that cannot start says only the innermost reason, not each
step that failed around it ([WIN-15](window.md)).

The words a person sees never name internal parts: daemon, socket, PID, session ID, run, Attach, an operation's name
such as `agent.rename`, MCP server, adapter, route or protocol. Facade Framework, Facade Extension, Facade Code, CLI,
YOLO and each CLI's name stay as they are in every language, and so do Pin, Unpin and Resume;
[DEV-20](../islands/engineering.md) owns the translations. A translation follows its own language's grammar, keeps
every placeholder ([DEV-19](../islands/engineering.md) checks them) and says the same outcome as the English, known
or uncertain: `Facade Code did not confirm the agent stopped` never becomes "the agent did not stop". A CLI's own
messages stay in its language. The log is in English.

### Supported editors

Facade Extension declares VS Code 1.105 as its minimum, in both parts. Packages exist for macOS (x64 and Apple silicon),
Linux (x64 and ARM64) and Windows (x64 and ARM64), each carrying that platform's Facade Framework programs
([DEV-12](../islands/engineering.md)). Support is claimed only for the editors and platforms that
[acceptance](../quality/acceptance.md) has verified, local, Remote-SSH, WSL and dev containers among them; an editor
built on VS Code is supported once acceptance has run on it. Besides VS Code, the owner checks Antigravity, Devin,
Grok Build, Kiro and Qoder by hand, each with its chat working with the agents, and the READMEs list them as tested.

The extension does not run in Restricted Mode or in a virtual workspace: agents work in real folders the person
trusts. Nor does it run in a browser-only editor such as vscode.dev: neither part has a `browser` entry point, and the
extension starts Facade Framework's programs and connects to them, which a browser cannot. It adds no approvals,
sandbox or prompts of its own: what an agent may do is YOLO's ([SEC-1](../../framework/spec/security.md),
[SEC-2](../../framework/spec/security.md)) and its CLI's.

### Using another API

Facade Extension has no settings for CLIs, providers or keys. To run a CLI against another API, add an entry for it to
`facade.json`, under a name of your own and with the CLI's `type`, holding the variables and arguments the CLI reads as
its own configuration. How Facade Framework reads an entry is its
[settings](../../framework/spec/interfaces/settings.md) ([SET-6](../../framework/spec/interfaces/settings.md),
[SET-10 to SET-12](../../framework/spec/interfaces/settings.md)). New Agent lists the entry beside the built-in CLIs
([PICK-18](pickers.md)), and Edit in facade.json opens the file ([CMD-11](interfaces/commands.md)); Facade Framework's
template there holds the commented examples `Claude · Other`, `Codex · Other` and `Aider`.

A key written in the file is stored there in plain text; `${env:NAME}` keeps it out
([SET-10](../../framework/spec/interfaces/settings.md)). A start from this window on this machine comes with the
editor's terminal environment ([TAB-39](terminals.md)).

**Claude Code** speaks only Anthropic's API, so the service needs an Anthropic-compatible address:

```json
{
  "clis": {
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
  }
}
```

| Value | Why |
| --- | --- |
| `model` | The model the agent starts with ([SET-12](../../framework/spec/interfaces/settings.md)) |
| `ANTHROPIC_BASE_URL` | The service's Anthropic-compatible address |
| `ANTHROPIC_AUTH_TOKEN` | The service's key, here read from `WORK_API_KEY` |
| `ANTHROPIC_API_KEY: null` | Removes an Anthropic key set elsewhere, so Claude Code neither uses it nor sends it to the service |
| The three default-model variables | Claude Code asks for models in three tiers; each must name a model the service has |

For a model Claude Code does not know, the template's `Claude · Other` also sets `CLAUDE_CODE_MAX_CONTEXT_TOKENS` to
the model's context window; set it again when you change models. How a `--settings` of your own in `args` joins
Facade Framework's is [START-25](../../framework/spec/startup.md)'s.

**Codex** chooses where requests go through a model provider, which the service must serve with the OpenAI Responses
API. An entry can define one in its arguments, as the template's `Codex · Other` does, with no other file:

```json
{
  "clis": {
    "Codex · Other": {
      "type": "codex",
      "model": "my-model",
      "args": [
        "-c", "model_provider=provider",
        "-c", "model_context_window=1000000",
        "-c", "model_providers.provider.name=Provider",
        "-c", "model_providers.provider.base_url=https://api.example.com/v1",
        "-c", "model_providers.provider.wire_api=responses",
        "-c", "model_providers.provider.env_key=PROVIDER_API_KEY"
      ],
      "env": { "PROVIDER_API_KEY": "${env:WORK_API_KEY}" }
    }
  }
}
```

| Option | What it does |
| --- | --- |
| `model_provider=provider` | Selects the provider the next options define; `provider` is only its name |
| `model_context_window` | The model's context window in tokens; set it to your model's |
| `model_providers.provider.name` | The provider's display name |
| `model_providers.provider.base_url` | The service's OpenAI-compatible address |
| `model_providers.provider.wire_api=responses` | The Responses API format |
| `model_providers.provider.env_key` | The variable Codex reads the key from: its name, never its value, is in the arguments |

These options apply to this entry's agents alone; nothing is written to Codex's configuration. With `env_key` the key
is in the agent's environment, where Codex's shell snapshots may copy it. A Codex profile whose provider runs a
command for its key keeps it out of the environment instead:

```json
{ "clis": { "Codex · work": { "type": "codex", "args": ["--profile", "work"] } } }
```

The profile is Codex's own file `work.config.toml` in its home folder, `~/.codex` by default:

```toml
model_provider = "work"
model = "my-model"

[model_providers.work]
name = "Work API"
base_url = "https://api.example.com/v1"
wire_api = "responses"

[model_providers.work.auth]
command = "cat"
args = ["/absolute/path/to/private-key-file"]
```

The command prints the key; `cat` works on macOS and Linux, and Windows needs a command of its own. Codex refuses
`auth` together with `env_key`, `experimental_bearer_token` or `requires_openai_auth` in one provider. A key file the
command reads is still readable by the agent.

**Other CLIs** keep their own provider settings, sign-in and prompts:

| Type | Where another API is set | In the entry |
| --- | --- | --- |
| `agy` | Antigravity's own sign-in and settings | `"args": ["--settings", "/path/to/agy-settings.json"]`, merged with Facade Framework's ([START-28](../../framework/spec/startup.md)) |
| `muse` | `--base-url` for the provider's address; `muse auth` stores the key | `"args": ["--base-url", "https://api.example.com/v1"]` |
| `pi` | The provider's key variable and a `provider/model` model | `"model": "openrouter/my-model", "env": {"OPENROUTER_API_KEY": "${env:WORK_API_KEY}"}` |
| `opencode` | OpenCode's own `opencode.json`, or `OPENCODE_CONFIG` | `"env": {"OPENCODE_CONFIG": "/path/to/opencode.json"}` |
| `custom` | The program's own arguments and environment | `"args": ["--config", "/path/to/program.json"]` |

Which arguments an entry may hold is [SET-11](../../framework/spec/interfaces/settings.md)'s: give a model as
`model`, not as an option of the CLI's.

### Scenarios

- You open a folder and choose New Agent..., then Codex. The agent starts in Facade Framework, its card appears and
  its terminal opens in an editor tab. `facade list` in the editor's terminal shows the same agent.
- You close a window after starting two agents. By default, the window stops both agents and their descendants. With Keep all agents running selected, both continue.
- You open a Remote-SSH window on `devbox`. The panel shows `devbox`'s agents, and New Agent starts its CLIs there.
- An agent finishes its turn while you look at another tab. No notification appears: its card says Done.
- You pin an agent and the disk is full. You see `Facade Code could not pin Ada: the disk is full. Fix the reported problem and try again.`, and no Retry.
- You stop an agent that worked in a worktree. The worktree and its branch stay; remove them with Git when you are
  done.
- You add `Claude · work` with another provider's address. New Agent lists `Claude · work` beside `Claude Code`, and
  its agents use that provider; your other Claude Code agents do not.

### Why it works this way

- **One product runs agents.** Shell, agents and the editor reach the same agents with the same rules, because only
  Facade Framework runs them. The extension stays an editor layer, so a fix in Facade Framework reaches every entry
  point at once.
- **Native controls** look, search and answer keys as the rest of VS Code does, follow the person's theme, language
  and accessibility settings, and need no new habits. VS Code's
  [UX guidelines](https://code.visualstudio.com/api/ux-guidelines/overview) ask extensions for the same.
- **A quiet panel** keeps attention on the work: an agent that needs the person shows it on its card and in the
  badge, and a notification is kept for what the person must act on.
- **One presentation** gives every notification the same length, the same way out and the same safety: text from a
  CLI, a name or a path can never become a link or a command.
- **The extension's own words follow the person's language; Facade Framework's stay its English.** Translating
  Facade Framework's reasons would mean changing Facade Framework, and the extension is a layer over it.
- **Neutral words claim no more than is known.** A CLI that has gone quiet may still be thinking, and a lost
  connection may come back: a card that said "done" or "exited" would send the person the wrong way.
- **No Git, no deletion, no CLI configuration.** The person's Git tools, their CLI's own configuration and Facade
  Framework already own these, and a second owner would disagree with the first sooner or later.

### Not done

- No agent runs inside the extension, and no CLI is started, wired or configured by it.
- No Git command, Git setting or Git extension API; no worktree or branch made but by a start
  ([LIFE-34](../../framework/spec/lifecycle.md)), and none removed.
- No deletion of folders, worktrees, branches, sessions or records Facade Framework keeps.
- No MCP tools, no messages, no message notifications: agents use Facade Framework's MCP entry point
  ([MCP-3](../../framework/spec/interfaces/mcp.md)) and people Shell's `facade send`
  ([SHELL-17](../../framework/spec/interfaces/shell.md)).
- No settings for CLIs, models, providers, keys, waits, tools or worktrees: the settings are `facade.home`, `facade.agentListStyle`, `facade.groupAgentsByFolder` and `facade.stopAgentsOnWindowClose`
  ([CMD-13](interfaces/commands.md)).
- No telemetry, no upload and no account.
- No Restricted Mode, virtual workspaces or browser-only editors, and no approvals or sandbox of its own.

## Reference

### Rules

| ID | Rule (EARS, RFC 2119) | Implementation | Test | Status |
| --- | --- | --- | --- | --- |
| EXT-1 | THE extension MUST start, stop, rename and resume agents only through Facade Framework's Daemon API, MUST NOT start a CLI itself, AND MUST show Facade Framework's answers and words for what it does. | `extension/vscode/src/host/framework/index.ts` `activateFramework`; `extension/vscode/src/host/framework/agents.ts` `FrameworkAgents` | `extension/vscode/scripts/package.test.mjs` `the workspace host, UI host and page bundle no retired execution engine` | implemented |
| EXT-2 | THE extension MUST add only what VS Code needs - views, pickers, commands, settings, editor terminals and tabs, the workspace with its Auto and its Pins, the Window Component, packaging and the upgrade from 0.1.5, with the CLIs' icons, a 🔔 result's summary on a card, the editing help for `facade.json`, the window's Facade home and Install 'facade' Command in PATH among them - AND MUST take everything about agents, machines, CLIs, sessions, names, messages, `facade.json`'s meaning, installs and states from Facade Framework; THE package for a platform MUST carry that platform's Facade Framework programs of the version `facadeFrameworkVersion` declares. | `extension/vscode/package.json` `facadeFrameworkVersion`; `extension/scripts/framework.mjs` `stageFramework`; what VS Code adds is each page's rules | `extension/vscode/scripts/package.test.mjs` `the packaged workspace extension carries its declared Framework build for this host`, `a package carries framework's programs, executable on Unix, static on Linux, and with ConPTY on Windows…` | implemented |
| EXT-3 | THE extension MUST use, for Facade Framework and for its terminals' `facade`, the Facade home that Shell and the MCP entry point select (OVR-6), as WIN-4 resolves it. | `extension/vscode/src/host/home.ts` `useFacadeHome`; `extension/vscode/src/record/paths.ts` `facadeRoot` | `extension/vscode/src/test/host.activation.test.ts` `Facade Extension: Home that the person set is this window's Facade home before anything reads it…` | implemented |
| EXT-4 | THE extension MUST take every agent's facts from Facade Framework AND MUST keep for itself only the editor's state: the workspace's agents and Pins, the panel's preferences and the agent tabs' placement. | `extension/vscode/src/host/framework/agents.ts` `FrameworkAgents`; `extension/vscode/src/host/framework/workspace.ts` `openFrameworkWorkspace` | none | implemented |
| EXT-5 | THE workspace extension MUST run in the workspace's extension host (`extensionKind` `workspace`) AND THE Window Component where the window is (`extensionKind` `ui`), each installing the other (`extensionPack`). | `extension/vscode/package.json` `extensionKind`, `extensionPack`; `extension/vscode/window/package.json` `extensionKind`, `extensionPack` | `extension/vscode/scripts/package.test.mjs` `the packaged window dependency runs locally, exports no API and contains no native backend or test driver` | implemented |
| EXT-6 | WHILE a window is remote, THE workspace extension MUST run on the remote machine AND MUST use that machine's Facade Framework and Facade home. | `extension/vscode/package.json` `extensionKind`; `extension/vscode/src/host/framework/index.ts` `activateFramework` | `extension/vscode/src/test/integration/remote.ts` scenario `ssh` (integration) | implemented |
| EXT-7 | THE extension MUST use VS Code's Quick Pick for choices, Input Box for typed text, editor terminals for the CLIs and the editor's own menus, view progress, notifications and dialogs, AND its panel page MUST hold only the cards, their details and the empty and failure pages; THE extension MUST NOT use an internal editor API but PICK-8's Quick Pick update. | `extension/vscode/src/ui/pickers/stepping.ts` `Flow`; `extension/vscode/src/ui/panel.ts` `PanelView`; `extension/vscode/package.json` `menus` | `extension/vscode/src/test/catalog.test.ts` `menus and their conditions are…` | implemented |
| EXT-8 | THE extension MUST NOT notify a turn's end, an idle agent, a helper's end, a sign-in or permission question, progress, success or a copy, AND MUST NOT keep an attention queue or offer a command to the next agent needing attention. | `extension/vscode/src/host/notify.ts` `showNotification` and its callers | `extension/vscode/src/test/catalog.test.ts` `every command has one catalog ID and its title in the Facade Code category…` (no `facade.nextAgent`) | implemented |
| EXT-9 | WHERE Facade Framework reaches another machine, THE extension MUST offer that machine's agents and locations through the same panel, pickers and agent tabs as this machine's, AND MUST NOT open a view or window per machine. | `extension/vscode/src/host/framework/agents.ts` `FrameworkAgents`; `extension/vscode/src/ui/pickers/location.ts` `byMachine` | `extension/vscode/src/test/commands.test.ts` `…a card's menu names its exact run, including same-numbered agents on two machines…` | implemented |
| EXT-10 | WHEN the extension shows a notification, THE text MUST be one line, with line breaks and runs of white space made one space, of at most 300 code points, a longer reason shortened with `…` while keeping the final instruction visible, AND every Markdown link and `command:`, `vscode:` or `vscode-insiders:` URI in it MUST be broken so that it cannot act; THE notification MUST use the severity of the notification table. | `extension/vscode/src/host/notify.ts` `notificationText`, `NOTIFICATION_LIMIT`, `showNotification` | `extension/vscode/src/test/host.human.test.ts` `…an error is one line with no Show, and Edit in facade.json only where the settings file caused it`; `…shortening a long reason preserves the final instruction and neutralizes links` | implemented |
| EXT-11 | WHEN the extension shows a notification, IT MUST offer only the actions that resolve what it reports, as the table under Notifications lists them, AND MUST NOT offer Retry or Show; WHEN the person dismisses it, THE extension MUST NOT change any agent or operation. | `extension/vscode/src/host/human.ts` `WindowHuman.error`; `extension/vscode/src/host/service.ts` `wordsOf`, `sayActivationFailed`; `extension/vscode/src/host/framework/agents.ts` `FrameworkAgents.reportCrash`, `FrameworkAgents.reportPinFailure` | `extension/vscode/src/test/host.human.test.ts` `…an error is one line with no Show, and Edit in facade.json only where the settings file caused it`; `extension/vscode/src/test/host.activation.test.ts` `a Facade Extension: Home that is no path starts nothing in this window…` | implemented |
| EXT-12 | THE words a person sees MUST call the product `Facade Code` - the display name `Facade Code: Your Minimalist Agent Panel`, and the activity-bar container, view, Output log, command category and settings section `Facade Code` - AND MUST name Facade Framework or Facade Extension only where the person needs to know which part, as for a version, an update, a reinstall or a failed start of Facade Framework's program; its commands, titles and buttons MUST be in Title Case, ending with `...` where another choice follows. | `extension/l10n/package.nls.json` `displayName`, `view.container`, `command.category`, `config.title`, `windowDisplayName`, `windowDescription`; `extension/vscode/src/extension.ts` `activate` | `extension/vscode/src/test/catalog.test.ts` `one view container and webview, startup activation, native New Agent and CLI icons…`, `every command has one catalog ID and its title in the Facade Code category…` | implemented |
| EXT-13 | WHEN an action of the person fails, THE extension MUST identify the action, target and reason in the first sentence and give the next step in a second sentence, preferring the failure’s specific remedy when available, the target being the agent's name, `{name} · {reference}` where the name repeats, or its CLI's name where it has none, AND the reason Facade Framework's English without its closing period, or the extension's own words in the person's language and in lower case, reading as part of the sentence. | `extension/vscode/src/ui/presentation.ts` `agentTarget`, `cliDisplayName`; `extension/vscode/src/base/errors.ts` `clauseOf`; `extension/vscode/src/ui/commands/agent.ts` `agentActions` | `extension/vscode/src/test/commands.test.ts` `…a Pin or Unpin from a card that fails says Could not pin {0}: {1}. or Could not unpin {0}: {1}.` | implemented |
| EXT-14 | THE words a person sees MUST NOT name internal parts (daemon, socket, PID, session ID, run, Attach, an operation's name), AND Facade Framework, Facade Extension, Facade Code, CLI, YOLO, each CLI's name, Pin, Unpin and Resume MUST stay as they are in every language; a translation MUST follow its language's grammar, keep the English's placeholders AND say the same outcome, known or uncertain. | `extension/l10n/` bundles; `extension/vscode/scripts/l10n.mjs` `check` | `extension/vscode/src/test/l10n.test.ts` `the product names, CLI, YOLO and the CLIs' names stay as they are in every language`, `…keys, placeholders and manifest strings complete in all languages`; the grammar and the outcome: none | implemented |
| EXT-15 | THE extension and the Window Component MUST declare VS Code 1.105 as their minimum (`engines.vscode` `^1.105.0`), AND support SHOULD be claimed only for an editor and platform that acceptance has verified. | `extension/vscode/package.json` `engines`; `extension/vscode/window/package.json` `engines` | none | implemented |
| EXT-16 | THE extension and the Window Component MUST declare no support for untrusted or virtual workspaces AND MUST have no `browser` entry point, so that neither runs in a browser-only editor such as vscode.dev; THE extension MUST NOT add approvals, a sandbox or prompts of its own to an agent's work. | `extension/vscode/package.json` `capabilities`, `main` and no `browser`; `extension/vscode/window/package.json` `capabilities`, `main` and no `browser` | none | implemented |
| EXT-17 | THE extension MUST NOT run Git, use VS Code's Git extension API or read a Git setting; IT MUST take locations from Facade Framework's `location.list` AND make a worktree only through a start's `worktree`. | `extension/vscode/src/host/framework/catalog.ts` `FrameworkLocations`; `extension/vscode/src/ui/pickers/newAgent.ts` `newAgent` | `extension/vscode/src/test/catalog.test.ts` `every command has one catalog ID and its title in the Facade Code category…` (no `facade.newWorktree`, no `deleteWorktree`) | implemented |
| EXT-18 | THE extension MUST NOT delete a folder, worktree, branch or session, AND Stop Agent MUST delete nothing. | `extension/vscode/src/host/framework/agents.ts` `FrameworkAgents.stopReference` | `extension/vscode/src/test/catalog.test.ts` `every command has one catalog ID and its title in the Facade Code category…` (no `facade.deleteAgent`, no `deleteWorktree`) | implemented |
| EXT-19 | THE extension MUST NOT serve MCP tools, AND MUST NOT send or show messages between agents. | `extension/vscode/src/host/framework/connection.ts` `connectFramework`: a Daemon API client alone | `extension/vscode/scripts/package.test.mjs` `the workspace host, UI host and page bundle no retired execution engine` | implemented |
| EXT-20 | THE extension MUST NOT contribute a setting for a CLI, model, provider or key, add an argument to a CLI or write into a CLI's configuration. | `extension/vscode/package.json` `contributes.configuration` | `extension/vscode/src/test/catalog.test.ts` `settings retain Facade Home, link to facade.json, and keep its schema…` | implemented |
| EXT-21 | THE extension MUST NOT send data off the machine but through Facade Framework, AND MUST NOT collect telemetry; IT MAY open a Learn More page of facadecode.com in the browser WHEN the person chooses it, in the language of the extension's words: the editor's where the extension carries a translation into it, and English otherwise. | `extension/vscode/src/host/service.ts` `WINDOWS_SECURITY_PAGE`; `extension/vscode/src/host/implementation.ts` `UPGRADE_PAGE`; `extension/vscode/src/host/notify.ts` `sitePage` | `extension/vscode/src/test/host.activation.test.ts` `a Windows block points Learn More to facadecode.com's Windows Security page…` | implemented |
| EXT-22 | THE words a person sees MUST be neutral AND MUST NOT personify an agent or the product: a state or need MUST say `required` (`Action required`, `Action required`, `Sign-in required`), never "Waiting for you" or "needs you", AND a 🔔 result's summary MUST say a state or a completed event (`{0} requires attention`, `{0} stopped`), never what an agent "waits for"; THE words MUST NOT call input that was sent "read", a CLI that is only quiet "done" or a lost connection "exited", AND MUST distinguish invalid file contents from a file system error; THE English MUST use the serial comma and direct imperative hints, MAY drop a short status's article, MUST NOT use the first person or a contraction, AND SHOULD use the shortest words that say it. | `extension/l10n/bundle.l10n.json`; `extension/l10n/package.nls.json`; `extension/vscode/src/ui/cardView.ts` `cardWords` | `extension/vscode/src/test/cardView.test.ts` `…what it requires says Action required and its CLI's words, else check terminal, whatever the kind of wait…`, `…a Facade result is worded from what Facade Framework's record says it reports, never from its text…`; the rest: none | implemented |

### Invariants

- Every agent the extension shows runs in Facade Framework; the extension holds no process of a CLI.
- A window, its terminals' `facade`, Shell and the MCP entry point of one Facade home see the same agents.
- Every notification passes through `showNotification`; none shows a live link or command from text it did not write.
- Nothing the extension does removes a person's folder, worktree, branch or session.
- The extension contributes `facade.home`, `facade.stopAgentsOnWindowClose`, `facade.agentListStyle` and `facade.groupAgentsByFolder` (CMD-13).

### Change guide

| To change | Touch | Run | Update |
| --- | --- | --- | --- |
| A principle on this page | The pages that apply it first; this page last | `npm run compile`, `npm test` | The owner decides first ([ENG-30](../../framework/islands/engineering.md)) |
| The notification presentation | `extension/vscode/src/host/notify.ts` | `npm test` (`host.human.test.ts`) | EXT-10, EXT-11 and the table of notifications |
| A word or name a person sees | `extension/l10n/package.nls.json`, the code's `vscode.l10n.t` texts | `node scripts/l10n.mjs export`, then `node scripts/l10n.mjs check`; `npm test` (`l10n.test.ts`) | EXT-12 to EXT-14, EXT-22; the glossary |
| The editors or platforms supported | `extension/vscode/package.json` and `extension/vscode/window/package.json` `engines`, `capabilities`; `extension/scripts/framework.mjs` | `npm run package`, `npm run test:package` | EXT-15, EXT-16; quality/acceptance |
| What another API needs | Facade Framework's template `framework/crates/base/src/texts/settings.jsonc` (a Framework change) | - | Using another API |

Run the commands from `extension/vscode/`.

### Pitfalls

- `vscode.window.showErrorMessage` or `showInformationMessage` called directly skips EXT-10's one line, its limit and
  its broken links. Only the two modal dialogs (TAB-42, PICK-52) call VS Code directly.
- A reason put into a failure sentence keeps its own closing period, and the sentence then ends with two, unless
  `clauseOf` (`extension/vscode/src/base/errors.ts`) removes it first. `openFailure` and `FrameworkAgents.reportPinFailure`
  (`extension/vscode/src/host/framework/agents.ts`) do not call it.
- `extension/vscode/src/extension.ts` `activate` still describes the panel as "a panel of this window's agents"; the panel
  shows every reachable machine's agents, Auto by default in a window with a folder (PICK-12).
- The extension's `l10n` bundles keep `Unpin`, `Resume` and the Pin commands' titles in English on purpose (EXT-14);
  a translation tool may "fix" them.
- The two Learn More pages (`WINDOWS_SECURITY_PAGE`, `UPGRADE_PAGE`) are facadecode.com's, and `sitePage` gives each in the
  language of the extension's words, so a new translation of the extension needs its pages on the site. They open in the
  browser only on the person's choice; any other request or page leaving the machine is a change to EXT-21.

### Inconsistencies and open questions

1. **Rules without a test.** EXT-4, EXT-15 and EXT-16 have none; EXT-6 only the remote integration runner.
   Parts without a test: EXT-14's grammar and outcome of a
   translation; EXT-22's words beyond a card's states and summaries, and its English form. Options: a unit test of
   `notificationText`; accept the gap for rules that state an absence or a style.
2. **The words test covers fewer names than EXT-14.** `extension/vscode/src/test/l10n.test.ts` `NAMES` lists Facade
   Code, Facade Framework, Facade Extension, CLI, YOLO and six CLIs; MCP, Devin, Grok Build, Kiro, Qoder, Oh My Pi and
   GitHub Copilot CLI are not checked. Options: add them; keep the list.
3. **Supported editors.** Only the official VS Code runs the integration suite (DEV-24). The owner tested
   Antigravity, Devin, Grok Build, Kiro and Qoder by hand for 0.1.6, their chats included, and no record keeps the
   versions checked. Options: keep; record each check by hand with the editor's version and platform.
4. **Using another API is about `facade.json`, Facade Framework's file.** No Framework page holds these examples yet;
   two of them are in its template. Options: keep them here, where the guide links them; move them to Facade
   Framework's [settings](../../framework/spec/interfaces/settings.md).
5. **A failure inside a failure.** A Pin or Unpin made while the workspace's roster has become unreadable says
   `Facade Code could not pin {0}: Facade Code could not read workspace agent records …`, a reason that is no clause (EXT-13):
   `extension/vscode/src/host/framework/workspace.ts` `FrameworkWorkspace.edit` throws the roster's own sentence, and the
   Pin's failure wraps it. Only a roster damaged while the window runs gets there; one damaged before stops the window
   ([WIN-16](window.md)). Options: keep, as rare; make the roster's failure a clause that gives the file's own reason.
