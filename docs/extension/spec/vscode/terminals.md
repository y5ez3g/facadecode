# VS Code terminals

Use TAB for opening, attaching, focusing and restoring tabs. The [Framework terminal](../../../framework/spec/terminals.md)
owns I/O. See [workspace agents](workspace-agents.md) for Pin persistence.

A tab attaches to an existing terminal. A card can outlive the tab and the window.
Closing a tab that shows a pin mark unpins the agent (TAB-28).

## Rules

### Agent tabs

| ID | Rule |
| --- | --- |
| TAB-1 | WHEN THE extension opens an agent's terminal, it MUST open it as a transient terminal in the editor area, never in the editor's bottom panel, and MUST keep at most one tab for an agent in a window. |
| TAB-2 | WHEN a start or resume the person asked for in this window is accepted, THE extension MUST open the agent's tab in the active group with the focus, naming that group by its column. |
| TAB-3 | THE extension MUST NOT open an agent's tab, or take the focus for one, but as TAB-2, TAB-4, TAB-29 and TAB-35 say, whoever started the agent. |
| TAB-4 | WHEN the person opens an agent from its card or Go to Agent, THE extension MUST open its tab in the active group with the focus, naming that group by its column (TAB-2), or, where it is open, show it in front of its group with the focus and make that group the active one, with the group's own focus command for the first eight and Focus Next Group or Focus Previous Group step by step after them, each step checked, MUST NOT let a step make a group, and MUST then select the card. |
| TAB-5 | WHEN an agent's tab opens, THE extension MUST NOT close another tab, and WHEN the person moves, drags or joins agent tabs, THE extension MUST keep them open where they are. |
| TAB-6 | WHEN the editor reports an agent's tab closed for any reason but the window's shutdown, THE extension MUST end that tab's view only, MUST NOT stop the agent or ask a question, and MUST keep its card, from which the tab opens again. |
| TAB-7 | WHEN an agent's tab closes, THE extension MUST end its Attach watch and keep nothing of the agent's output for it, and WHEN it opens again, MUST draw the agent's screen from a new watch's snapshot. |
| TAB-8 | THE extension MUST tell which agent a tab shows only from the editor's reports: the one tab that opens while the one terminal it opened is waiting for its tab; the active tab that becomes active within 250 ms of its terminal; and, where one agent's tab closes while its terminal stays open, the one terminal tab that opens within 1 s; IF the editor replaces its tab objects or several tabs move at once, THEN an unknown tab MUST count for no agent until it becomes active with its terminal; THE extension MUST NOT match a tab by its title. |
| TAB-9 | WHEN an agent with a tab in this window ends, is removed, or starts a new run, THE extension MUST close its tab; WHEN this window's own resume of it is accepted, it MUST open a new one (TAB-2). |

### Copied tabs

| ID | Rule |
| --- | --- |
| TAB-10 | WHEN the editor opens a terminal with neither a shell, a pseudoterminal, a folder nor an environment of its own, under a name an agent's tab was opened with, THE extension MUST open in its group a terminal of the editor's default profile, in their common folder IF all matching open tabs belong to agents on the workspace host and identify one folder, ELSE in the editor's default folder, MUST close the copy once that terminal is in front (at most 1.5 s), and MUST NOT start an agent or change the copied agent. |

### Titles and icons

| ID | Rule |
| --- | --- |
| TAB-11 | THE extension MUST title an agent's tab with its name, `{name} · {reference}` WHERE another running agent has the same trimmed name, or the reference alone for a blank name, but a tab whose title is the person's (TAB-12); an open tab MUST follow a change at once and a hidden one MUST show the current title when it opens; THE tab MUST NOT show the CLI's terminal title or the card's second line. |
| TAB-12 | WHEN an agent's tab opens, THE extension MUST create it under its TAB-11 title with no spinner frame, AND MUST give it a title only once the editor's `open` of its pseudoterminal has returned; WHEN the tab shows a title that is neither that title nor one the extension gave it, with or without a spinner frame before it, THE extension MUST take it for the person's title for that tab, MUST give that tab no title of its own, no spinner frame included, until the tab closes, MUST give it the person's title again WHEN one of its own reaches the tab after theirs, AND MUST NOT rename the agent. |
| TAB-13 | WHEN an agent's tab opens, THE extension MUST read the icon of the agent's CLI entry in this machine's settings file, its `icon`, else its `type`, else the CLI's name, and MUST show a built-in's logo as the glyph `facade-cli-<id>` in the theme's `foreground`, a robot as `facade-robot-<color>`, and any other value as `facade-robot-pearl`. |
| TAB-14 | WHILE an agent's card shows a green dot (VIEW-23), THE extension MUST show before the name on its tab, from the tab's opening on, one of the frames `⠋⠙⠹⠸⠼⠴⠦⠧⠇⠏`, the next every 100 ms, and one frame still WHILE `workbench.reduceMotion` is `on`, or `auto` until the panel's page reports that the system allows motion; WHILE the dot is not green, the tab MUST show the name alone; a tab whose title is the person's (TAB-12) MUST show no frame. |

