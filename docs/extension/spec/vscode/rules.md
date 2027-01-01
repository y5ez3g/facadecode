# VS Code behavior

Use EXT for the responsibilities of the VS Code client. See [design](../design.md) for shared behavior,
[JetBrains](../jetbrains/rules.md) for the other client and [API setup](../overview.md#set-up-another-api) for provider settings.

## Rules

### What it is

| ID | Rule |
| --- | --- |
| EXT-1 | THE extension MUST start, stop, rename and resume agents only through Facade Framework's Daemon API, MUST NOT start a CLI itself, AND MUST show Facade Framework's answers and words for what it does. |
| EXT-2 | THE extension MUST add only what VS Code needs - views, pickers, commands, settings, editor terminals and tabs, the workspace with its Auto and its Pins, the Window Component, packaging and the upgrade from 0.1.5, with the CLIs' icons, the editing help for `facade.json`, the window's Facade home and Install 'facade' Command in PATH among them - AND MUST take everything about agents, machines, CLIs, sessions, names, messages, `facade.json`'s meaning, installs and states from Facade Framework; THE package for a platform MUST carry that platform's Facade Framework programs of the version `facadeFrameworkVersion` declares. |
| EXT-3 | THE extension MUST use, for Facade Framework and for its terminals' `facade`, the Facade home that Shell and the MCP entry point select (OVR-6), as WIN-4 resolves it. |

### Who owns what

| ID | Rule |
| --- | --- |
| EXT-4 | THE extension MUST take every agent's facts from Facade Framework AND MUST keep for itself only the editor's state: the workspace's agents and Pins, the panel's preferences and the agent tabs' placement. |
| EXT-5 | THE workspace extension MUST run in the workspace's extension host (`extensionKind` `workspace`) AND THE Window Component where the window is (`extensionKind` `ui`), each installing the other (`extensionPack`). |

### Remote windows

| ID | Rule |
| --- | --- |
| EXT-6 | WHILE a window is remote, THE workspace extension MUST run on the remote machine AND MUST use that machine's Facade Framework and Facade home. |

### Principles

| ID | Rule |
| --- | --- |
| EXT-7 | THE extension MUST use VS Code's Quick Pick for choices, Input Box for typed text, editor terminals for the CLIs and the editor's own menus, view progress, notifications and dialogs, AND its panel page MUST hold only the cards, their details and the empty and failure pages; THE extension MUST NOT use an internal editor API but PICK-8's Quick Pick update. |
| EXT-8 | THE extension MUST NOT notify a turn's end, an idle agent, a helper's end, a sign-in or permission question, progress, success or a copy, AND MUST NOT keep an attention queue or offer a command to the next agent needing attention. |
| EXT-9 | WHERE Facade Framework reaches another machine, THE extension MUST offer that machine's agents and locations through the same panel, pickers and agent tabs as this machine's, AND MUST NOT open a view or window per machine. |
| EXT-10 | WHEN the extension shows a notification, THE text MUST be one line, with line breaks and runs of white space made one space, of at most 300 code points, a longer reason shortened with `…` while keeping the final instruction visible, AND every Markdown link and `command:`, `vscode:` or `vscode-insiders:` URI in it MUST be broken so that it cannot act; THE notification MUST use the severity of the notification table. |
| EXT-11 | WHEN the extension shows a notification, IT MUST offer only the actions that resolve what it reports, as the table under Notifications lists them, AND MUST NOT offer Retry or Show; WHEN the person dismisses it, THE extension MUST NOT change any agent or operation. |
| EXT-12 | THE words a person sees MUST call the product `Facade Code` - the display name `Facade Code: Your Minimalist Agent Panel`, and the activity-bar container, view, Output log, command category and settings section `Facade Code` - AND MUST name Facade Framework or Facade Extension only where the person needs to know which part, as for a version, an update, a reinstall or a failed start of Facade Framework's program; its commands, titles and buttons MUST be in Title Case, ending with `...` where another choice follows. |
| EXT-13 | WHEN an action of the person fails, THE extension MUST identify the action, target and reason in the first sentence and give the next step in a second sentence, preferring the failure’s specific remedy when available, the target being the agent's name, `{name} · {reference}` where the name repeats, or its CLI's name where it has none, AND the reason Facade Framework's English without its closing period, or the extension's own words in the person's language and in lower case, reading as part of the sentence. |
| EXT-14 | THE words a person sees MUST NOT name internal parts (daemon, socket, PID, session ID, run, Attach, an operation's name), AND Facade Framework, Facade Extension, Facade Code, CLI, YOLO, each CLI's name, Pin, Unpin and Resume MUST stay as they are in every language; a translation MUST follow its language's grammar, keep the English's placeholders AND say the same outcome, known or uncertain. |

### Supported editors

| ID | Rule |
| --- | --- |
| EXT-15 | THE extension and the Window Component MUST declare VS Code 1.105 as their minimum (`engines.vscode` `^1.105.0`), AND support SHOULD be claimed only for an editor and platform that acceptance has verified. |
| EXT-16 | THE extension and the Window Component MUST declare no support for untrusted or virtual workspaces AND MUST have no `browser` entry point, so that neither runs in a browser-only editor such as vscode.dev; THE extension MUST NOT add approvals, a sandbox or prompts of its own to an agent's work. |

### What it does not do

| ID | Rule |
| --- | --- |
| EXT-17 | THE extension MUST NOT run Git, use VS Code's Git extension API or read a Git setting; IT MUST take locations from Facade Framework's `location.list` AND make a worktree only through a start's `worktree`. |
| EXT-18 | THE extension MUST NOT delete a folder, worktree, branch or session, AND Stop Agent MUST delete nothing. |
| EXT-19 | THE extension MUST NOT serve MCP tools, AND MUST NOT send or show messages between agents. |
| EXT-20 | THE extension MUST NOT contribute a setting for a CLI, model, provider or key, add an argument to a CLI or write into a CLI's configuration. |
| EXT-21 | THE extension MUST NOT send data off the machine but through Facade Framework, AND MUST NOT collect telemetry; IT MAY open a Learn More page of facadecode.com in the browser WHEN the person chooses it, in the language of the extension's words: the editor's where the extension carries a translation into it, and English otherwise. |

### Style for user-facing text

| ID | Rule |
| --- | --- |
| EXT-22 | THE words a person sees MUST be neutral AND MUST NOT personify an agent or the product: a state or need MUST say `required` (`Action required`, `Action required`, `Sign-in required`), never "Waiting for you" or "needs you"; THE words MUST NOT call input that was sent "read", a CLI that is only quiet "done" or a lost connection "exited", AND MUST distinguish invalid file contents from a file system error; THE English MUST use the serial comma and direct imperative hints, MAY drop a short status's article, MUST NOT use the first person or a contraction, AND SHOULD use the shortest words that say it. |

## Who owns what

| Responsibility | Who owns it |
| --- | --- |
| Models, sign-in, tools and session contents | The CLI |
| CLI installation, accounts, project files and SSH access | You |
| Commits, merges, reviews, branches and worktree removal | Your Git tools. Facade Framework makes a worktree when a start asks for one |
| Agents: processes, terminals, records, sessions, messages and machines | Facade Framework |
| The settings file, `facade.json`, and how each CLI starts | Facade Framework |
| The panel, the pickers and the agent tabs | Facade Extension |
| The workspace's agents and Pins, the panel's order, filter and selection | Facade Extension, in the workspace (AGENT-1, DATA-4, DATA-7) |
| A window's identity and closing its stale agent tabs | The Window Component (WIN-31, WIN-34) |

A window holds one connection to the Facade Framework of its Facade home (WIN-10), the one its terminals'
`facade` reaches too (TAB-39). Closing or reloading the window applies its configured stop scope (WIN-21).

## Remote windows

The workspace extension runs where the workspace's extension host runs, as VS Code places a workspace extension. In a
Remote-SSH window that is the remote computer: the panel shows the agents of that computer's Facade home, New Agent
starts them there, and their CLIs run there. A window opened in WSL or in a dev container works the same way there.
Reaching another machine is Facade Framework's (NET-33); Manage Machines runs
Shell's `facade machine add` for it (PICK-49).

The Window Component always runs on the person's own computer, even for a remote window. It knows the window across
reloads and closes agent tabs that an earlier extension host left behind (WIN-31, WIN-34).

## Native controls

| Need | Control |
| --- | --- |
| Choose a CLI, a location, a filter, an agent to resume or go to, a machine | Quick Pick |
| Type a name, a path or a branch | Input Box, its problems shown under the field |
| Work with an agent | An editor terminal tab, an Attach of the agent (TAB-1, TAB-20) |
| See the agents | The panel: one webview view in its own activity-bar container (VIEW-1) |
| Act on a card | The card's buttons and its native menu (VIEW-19, VIEW-44) |
| Wait for the first list | The view's own progress bar (VIEW-4) |
| Learn of a failure | A notification (EXT-10, EXT-11) |
| Confirm a change to the person's machine | A modal dialog: Install 'facade' Command in PATH (TAB-42) and removing a machine's connection (PICK-52) |

The page has no popover of its own and no chat box. One look needs more than the public API: Filter Agents and New
Agent's Location step hide the select-all box and show their counts as badges through the Quick Pick's internal
update, and fall back to plain descriptions without it (PICK-8, DEV-2).

## A quiet panel

The panel says what each agent is doing without asking for attention. A card's dot and second line give its state
(VIEW-23, VIEW-25), and the activity bar's badge counts the shown cards whose dot is yellow or
red (VIEW-5): a count, not a queue. Nothing is notified when a turn ends, an agent goes idle, a helper ends,
or a CLI asks for sign-in or permission: the card and the terminal show it. There is no "next agent needing attention"
command and no seen or unseen state. No notification reports progress, success or a copy.

These are all the notifications the extension shows:

| Notification | Kind | Actions | Owner |
| --- | --- | --- | --- |
| An action failed. The notification names the action, target, reason and next step (EXT-13). | Error | `Edit in facade.json` where the settings file caused it | WIN-19 |
| An agent ended unexpectedly. The notification gives the available reason and names the applicable buttons. | Error | `Resume` where it has a session, `View Output` | AGENT-15 |
| A pinned agent could not be resumed. The notification gives its name, the reason and the next step. | Error | `Unpin` | AGENT-28 |
| A Pin's saved session is gone: `Facade Code unpinned {0} because its saved session is no longer available. Start a new agent.` | Information | - | AGENT-29 |
| Facade Framework could not start, or the Windows Security block | Error | `Reload Window` where a reload helps, `Show Log`, `Open Settings`, `Learn More`, as the failure needs | WIN-15 to WIN-17 |
| Agent updates stopped: `Facade Code stopped receiving agent updates: {0}. Open Output and select Facade Code for details.` | Error | - | WIN-20 |
| The Facade home changed: `The "facade.home" setting changed. Select Reload Window to apply the change.` | Information | `Reload Window` | WIN-8 |
| The first incompatible upgrade from 0.1.5 introduces the Rust engine once per Facade home. | Information | `Learn More` | WIN-29 |
| Install 'facade' Command in PATH failed | Error | - | TAB-42 |

## Notifications

Use a single line for notifications (EXT-10). Line breaks and runs of spaces become one space.
Each notification shows at most 300 characters, counted as Unicode code points. A longer text
keeps its first 299 and ends with `…`. A Markdown link or a `command:`, `vscode:` or `vscode-insiders:` URI in it,
from a name, a path or a CLI's words, is broken with an invisible space so that it can never act. The extension uses
error and informational notifications.

A notification offers only what can resolve its problem, and nothing else: no Retry, no Show, no generic Learn More.
Dismissing it changes no agent and no operation.

| Action | Offered where |
| --- | --- |
| `Reload Window` | A reload resolves it: a changed Facade home, a startup failure a reload can fix |
| `Show Log` | Facade Framework could not start |
| `Open Settings` | `Facade Code: Home` cannot be used (CMD-10) |
| `Edit in facade.json` | The settings file caused the failure (CMD-11) |
| `Learn More` | Windows Security blocked Facade Framework; the upgrade from 0.1.5 |
| `Unpin` | A Pin cannot be resumed |
| `Resume`, `View Output` | An agent ended unexpectedly |

## Words

The extension's activity-bar container, its view, its Output log, its command category and its settings section are all
`Facade Code`. Its store listing is `Facade Code: Your Minimalist Agent Panel`, described as `Run Claude Code, Codex,
and other coding agents in terminals alongside your files.` The Window Component is `Facade Code Window Component`,
described as `Facade Code uses this component to manage agent terminals.` A command has the same title in the Command
Palette, the menus, the buttons and the settings that name it (CMD-1).

Commands, titles and buttons are in Title Case; a command or row that asks for another choice ends with `...`.
Sentences, states and placeholders are in sentence case. Sentences in notifications end with a period; placeholders
and input problems do not. One item takes the singular.

The words are neutral and never personified (EXT-22). A state or need says `required`: `Action required`,
`Action required`, `Sign-in required`. So Facade Framework's `waiting_for_you` is `Action required` on a card,
its second line says `Action required: {0}`, the badge's tooltip says `1 agent requires attention`, and nothing says
"Waiting for you" or "needs you". A card shows a 🔔 result in Facade Framework's words (VIEW-30). The
words claim only what is known:
input that was sent is never "read", a CLI that has only gone quiet is never "done", and a lost connection never
"exited". An unreadable file shows the underlying reason. A file with invalid contents is described as having an invalid format. The shortest words that say it win.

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
| `{reason}`, the extension's own | In the person's language, in lower case, with no second negative: `unable to reach {0}` (CALL-13) |

The reason reads as part of the sentence, and a window that cannot start says only the innermost reason, not each
step that failed around it (WIN-15).

The words a person sees never name internal parts: daemon, socket, PID, session ID, run, Attach, an operation's name
such as `agent.rename`, MCP server, adapter, route or protocol. Facade Framework, Facade Extension, Facade Code, CLI,
YOLO and each CLI's name stay as they are in every language, and so do Pin, Unpin and Resume;
DEV-20 owns the translations. A translation follows its own language's grammar, keeps
every placeholder (DEV-19 checks them) and preserves uncertainty. An unconfirmed stop
(AGENT-13) does not prove the agent is running. CLI output keeps the CLI's language.
The log is in English.

## Supported editors

Facade Extension declares VS Code 1.105 as its minimum, in both parts. Packages exist for macOS (x64 and Apple silicon),
Linux (x64 and ARM64) and Windows (x64 and ARM64), each carrying that platform's Facade Framework programs
(DEV-12). Support is claimed only for the editors and platforms that
[acceptance](../../quality/acceptance.md) has verified, local, Remote-SSH, WSL and dev containers among them; an editor
built on VS Code is supported once acceptance has run on it. Besides VS Code, the owner checks Antigravity, Devin,
Grok Build, Kiro and Qoder by hand, each with its chat working with the agents, and the READMEs list them as tested.

The extension does not run in Restricted Mode or in a virtual workspace: agents work in real folders the person
trusts. Nor does it run in a browser-only editor such as vscode.dev: neither part has a `browser` entry point, and the
extension starts Facade Framework's programs and connects to them, which a browser cannot. It adds no approvals,
sandbox or prompts of its own: what an agent may do is YOLO's (SEC-1,
SEC-2) and its CLI's.

## Why it works this way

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

## Pitfalls

- `vscode.window.showErrorMessage` or `showInformationMessage` called directly skips EXT-10's one line, its limit and
  its broken links. Only the two modal dialogs (TAB-42, PICK-52) call VS Code directly.
- Keeping a reason's final punctuation once produced two periods in a row. Before embedding
  the reason in another sentence, remove its final `.` or `。`. This includes failures to
  open an agent or resume a pinned session.
- An activation comment describes the panel as limited to this window. It actually covers all
  reachable machines, with Auto by default in a window with a folder (PICK-12).
- The extension's `l10n` bundles keep `Unpin`, `Resume` and the Pin commands' titles in English on purpose (EXT-14);
  a translation tool may "fix" them.
- The two Learn More pages (`WINDOWS_SECURITY_PAGE`, `UPGRADE_PAGE`) are facadecode.com's, and `sitePage` gives each in the
  language of the extension's words, so a new translation of the extension needs its pages on the site. They open in the
  browser only on the person's choice; any other request or page leaving the machine is a change to EXT-21.

## Inconsistencies and open questions

1. **Translation coverage falls short of EXT-14.** The check covers Facade Code, Facade
   Framework, Facade Extension, CLI, YOLO and six CLI names. It omits MCP, Devin, Grok Build,
   Kiro, Qoder, Oh My Pi and GitHub Copilot CLI. Extending this list remains an open question.
2. **Supported editors.** Only the official VS Code runs the integration suite (DEV-24). The owner tested
   Antigravity, Devin, Grok Build, Kiro and Qoder by hand for 0.1.6, their chats included, and no record keeps the
   versions checked. Options: keep; record each check by hand with the editor's version and platform.

3. **A failure inside a failure.** A Pin or Unpin made while the workspace's roster has become unreadable says
   `Facade Code could not pin {0}: Facade Code could not read workspace agent records …`, a reason that is no clause (EXT-13):
   the Pin error wraps the roster's complete sentence. This requires damage while the
   window is running. A roster damaged beforehand prevents startup
   (WIN-16). Options: keep, as rare; make the roster's failure a clause that gives the file's own reason.