### Keys and mouse

| ID | Rule |
| --- | --- |
| TAB-15 | WHEN the person types, pastes or uses the mouse in an agent's tab, THE extension MUST send the bytes the editor's terminal gives, unchanged but for TAB-16, TAB-17 and TAB-23, with `agent.type` raw input, in order. |
| TAB-16 | WHILE THE extension holds the focus for a mark, or steps through groups past the eighth to show a tab, it MUST NOT send any agent's CLI the keys typed into its tab, only the terminal's answers that TAB-23 lets through. |
| TAB-17 | WHEN a mouse report the person's input gives has no measured position (`NaN` in the SGR, SGR-pixel or URXVT encodings, NUL in the default and UTF-8 ones), THE extension MUST give it the position of the last measured report of the same family, and IF there is none, THEN MUST leave it out and keep the rest of the input. |
| TAB-18 | WHEN output for an agent's tab holds a run of private mode settings, written one right after another, that set only mouse modes (9, 1000, 1002, 1003, 1005, 1006, 1015, 1016) and leave the tab's mouse protocol and encoding as they were, THE extension MUST NOT write that run; it MUST write every other run whole and in order, MUST follow the tab's mouse from what was written since it opened or was drawn anew, `ESC c` resetting it, MUST hold a cut-off setting for the next write, and IF a cut-off end is longer than 256 characters, THEN MUST write everything as it comes until the next reset. |
| TAB-19 | WHEN a file is dropped onto an agent's tab, THE editor MUST type its path only WHILE Shift is held, and THE extension MUST send it as TAB-15 does. |

### Opening is an Attach

| ID | Rule |
| --- | --- |
| TAB-20 | WHEN an agent's tab opens, THE extension MUST take the agent's record from `agent.inspect` for a card or Go to Agent, else from the start's or resume's answer, fail as TAB-24 says IF it has ended or is gone, and otherwise open one `watch attach` for that tab with `target`, `viewer` (the workspace's name, else the editor's), `keep_scrollback: true` and `size` WHERE the pane is at least 2 by 1; each tab MUST hold its own watch. |
| TAB-21 | WHEN a snapshot or redraw arrives, THE extension MUST set the renderer's grid to its size before writing its screen, and WHEN the tab is drawn or its pane's size changes, it MUST send `attach.resize` on its watch with the pane's size. |
| TAB-22 | WHEN THE extension sends `attach.resize`, it MUST send the window's foreground, background and cursor colors as `#rrggbb`: those its editor terminals last reported (OSC 10, 11, 12), else its theme kind's; WHEN the color theme changes, it MUST forget the reported colors, ask every open tab again and resize every tab. |
| TAB-23 | WHEN an agent's tab first opens, THE extension MUST ask it OSC 10, 11 and 12 and learn the window's colors from the answers; THE extension MUST NOT send the CLI an answer the editor's terminal types, except an answer of the kitty keyboard flags, XTVERSION, the terminal unit or a window report to a question of that kind written to that tab within 150 ms, and a cursor position report WHILE no cursor question written to that tab waits. |
| TAB-24 | IF opening an agent's tab fails, THEN THE extension MUST say `Facade Code could not open {0}: {1}.` with the agent’s name, the reason and the applicable next step (EXT-13). An ended agent offers Resume Agent. A removed agent offers a new start or a resume. Other reasons include `the terminal did not open in time` after 10 s, `the terminal was closed while connecting` for a tab closed first, `unable to reach {0}` with the machine's name for an unreachable machine, or Facade Framework's words. |
| TAB-25 | WHEN an open tab's watch disconnects, a key cannot be sent, the connection is down as it opens, or its agent's machine becomes unreachable, THE extension MUST write once, across the bottom rows of the tab without moving the cursor, `Reconnecting… Anything you type while disconnected will not be sent. Wait until the connection is restored.` wrapped to the available grid width, MUST drop keys until the next snapshot, MUST watch again WHEN the machine is reachable (after 250 ms for a watch that ended `unavailable`), and MUST redraw from the new snapshot without another line. |

### Pin marks

| ID | Rule |
| --- | --- |
| TAB-26 | WHEN an agent's Pin in this workspace changes, from wherever, THE extension MUST put its tab's pin mark on or off at once, the tab in front or not (TAB-30 to TAB-33), and a pinned agent's tab MUST open wanting its mark. |
| TAB-27 | WHEN the person pins or unpins an agent's tab, THE extension MUST pin or unpin its agent (AGENT-17); IF that cannot be saved, THEN it MUST undo the mark and say `Facade Code could not pin {0}: {1}.` or `Facade Code could not unpin {0}: {1}.`; IF the agent cannot be pinned, THEN it MUST undo the mark. |
| TAB-28 | WHEN the person closes an agent's tab that shows its pin mark, THE extension MUST unpin the agent and hide the tab, and IF the Unpin cannot be saved, THEN it MUST open the tab again with its mark and say `Facade Code could not unpin {0}: {1}.`; a close of a tab whose mark has not followed its Pin yet, and a tab gone with the window's shutdown, a move or the extension host's end, MUST NOT change the Pin. |
| TAB-29 | WHEN the person pins an agent from its card, the Command Palette or a key and the Pin is saved, THE extension MUST show its tab as TAB-4 does, opening a hidden one; WHEN the person unpins it, it MUST show an open tab so and leave a hidden one hidden; the mark MUST go on there without borrowing the focus; IF the Pin cannot be saved, THEN it MUST open nothing. |
| TAB-30 | WHEN a mark is due for the active group's front tab, THE extension MUST run the editor's Pin Editor or Unpin Editor there, without moving the focus. |
| TAB-31 | WHEN a mark is due for a tab that is not the active group's front, THE extension MUST show it in front of its group, make its group the active one as TAB-4 does, check that it is in front, run Pin Editor or Unpin Editor, check that the tab took it, and then give back its group's former front without the focus and the person's group, active with the focus, with its former front; IF the tab does not come to the front, THEN it MUST give back the same and leave the mark for TAB-33. |
| TAB-32 | IF the person brings another tab to the front while a mark goes on, THEN THE extension MUST give nothing back over it; IF a mark's command changes another tab's mark, THEN it MUST undo that change, on a tab not known yet once it is known, and MUST NOT take it for the person's. |
| TAB-33 | THE extension MUST put marks on one at a time, MUST wait up to 10 s until no tab of its own is opening, and IF a mark does not go on, THEN it MUST try it again only WHEN its tab is known anew, its Pin or Unpin is asked again, or the person brings its tab to the front. |
| TAB-34 | WHEN a tab THE extension could not tell becomes known, IF the person changed its mark after the agent's last Pin or Unpin, THEN THE extension MUST pin or unpin the agent as the mark says; otherwise the mark MUST follow the Pin. |

### After a reload

| ID | Rule |
| --- | --- |
| TAB-35 | WHEN a window activates, after a reload or an extension host restart too, THE extension MUST open the tabs of the pinned agents that run and no other agent's. |
| TAB-36 | WHEN the workspace's Pin restoration round is over, THE extension MUST open the pinned agents' tabs in the Pins' saved order, one at a time, each in its recorded group, the last group where that one is gone, or the active group without a record, in front of its group as the newest tab there, MUST put its mark on before the next opens, and IF a tab does not open within 10 s, THEN MUST say so (TAB-24) and go on with the next. |
| TAB-37 | WHILE the pinned tabs open, THE extension MUST NOT show again what a tab covered or give anything back, MUST leave the last tab opened in front of its group, that group the active one, and MUST NOT move the panel's selection; WHEN they are all open, it MUST select the last one's card, once, and WHERE none opened, MUST leave the selection as it was. |
| TAB-38 | WHEN an agent's tab opens in a group, moves, or its group's number changes, THE extension MUST keep its group's number in the workspace's state under `facade.tabPlaces`, and `hidden` WHEN the tab closes for another reason than the window's shutdown; it MUST drop the entry WHEN the agent ends or runs again (TAB-9), and MUST keep it WHEN the window shuts down. |

### The environment

| ID | Rule |
| --- | --- |
| TAB-39 | WHEN THE extension sends `agent.start`, `agent.resume` or New Agent's `cli.list` for this machine, it MUST compose `env` from the extension host's environment as the editor's terminal inherits it, then the destination folder's `terminal.integrated.env.<platform>`, then the `env` of the profile `terminal.integrated.defaultProfile.<platform>` names, each string setting, `null` removing, `${env:NAME}` read from the host and empty where unset, names caseless on Windows, and MUST NOT run a shell to read more. |
| TAB-40 | WHEN THE extension composes that `env`, it MUST then remove `ELECTRON_RUN_AS_NODE`, set `TERM_PROGRAM=vscode`, `COLORTERM=truecolor`, `CLAUDE_CODE_IDE_SKIP_AUTO_INSTALL=1` WHERE no layer set it, and `FACADE_HOME` to the window's Facade home; WHEN a start or resume goes to another machine, it MUST send no `env`. |
| TAB-41 | WHEN a window activates on Facade Framework, THE extension MUST give its terminals `CLAUDE_CODE_IDE_SKIP_AUTO_INSTALL=1`, and `FACADE_HOME` WHERE Facade Code: Home is set, else none, through the environment variable collection, and MUST remove the `PATH` an earlier version added there. |

### Install 'facade' Command in PATH...

| ID | Rule |
| --- | --- |
| TAB-42 | WHEN a window activates on Facade Framework, THE extension MUST set `facade.facadeCommandMissing` true IF no `facade` (with a `PATHEXT` extension on Windows) is in a folder of the PATH its terminals start with AND what Install writes is not in place: the line in one of its startup files, or on Windows `framework/bin` in the stored user PATH. |
| TAB-43 | WHEN the person runs Install 'facade' Command in PATH, THE extension MUST first show the modal `Install the 'facade' command in PATH?` with the button `Install` and the detail `This will add {0} to PATH in {1}. Open a new terminal to use 'facade'.`, the folder and `~/.zshrc` for zsh, else `~/.profile, ~/.bashrc`, or on Windows `This will add {0} to your user PATH. Restart VS Code to use 'facade'.`, and MUST change nothing without `Install`. |
| TAB-44 | WHEN the person chooses `Install`, THE extension MUST append `export PATH='<folder>':"$PATH"` to each startup file that lacks the line, or on Windows append the folder to the stored user PATH through `powershell.exe`, the folder only in the environment, keeping the other entries unexpanded, and announce the change; on success it MUST set `facade.facadeCommandMissing` false and say nothing; IF it fails, THEN it MUST say `Facade Code could not install the 'facade' command in PATH: {0}. Fix the reported problem and try again.` and keep the command. |

### Other requirements

| ID | Rule |
| --- | --- |
| TAB-45 | WHEN output for an agent's tab holds a control sequence that the editor's terminal reads as `ED` with first parameter 2, with no prefix and no intermediate, from ESC [ or C1 CSI wherever it starts, THE extension MUST write in its place that ESC [ or C1 CSI, the controls inside the sequence in their order, then `1J` and `ESC [ J`; it MUST write every other sequence, `CSI 3 J` and `CSI ? 2 J` among them, as it comes, MUST hold the parameters of a sequence that could still be such an erase, and nothing else, until its final byte, in the next write if it is cut off, dropping them when the tab opens, closes or is drawn anew, and IF they are more than 256 characters, THEN MUST write them as they come. |

## Focus across editor groups

Facade Extension makes a group the active one with the editor's own commands: Focus First Editor Group to Focus Eighth
Editor Group reach the first eight groups, and Focus Next Group or Focus Previous Group reach each later one, one step
at a time. A command that lands elsewhere, as on a floating editor window's group, ends the steps there. These are
documented workbench commands, not internal ones (DEV-1).

Closing hides, whichever close it is: the tab's close button, Close Editor, Close All, Close Others, Close Editors in
Group, Close All Groups, Kill All Terminals. The editor's Close All and Close Others leave tabs with a pin mark open.

## Keys and mouse

Each key, paste and mouse report goes to Facade Framework as the bytes the editor's terminal typed, text in any
language and emoji unchanged (`agent.type` with raw input, DAPI-31).
Facade Framework delivers them to the CLI (TERM-17,
MSG-39).

Two repairs keep the editor's mouse working with CLIs that track it:

| What happens | What Facade Extension does |
| --- | --- |
| The editor reports a click's release after it opens a clicked link, with the terminal already out of the page: `ESC[<0;NaN;NaNm`, which a CLI shows as typed text | Gives the release the position of the report before it, in any encoding; leaves it out where there is none |
| A CLI writes mouse modes 9, 1000, 1002, 1003, 1005, 1006, 1015 or 1016 again, as Claude Code does with its first input after five seconds without any | Leaves out each run of such settings, written one right after another, that leaves the tab's mouse as it was; a run that changes it goes whole |

The editor's terminal follows a drag only from the press that starts it, and a setting to a protocol without drag
reports, 1000's among them, stops the drag in progress. Claude Code's repeated settings often come with the very press
that starts a selection. Facade Extension follows the tab's mouse from what was written to it since it opened or was
drawn anew; `ESC c` sets it back to the default. Once it cannot follow, it leaves nothing out until the next reset.

## Erasing the display

The editor's terminal erases the whole display (`CSI 2 J`) by scrolling its rows, down to the last one with text, into
its history; Facade Framework's screen erases them in place. Kiro erases the display and draws its whole screen again
after each resize, so each resize left the screen before it in the tab's history. Facade Extension writes each such
erase to the tab as an erase above the cursor and then below it, which clears the same cells in the same colors and
keeps the cursor, its saved position, the modes and the history (TAB-45). It reads the output as the editor's terminal
does, so an erase that ends an OSC, DCS or APC string is rewritten too, and ends the string as before. The erase of the
history (`CSI 3 J`) and the selective erase (`CSI ? 2 J`) reach the tab as they come. Facade Framework's screen, its log
and its other viewers keep the CLI's own bytes.

## Colors and input while attached

The window's colors are the foreground, background and cursor that its editor terminals reported. As a tab first
opens, Facade Extension asks it for them (OSC 10, 11 and 12), and asks every open tab again when the color theme
changes. Until a tab answers, the theme's kind gives them:

| Theme kind | Foreground | Background | Cursor |
| --- | --- | --- | --- |
| Light | `#3b3b3b` | `#ffffff` | `#3b3b3b` |
| Dark | `#cccccc` | `#1f1f1f` | `#cccccc` |
| High contrast | `#ffffff` | `#000000` | `#ffffff` |
| High contrast light | `#000000` | `#ffffff` | `#000000` |

The editor's terminal answers questions as it draws them, and its answers would reach the CLI as typed keys, perhaps
long after the CLI stopped waiting. So its answers are kept from the CLI, with two exceptions: an answer that only the
editor can give (its kitty keyboard flags, its name and version, its unit, a window report) to a question of that kind
written to the tab within the last 150 ms; and a cursor position report while no cursor question waits, which is a
key, such as Ctrl+F3.

## Pin marks

The pin mark is the editor's own pin on a tab. The editor pins and unpins only the active group's front, so a mark for
a tab behind the person's work needs that tab in front for a moment. Facade Extension then borrows the focus, puts the
mark on and gives everything back.

A front comes back by its place among its group's tabs, through the editor's own commands, where its group is the
active one. Otherwise it comes back as the editor shows its kind again: a terminal by its terminal, a file by its
resource, a diff by its two resources, a notebook or custom editor by its resource and type. One the editor opened as
another kind instead is closed again, never one with unsaved changes. A webview or the Settings editor cannot be shown
again by a resource, so it comes back only by its place. A tab in a floating editor window, which no focus command
reaches, takes its mark as it next comes to the front.

## The environment

Before applying the layers in TAB-39, restore `NODE_OPTIONS` and `NODE_REPL_EXTERNAL_MODULE`
from their `VSCODE_` copies on macOS. Filter the inherited environment so the next CLI
does not mistake itself for a child of an earlier session.

- Remove `ELECTRON_*`, `SNAP`, `SNAP_*` and `GDK_PIXBUF_*`.
- Drop `VSCODE_*` except `VSCODE_PORTABLE`, `VSCODE_SHELL_LOGIN`, `VSCODE_ENV_REPLACE`,
  `VSCODE_ENV_APPEND`, `VSCODE_ENV_PREPEND` and `VSCODE_IPC_HOOK_CLI`. The last one
  lets `code` in a remote terminal reach its window.
- Drop `FACADE_AGENT`, `FACADE_CODE_SESSION_FILE`, `FACADE_CODE_TITLE_COMMAND`,
  `FACADE_RUN`, `FACADE_PTYD`, `FACADE_LAUNCH_CONTEXT` and `FACADE_ELECTRON_RUN_AS_NODE`.
- Drop `CLAUDECODE`, `CLAUDE_CODE_CHILD_SESSION`, `CLAUDE_CODE_SESSION_ID`,
  `CLAUDE_CODE_BRIDGE_SESSION_ID`, `CLAUDE_CODE_EXECPATH`, `CLAUDE_CODE_ENTRYPOINT`
  and `CLAUDE_JOB_DIR`.

On Windows a variable's name matches in any case, and one key is kept, in the case it had. Facade Framework applies
the entry's own `env` (SET-10) and sets each run's own variables
(START-1). A start or resume on another machine sends no environment; what that
machine uses is Facade Framework's (SEC-29,
LIFE-25).

The window's own terminals, the editor's integrated terminals where the person types `facade` or `claude`, get two
variables through the editor's environment collection: `CLAUDE_CODE_IDE_SKIP_AUTO_INSTALL=1`, and `FACADE_HOME` where
Facade Code: Home is set, so that `facade` reaches this window's Facade home (WIN-7). A PATH an
earlier version added there is removed. The editor's hover on a terminal tab names Facade Extension as what changed its
environment.

## Why it works this way

- **The card is the agent, the tab is a view.** A tab is opened where the person wants to see the agent, and the panel
  is where the person switches between agents. So closing a tab never stops an agent, and opening one closes nothing
  else.
- **Agents that agents start open no tab.** A team of agents can start many helpers; each tab would cover the person's
  work and take the focus.
- **The active group follows the shown tab.** The editor shows an extension's terminal in its group without always
  making that group the active one, and the person's next command, such as Ctrl+W, acts on the active group's front.
- **A copy becomes a shell.** A split is a layout gesture. A new agent is a process, a card, a number and a
  conversation, too lasting for a gesture to leave behind, and New Agent starts one on purpose. The editor tells an
  extension nothing of a copy but its name, so a copy is known by the name an agent's tab was opened with.
- **Tabs are known by the editor's reports, never by titles.** Titles repeat and change; the editor may also replace
  its tab objects without a report.
- **A hidden tab keeps nothing.** Each new watch begins with the agent's whole screen
  (TERM-33), so there is nothing to keep for a tab while it is hidden.
- **The editor's answers are kept from the CLI.** Facade Framework answers the CLI's terminal queries
  (TERM-36). An answer the editor's terminal types comes later, through the
  window, and would reach the CLI as typed keys, an Escape among them.
- **The mark follows the Pin at once.** A Pin the person cannot see on the tab is not one they can trust, and a tab
  without its mark is closed by the editor's Close Others and Close All.
- **Keys are held back while the focus is borrowed.** Keys typed then were meant for what the person had in front.
- **Only pinned tabs come back after a reload.** A Pin is the person's wish to keep an agent; a window that reopened
  every tab it ever showed would bury their work. The last pinned tab stays in front because a reload is the window's
  own action, with no earlier front of the person's to respect.
- **The environment is the editor terminal's.** The program found and started is then the one the person's own
  terminal would run. Starting a shell to read its startup files would be slow and run the person's scripts.
- **`CLAUDE_CODE_IDE_SKIP_AUTO_INSTALL`.** In a VS Code terminal without its own extension, Claude Code installs that
  extension and shows a welcome page that waits for Enter, past which no message goes.
- **No PATH change.** Adding Facade Framework's programs to every terminal's PATH would change the person's shells
  without asking; Install does it once, for the person who asks.

VS Code requires Shift to drop a file into a terminal. An extension cannot change that.

The optional focus probe (`FACADE_IT_ONLY=probe`) exercises TAB-16 and TAB-30 to TAB-37. It is not a gate.

## Pitfalls

- In a test with a stand-in, reconnecting to the same process duplicated scrollback in the retained
  tab. Reopening the tab showed each row once. Narrowing the window also produced a blank continuation
  row. The cause is unknown. Only the stand-in reproduced this case (FW-291).
- No exit line is drawn (TAB-9). The editor closes tabs. The extension removes a tab on agent exit.
- A changed working dot also changes which attached tabs spin (TAB-14). Attach receives output
  only for an open tab, so an unopened terminal's buffer is no protection against a slow viewer.
- Forget the agent before disposing its terminal or close events at shutdown can unpin every marked tab.
- VS Code 1.105 can replace tab objects without a tab event. Match again before acting. Pin and
  Unpin affect the front editor. Recheck the target and undo a mark that landed on a person's file.
- Focusing a nonexistent group can create it. Check first and close any empty group created by mistake.
- VS Code 1.150 can focus the first terminal before its component loads. Request focus again after
  the terminal opens.
- The tab's icon is looked up in this machine's settings file by the agent's CLI name, also for an agent on another
  machine.

- The rewritten erase (TAB-45) differs from the editor's own erase in place in three ways, in VS Code 1.149's terminal
  (xterm.js 6.1.0-beta.337). With the cursor in the last column, that terminal's `CSI 1 J` clears the wrap flag of
  buffer line y + 1 counted from the oldest history line, y being the cursor's row: with a longer history, a history
  line loses its wrap, and a later resize or copy splits it. A marker on the cursor line stays, such as the one xterm.js
  keeps for a hyperlink (OSC 8), until the line leaves the history. And the marks of the person's Enter that Scroll to
  Previous Command and Scroll to Next Command go through stay listed, which the editor drops on `CSI 2 J` or `CSI 3 J`,
  so the first Scroll to Previous Command after the erase can go to an erased line or the top of the history. Right
  after `CSI 3 J`, as Kiro writes it, the history is empty and the editor drops those marks itself.

## Inconsistencies and open questions

1. **No exit line.** The earlier text had an ended agent's tab show how its process ended. In 0.1.6 the tab closes as
   the card leaves (TAB-9), and `FrameworkTerminals.exited` has no caller. Options: keep (this page); or keep the tab
   open with the line until the person closes it.
2. **A resume elsewhere closes the tab.** When an agent with an open tab here runs again after a resume from another
   window or Shell, `FrameworkAgents.render` closes its tab (TAB-9) and nothing reopens it, even for a pinned agent.
   Options: keep; reopen the tab of a pinned agent, or of any agent whose tab was open.
3. **Remote icons.** A tab's icon comes from this machine's settings file, also for an agent on another machine whose
   entry may differ there (TAB-13). Options: keep; take the icon from Facade Framework's record once it carries one.
4. **Floating editor windows.** The earlier text said that closing a floating editor window unpins its marked tabs as
   the person's closes do. The code takes every close the editor reports, but the window's shutdown, as the person's
   (TAB-28), and no test shows which reason the editor gives there.
5. **Planned VS Code tab indicator (TAB-14).** On a default terminal tab, show one steady `! ` before
   the name for both waiting and error, for example `! Atlas`. The panel distinguishes the two.
   Keep the working spinner and its reduced-motion frame. Clear the prefix for idle, finished,
   unknown or disconnected agents. Leave user titles (TAB-12) and the Activity Bar count alone.
   Derive the prefix from the current state on open, update and restore, keeping it out of the
   saved name and tab identity. Check duplicate names and restored Pins. Before shipping, capture
   transitions in VS Code and check the title and neighboring tabs for movement as the prefix changes.
   This is follow-up work. The current TAB-14 still describes the shipped spinner.
