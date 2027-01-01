# Terminals

## Guide

Facade Extension shows each agent's terminal in an editor tab, an **agent tab**. The tab is a live view of the agent
that Facade Framework runs, the same view `facade attach` gives in a shell: Facade Extension opens an Attach for it
([TERM-9](../../framework/spec/terminals.md)), draws the agent's screen and sends the person's keys. The agent's card
in the panel is the agent itself. Its tab is only a view, opened where the person wants to see it. Closing the tab
**hides** it: the agent runs on, and its card opens the tab again.

This document covers where agent tabs open and how they close, what a tab shows on its label, how keys and the mouse
reach the CLI, what opening a tab asks of Facade Framework and how it fails, the **pin mark** that the editor shows on
a tab and keeps in step with the agent's Pin, which tabs come back after a reload, the environment Facade Extension
gives the CLIs and the window's terminals, and Install 'facade' Command in PATH. What a Pin is, Pin restoration and
what removes a Pin are [AGENT-17](workspace-agents.md), [AGENT-21](workspace-agents.md) and
[AGENT-23](workspace-agents.md); the screen itself, the shared size and terminal queries are Facade Framework's
[terminals](../../framework/spec/terminals.md). Words are those of the [glossary](../../framework/glossary.md).

Opening a tab is an Attach:

```mermaid
sequenceDiagram
    participant P as Person
    participant X as Facade Extension
    participant E as Editor
    participant F as Facade Framework
    P->>X: clicks a card, or uses Go to Agent
    X->>F: agent.inspect - is the agent running?
    X->>E: a terminal tab in the active group, with the focus
    E-->>X: the pane's size
    X->>F: watch attach, with the pane's size
    F-->>X: snapshot - the screen, its size, whether it runs
    X->>E: the grid set to the snapshot's size, then the screen
    X->>F: attach.resize - the pane's size and the window's colors
    loop while the tab is open
        F-->>X: output and redraws
        P->>X: keys, pastes, mouse
        X->>F: agent.type, the bytes as typed
    end
    P->>E: closes the tab
    X->>F: the watch ends - the agent runs on
```

### Rules

A group's **front** is the tab it shows. The **active group** is the one the editor's next command acts on.

**Agent tabs**

1. **TAB-1** An agent's terminal opens only in the editor area, never in the editor's bottom panel where terminals
   usually open, and a window shows an agent in at most one tab. The editor itself restores no agent tab after a reload.
2. **TAB-2** The person's New Agent and Resume Agent open the agent's tab in the active group, with the focus.
   Facade Extension asks for the active group by its column, here and wherever it opens an agent's tab (TAB-4). An
   editor locks a group whose only tab is a terminal while another group is open, and puts a tab asked for in "the
   active group" elsewhere when that group is locked: in Cursor each new tab opened in a new group beside the last,
   every group locked. A group named by its column takes the tab even when it is locked.
3. **TAB-3** An agent that another agent, Shell or another window started gets a card in this window and no tab. Its
   tab opens only when the person opens it, and nothing takes the focus meanwhile.
4. **TAB-4** A click or Enter on a card, and Go to Agent ([PICK-45](pickers.md)), open the agent's tab in the active
   group with the focus.
   Where the tab is open already, they bring it to the front of its group with the focus, where it is, and make its
   group the active one: one of the first eight groups by the editor's command for it, a later group step by step,
   each step checked. Then the card is selected.
5. **TAB-5** A group holds any number of agent tabs beside other editors. Opening one closes no other tab, and tabs
   moved, dragged or joined into one group stay open as they are.
6. **TAB-6** Closing an agent's tab hides it, whichever close the person uses, without a question: the agent runs on,
   and its card stays and opens the tab again. Stop Agent is [AGENT-12](workspace-agents.md).
7. **TAB-7** A hidden tab watches nothing. Its watch ends as it closes, nothing is kept for it, and its next opening
   draws the screen anew from Facade Framework's snapshot. Facade Framework keeps the agent's size meanwhile
   ([TERM-21](../../framework/spec/terminals.md)).
8. **TAB-8** Facade Extension knows which agent a tab shows from the editor's own reports, never from a tab's title. A
   tab those reports leave unknown counts for no agent until it next becomes active with its terminal.
9. **TAB-9** When an agent ends, its tab closes, as its card leaves the panel. A tab whose agent runs again after a
   resume from elsewhere closes too; a resume this window asked for opens a new tab (TAB-2).

**Copied tabs**

10. **TAB-10** Where the editor copies an agent's tab - a split, a copying drag, Copy into New Window - the copy
    becomes an ordinary terminal in its group. The terminal uses the agent's folder on the workspace host,
    including in a Remote-SSH window. For an agent on a Facade peer, it uses the editor's default folder. No agent
    starts, and the original tab stays where it was.

**Titles and icons**

11. **TAB-11** A tab's title is the agent's name. Where another running agent has the same name, it is
    `{name} · {reference}`, and an agent without a name shows its reference alone. The CLI's terminal title and the
    card's second line never show on the tab. A tab the person renamed shows their title instead (TAB-12).
12. **TAB-12** The editor's own Rename of a tab names that tab, never the agent: in the editor, only Rename Agent
    renames an agent ([AGENT-10](workspace-agents.md)). The tab keeps the person's title until it closes: Facade
    Extension gives it no name and no spinner frame, and where a title it sent before it saw theirs reaches the tab
    after theirs, as Cursor lets one, it gives the tab their title again. A rename back to the agent's name looks the
    same, so their earlier title comes back then too. The agent's next tab has its titles again. A tab is created under
    its title (TAB-11), with no spinner frame, and is told its title once the editor has opened it: a title told while
    the editor opens the tab comes before the editor's own naming of it, and Cursor then shows that title cut at its
    first space, or a lone spinner frame.
13. **TAB-13** A tab's icon is its entry's icon from the settings file, read as the tab opens: a built-in's logo in
    the theme's text color, or a robot in its own colors.
14. **TAB-14** While the agent's card shows a green dot ([VIEW-23](panel.md)), a spinner frame turns before its name
    on the tab, from the tab's opening on, but on a tab the person renamed (TAB-12). Under reduced motion the frame
    stands still.

**Keys and mouse**

15. **TAB-15** The person's keys, pastes and mouse reports go to Facade Framework as the editor's terminal types them,
    in order. Facade Framework delivers them to the CLI ([TERM-17](../../framework/spec/terminals.md)).
16. **TAB-16** While Facade Extension holds the focus to put a mark on, or steps through groups to show a tab, keys
    typed into any agent's tab reach no CLI.
17. **TAB-17** A mouse release that the editor could not measure takes the position of the report before it, its
    press; one with no report before it is left out.
18. **TAB-18** Mouse settings that a CLI writes again, leaving the tab's mouse as it was, are not written to the tab,
    so a drag in progress goes on.
19. **TAB-19** A file dropped onto an agent's tab types its path only with Shift held, as the editor requires of
    every terminal in the editor area.

**Opening is an Attach**

20. **TAB-20** Opening a tab checks that the agent runs, then watches its screen with one Attach of its own.
21. **TAB-21** A tab draws at the agent's shared grid: before each full screen it takes the screen's size, and it
    reports its pane's size, which Facade Framework shares out ([TERM-20](../../framework/spec/terminals.md)).
22. **TAB-22** A tab sends the window's terminal colors with each size it reports: the colors the editor's terminals
    reported, else those of the theme's kind ([TERM-41](../../framework/spec/terminals.md)).
23. **TAB-23** Facade Framework answers the CLI's terminal queries ([TERM-36](../../framework/spec/terminals.md)).
    Of the answers the editor's terminal types, only two kinds reach the CLI: one that only the editor can give, to a
    question just asked, and a cursor report that no question waits for, which is a key.
24. **TAB-24** An opening that fails says `Facade Code could not open {0}: {1}.`, with the agent's name and the reason.
25. **TAB-25** When an open tab loses its connection, it says once at the bottom of its grid
    `Reconnecting… Anything you type while disconnected will not be sent. Wait until the connection is restored.`. Keys typed until it draws again are
    dropped. It watches again once the connection is back, redraws and says nothing more.

**Pin marks**

26. **TAB-26** An agent's tab shows its pin mark while its agent is pinned in this workspace, wherever the Pin
    changed, whether the tab is in front or behind.
27. **TAB-27** The person's pin or unpin of an agent's tab pins or unpins its agent. One that cannot be saved is
    undone on the tab and says why; a pin of an agent that cannot be pinned is undone.
28. **TAB-28** The person's close of a tab that shows its pin mark Unpins its agent and hides the tab. Where the Unpin
    cannot be saved, the tab opens again, pinned, and says why. A tab gone any other way changes no Pin.
29. **TAB-29** The person's Pin or Unpin from a card, the Command Palette or a key shows the agent's tab as a click on
    its card does, once saved: a Pin opens a hidden tab, an Unpin leaves a hidden one hidden. The mark goes on there.
30. **TAB-30** A mark for the active group's front goes on where it is. Nothing is taken from the person.
31. **TAB-31** A mark for a tab behind the person's work brings that tab to the front of its group for a moment, puts
    the mark on, checks it, then gives back what it took: that group's front, and the person's group with the focus
    and its front.
32. **TAB-32** Where the person brings another tab to the front while a mark goes on, theirs stands and nothing is
    given back over it. A mark that landed on another tab is undone.
33. **TAB-33** Marks go on one at a time, only while no tab of Facade Extension's is opening, and never in a loop: a
    mark that did not go on waits for its tab's next showing.
34. **TAB-34** A tab Facade Extension cannot tell may be pinned or unpinned natively meanwhile. Once the tab is known,
    a change of its mark that came after the agent's last Pin or Unpin wins; otherwise the Pin stands.

**After a reload**

35. **TAB-35** A reload, an extension host restart and a window's opening bring back only the pinned agents' tabs.
    Every other agent runs on with its card, its tab hidden until the person opens it.
36. **TAB-36** The pinned tabs open once the workspace's Pin restoration ([AGENT-23](workspace-agents.md)) has run, in
    the Pins' order, one at a time, each in the group it was in. Each comes to the front of its group and takes its
    mark before the next opens.
37. **TAB-37** Nothing is given back after them: the last pinned tab opened stays in front of its group, that group
    the active one. The panel's selection does not move while they open; once they are open, it moves once, to the
    last one's card.
38. **TAB-38** Where each agent's tab is - its group, or hidden - is kept in the workspace's state, following the
    person's moves.

**The environment**

39. **TAB-39** A start, a resume or New Agent's CLI list on this machine sends Facade Framework an environment
    composed as the editor's terminal has it: the extension host's, then the folder's
    `terminal.integrated.env.<platform>`, then the default terminal profile's `env`. No shell startup file is read.
40. **TAB-40** Over those layers it removes `ELECTRON_RUN_AS_NODE` and sets `TERM_PROGRAM=vscode`,
    `COLORTERM=truecolor`, `CLAUDE_CODE_IDE_SKIP_AUTO_INSTALL=1` where no layer sets it, and `FACADE_HOME`. A start or
    resume on another machine sends none.
41. **TAB-41** The window's own terminals get `CLAUDE_CODE_IDE_SKIP_AUTO_INSTALL=1`, and `FACADE_HOME` where Facade
    Extension: Home is set. Facade Extension changes no PATH.

**Install 'facade' Command in PATH...**

42. **TAB-42** Install 'facade' Command in PATH is offered while no `facade` is on the PATH the window's terminals
    start with and Install has not written its change.
43. **TAB-43** It asks first, in a modal dialog that names the folder and where it goes.
44. **TAB-44** It adds the folder of Facade Framework's programs to PATH: a line in the shell's startup files, or the
    user PATH on Windows. A success says nothing; a failure says why.

### Where a tab opens

| The person | The tab | The focus |
| --- | --- | --- |
| Starts with New Agent, resumes with Resume Agent | Opens in the active group | On the tab |
| Clicks a card or presses Enter on it, or chooses it in Go to Agent | Opens in the active group, or comes to the front where it is open | On the tab; its group becomes the active one |
| Pins from a card, the Command Palette or a key | As a click on the card does, its mark put on there | On the tab |
| Unpins from a card, the Command Palette or a key | Comes to the front where it is open; stays hidden where it is not | On the tab, where it is open |
| Reloads the window | Only pinned agents' tabs, each in its group (TAB-36) | The last one's group becomes the active one |
| Does nothing, while an agent, Shell or another window starts an agent | No tab | Unchanged |

Facade Extension makes a group the active one with the editor's own commands: Focus First Editor Group to Focus Eighth
Editor Group reach the first eight groups, and Focus Next Group or Focus Previous Group reach each later one, one step
at a time. A command that lands elsewhere, as on a floating editor window's group, ends the steps there. These are
documented workbench commands, not internal ones ([DEV-1](../islands/engineering.md)).

Closing hides, whichever close it is: the tab's close button, Close Editor, Close All, Close Others, Close Editors in
Group, Close All Groups, Kill All Terminals. The editor's Close All and Close Others leave tabs with a pin mark open.

### Titles and icons

| The agent | Its tab's title |
| --- | --- |
| `Sensor`, no other running agent named `Sensor` | `Sensor` |
| `Sensor`, another running agent named `Sensor` | `Sensor · a7@m910q` |
| No name | `a7@m910q` |

A name repeats where another running agent that the panel knows, shown by its filter or not, has the same trimmed
name. An open tab follows as a duplicate appears or goes; a hidden one has the current title when it next opens. A tab
keeps the editor's own font and width, which may clip its title.

The icon comes from the agent's CLI entry in this machine's settings file, read each time a tab opens: its `icon`,
else its `type`, else the CLI's name. [VIEW-16](panel.md) owns what the icons are. On a tab it is a glyph Facade
Extension contributes: a logo `facade-cli-<id>` from the font
`media/agent-icons.woff` (U+E001 to U+E00E, ending with `facade-cli-qwen` at U+E00E), or a robot
`facade-robot-<color>` in its own colors, from the font `media/robots.woff` (U+E200 to U+E20F). Any other value shows
the pearl robot, `facade-robot-pearl`. The Kimi Code and Qwen Code glyphs use their own colors. The other logos follow the
theme text color. An open tab keeps the icon it opened with.

The spinner's frames are `⠋⠙⠹⠸⠼⠴⠦⠧⠇⠏`, one every 100 ms, before the name: `⠙ Sensor`. A tab spins exactly while its
card's dot is green ([VIEW-23](panel.md)), unless the person renamed it (TAB-12), and shows its name alone otherwise.
Reduced motion is `workbench.reduceMotion` set to `on`, or `auto` while the system asks for it, which the panel's page
reports.

### Keys and mouse

Each key, paste and mouse report goes to Facade Framework as the bytes the editor's terminal typed, text in any
language and emoji unchanged (`agent.type` with raw input, [DAPI-31](../../framework/spec/interfaces/daemon-api.md)).
Facade Framework delivers them to the CLI ([TERM-17](../../framework/spec/terminals.md),
[MSG-39](../../framework/spec/messaging.md)).

Two repairs keep the editor's mouse working with CLIs that track it:

| What happens | What Facade Extension does |
| --- | --- |
| The editor reports a click's release after it opens a clicked link, with the terminal already out of the page: `ESC[<0;NaN;NaNm`, which a CLI shows as typed text | Gives the release the position of the report before it, in any encoding; leaves it out where there is none |
| A CLI writes mouse modes 9, 1000, 1002, 1003, 1005, 1006, 1015 or 1016 again, as Claude Code does with its first input after five seconds without any | Leaves out each run of such settings, written one right after another, that leaves the tab's mouse as it was; a run that changes it goes whole |

The editor's terminal follows a drag only from the press that starts it, and a setting to a protocol without drag
reports, 1000's among them, stops the drag in progress. Claude Code's repeated settings often come with the very press
that starts a selection. Facade Extension follows the tab's mouse from what was written to it since it opened or was
drawn anew; `ESC c` sets it back to the default. Once it cannot follow, it leaves nothing out until the next reset.

### Erasing the display

The editor's terminal erases the whole display (`CSI 2 J`) by scrolling its rows, down to the last one with text, into
its history; Facade Framework's screen erases them in place. Kiro erases the display and draws its whole screen again
after each resize, so each resize left the screen before it in the tab's history. Facade Extension writes each such
erase to the tab as an erase above the cursor and then below it, which clears the same cells in the same colors and
keeps the cursor, its saved position, the modes and the history (TAB-45). It reads the output as the editor's terminal
does, so an erase that ends an OSC, DCS or APC string is rewritten too, and ends the string as before. The erase of the
history (`CSI 3 J`) and the selective erase (`CSI ? 2 J`) reach the tab as they come. Facade Framework's screen, its log
and its other viewers keep the CLI's own bytes.

### Opening is an Attach

| Step | What Facade Extension does |
| --- | --- |
| The agent | Its record: from `agent.inspect` for a card or Go to Agent, from the answer of a start or resume otherwise; an ended or removed agent fails the opening |
| The watch | One `watch attach` for the tab, with the viewer's name (the workspace's name, else the editor's), `keep_scrollback`, and the pane's size where it is at least 2 by 1 ([TERM-19](../../framework/spec/terminals.md)) |
| The screen | Sets the renderer's grid to the snapshot's size, then draws its screen; each redraw likewise ([TERM-22](../../framework/spec/terminals.md)) |
| Sizes and colors | `attach.resize` on that watch with the pane's size and the window's colors, as the pane or the theme changes |
| Keys | `agent.type` with raw input, only while the screen is drawn and the agent runs |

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

An opening that fails says `Facade Code could not open {0}: {1}.`:

| Cause | `{1}` |
| --- | --- |
| The agent has ended | `the agent has ended` |
| The agent's record is gone | `the agent is no longer running` |
| The tab did not open within 10 seconds | `the terminal did not open in time` |
| The tab was closed before its screen came | `the terminal was closed while connecting` |
| The agent's machine cannot be reached | `unable to reach {0}`, the machine's name |
| Facade Framework refused | Facade Framework's own words |

`{0}` is the agent's name, `{name} · {reference}` where another agent has the same name, or its CLI's name where it
has none.

### Pin marks

The pin mark is the editor's own pin on a tab. The editor pins and unpins only the active group's front, so a mark for
a tab behind the person's work needs that tab in front for a moment. Facade Extension then borrows the focus, puts the
mark on and gives everything back.

| What changes | What follows |
| --- | --- |
| A Pin or Unpin, from anywhere: a card, the Command Palette, a key, another window, Pin restoration | The tab's mark follows at once, in front or not |
| The person pins or unpins the tab itself | The agent's Pin follows; where it cannot be saved, the mark is undone and the person is told `Facade Code could not pin {0}: {1}.` or `Facade Code could not unpin {0}: {1}.` |
| The person closes a tab showing its mark | The agent is unpinned and its tab hidden; where the Unpin cannot be saved, the tab opens again, pinned, with `Facade Code could not unpin {0}: {1}.` |
| The person closes a tab whose mark has not followed its Pin yet | The tab is hidden; the Pin stays |
| A reload, a move, the extension host's restart or the window's close takes a tab away | No Pin changes |

A mark for a tab behind the person's work:

1. Brings the tab to the front of its group, then makes its group the active one (TAB-4's steps).
2. Checks that the tab is in front, runs the editor's Pin Editor or Unpin Editor, and checks that the tab took it.
3. Gives back the tab's group's former front without the focus, then the person's group, active again with the focus
   and its former front.

A front comes back by its place among its group's tabs, through the editor's own commands, where its group is the
active one. Otherwise it comes back as the editor shows its kind again: a terminal by its terminal, a file by its
resource, a diff by its two resources, a notebook or custom editor by its resource and type. One the editor opened as
another kind instead is closed again, never one with unsaved changes. A webview or the Settings editor cannot be shown
again by a resource, so it comes back only by its place. A tab in a floating editor window, which no focus command
reaches, takes its mark as it next comes to the front.

### After a reload

The pinned tabs open by one procedure, whatever brought each agent back, a reload, an extension host restart or Pin
restoration:

1. Pin restoration resumes the Pins that no running agent holds ([AGENT-23](workspace-agents.md)).
2. For each Pin in the workspace's saved order whose agent runs, its tab opens in the group it was in, else in the last
   group where that one is gone, else in the active group. It comes to the front of its group as the newest tab there.
3. Its mark goes on there before the next tab opens. A tab that does not open within 10 seconds is passed over and says
   `Could not open {0}: the terminal did not open in time.`.
4. Nothing is given back: not a group's former front, not the person's file. The last tab opened stays in front of its
   group, that group the active one.
5. Once they are open, the panel's selection moves to the last one's card, its only move; where none opened, it stays
   as it was.

The Window Component then closes the tabs left from before an extension host restart ([WIN-34](window.md)).

### The environment

| Order | Layer | Rule |
| --- | --- | --- |
| 1 | The extension host's environment | As the editor's terminal inherits it: without `ELECTRON_*`; `VSCODE_*` but `VSCODE_PORTABLE`, `VSCODE_SHELL_LOGIN`, `VSCODE_ENV_REPLACE`, `_APPEND`, `_PREPEND` and `VSCODE_IPC_HOOK_CLI`; `SNAP`, `SNAP_*` and `GDK_PIXBUF_*`; and without earlier sessions' run variables: `FACADE_AGENT`, `FACADE_CODE_SESSION_FILE`, `FACADE_CODE_TITLE_COMMAND`, `FACADE_RUN`, `FACADE_PTYD`, `FACADE_LAUNCH_CONTEXT`, `FACADE_ELECTRON_RUN_AS_NODE`, `CLAUDECODE`, `CLAUDE_CODE_CHILD_SESSION`, `CLAUDE_CODE_SESSION_ID`, `CLAUDE_CODE_BRIDGE_SESSION_ID`, `CLAUDE_CODE_EXECPATH`, `CLAUDE_CODE_ENTRYPOINT`, `CLAUDE_JOB_DIR`. On macOS `NODE_OPTIONS` and `NODE_REPL_EXTERNAL_MODULE` come back from their `VSCODE_` copies |
| 2 | `terminal.integrated.env.<platform>` for the destination folder | A string sets, `null` removes, a name left out inherits; `${env:NAME}` reads the extension host's environment, an unset one empty |
| 3 | The `env` of the profile that `terminal.integrated.defaultProfile.<platform>` names | As layer 2; no default profile, or none with `env`, adds nothing |
| 4 | Facade Extension's | `ELECTRON_RUN_AS_NODE` removed; `TERM_PROGRAM=vscode`, `COLORTERM=truecolor`; `CLAUDE_CODE_IDE_SKIP_AUTO_INSTALL=1` where no layer set it; `FACADE_HOME` set to the window's Facade home |

On Windows a variable's name matches in any case, and one key is kept, in the case it had. Facade Framework applies
the entry's own `env` ([SET-10](../../framework/spec/interfaces/settings.md)) and sets each run's own variables
([START-1](../../framework/spec/startup.md)). A start or resume on another machine sends no environment; what that
machine uses is Facade Framework's ([SEC-29](../../framework/spec/security.md),
[LIFE-25](../../framework/spec/lifecycle.md)).

The window's own terminals, the editor's integrated terminals where the person types `facade` or `claude`, get two
variables through the editor's environment collection: `CLAUDE_CODE_IDE_SKIP_AUTO_INSTALL=1`, and `FACADE_HOME` where
Facade Code: Home is set, so that `facade` reaches this window's Facade home ([WIN-7](window.md)). A PATH an
earlier version added there is removed. The editor's hover on a terminal tab names Facade Extension as what changed its
environment.

### Install 'facade' Command in PATH

The command is in the panel's `…` menu and the Command Palette while the context key `facade.facadeCommandMissing` is
true ([CMD-9](interfaces/commands.md)). Facade Extension works it out once, as the window activates.

| Platform | Offered while | The dialog's detail | What Install does |
| --- | --- | --- | --- |
| macOS, Linux | No `facade` in a PATH folder of the window's terminals, and no startup file has the line | `This will add {0} to PATH in {1}. Open a new terminal to use 'facade'.`, with `~/.zshrc` for zsh, else `~/.profile, ~/.bashrc` | Appends `export PATH='<folder>':"$PATH"` to each of those files that lacks it |
| Windows | No `facade` with a `PATHEXT` extension in a PATH folder, and the stored user PATH lacks the folder | `This will add {0} to your user PATH. Restart VS Code to use 'facade'.` | Appends the folder to the stored user PATH through `powershell.exe`, then tells running programs the environment changed |

The dialog is modal, titled `Install the 'facade' command in PATH?`, with the button `Install`. `{0}` is the folder
`framework/bin` in the Facade home. A success says nothing: the command leaves the menu. A failure says
`Facade Code could not install the 'facade' command in PATH: {0}. Fix the reported problem and try again.`.

### Scenarios

- You start Codex with New Agent. Its tab opens in front of the group you were in, with the focus, titled `Bolt`.
- An agent you started asks for a helper with `start_agent`. You see a new card, and no tab opens; your cursor stays in
  your file.
- You close `Bolt`'s tab. The agent works on, and its card stays. You click the card: the tab opens in the active group
  and draws Bolt's screen as it is now.
- `Bolt`'s tab is in group 2 behind a file, and you are in group 1. You click Bolt's card: its tab comes to the front of
  group 2, and group 2 becomes the active one, so Ctrl+W closes Bolt's tab, not your file.
- Bolt runs on the workspace host. You split its tab to the right, and the new group opens an ordinary terminal in
  Bolt's folder. Splitting the tab of an agent on a Facade peer opens the terminal in the editor's default folder.
- Two running agents are named `Ada`. Their tabs say `Ada · a1@m910q` and `Ada · a2@m910q`.
- You rename `Bolt`'s tab to `Reviewer`. The agent is renamed, and its card says `Reviewer`.
- You select text in Claude Code's tab while it starts reading your input again. The selection follows the pointer:
  Claude Code's repeated mouse settings never reached the tab.
- You widen Kiro's tab. Kiro draws its screen again, and scrolling up shows no earlier copy of it.
- Your laptop sleeps with `api`'s tab open. You see `Connection lost. Reconnecting… Keys typed while disconnected are
  not sent.` at its bottom. When the connection is back, the tab redraws and the line is gone.
- You pin `Bolt` from its card while its tab is behind your file in group 2. The tab comes to the front of group 2 with
  its mark, and stays in front, with the focus.
- Another window of this workspace pins `Ada` while Ada's tab here is behind a file in group 2 and your cursor is in a
  file in group 1. Group 2 shows Ada's tab for a moment, it takes its mark, and group 2's file and your group 1 with
  your file and the focus come back. Keys you typed meanwhile reached no CLI.
- You close a tab with its pin mark. The agent runs on, and its card no longer shows a Pin.
- You reload the window with six agents in two groups, three of them pinned. Only the three pinned tabs come back, one
  after another, each in its group with its mark. The last one is in front of the active group, and its card is
  selected.
- You run Install 'facade' Command in PATH on Linux and confirm. The line goes into `~/.profile` and `~/.bashrc`, the
  command leaves the menu, and `facade` works in a new terminal.

### Why it works this way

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
  ([TERM-33](../../framework/spec/terminals.md)), so there is nothing to keep for a tab while it is hidden.
- **The editor's answers are kept from the CLI.** Facade Framework answers the CLI's terminal queries
  ([TERM-36](../../framework/spec/terminals.md)). An answer the editor's terminal types comes later, through the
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

### Not done

- No agent tab in the editor's bottom panel, and no setting to put one there.
- No exit line: an ended agent's tab closes with its card.
- No tab for an agent another agent, Shell or another window started, until the person opens it.
- No agent started for a copied tab.
- No title from the CLI, and no state, on a tab.
- No tab reopened after a reload but a pinned agent's.
- No change to the editor's tab width or font, and no limit on a name's length.
- No file drop without Shift: the editor decides it, and an extension cannot change it.
- No PATH change in the window's terminals.

## Reference

### Rules

| ID | Rule (EARS, RFC 2119) | Implementation | Test | Status |
| --- | --- | --- | --- | --- |
| TAB-1 | WHEN THE extension opens an agent's terminal, it MUST open it as a transient terminal in the editor area, never in the editor's bottom panel, and MUST keep at most one tab for an agent in a window. | `extension/vscode/src/host/terminal/agentTerminals.ts` `AgentTerminals.createTerminal`; `extension/vscode/src/host/framework/terminals.ts` `FrameworkTerminals.openPair` | none | implemented |
| TAB-2 | WHEN a start or resume the person asked for in this window is accepted, THE extension MUST open the agent's tab in the active group with the focus, naming that group by its column. | `extension/vscode/src/host/framework/agents.ts` `FrameworkAgents.show`, `FrameworkAgents.attach`; `extension/vscode/src/host/framework/terminals.ts` `FrameworkTerminals.reveal`; `extension/vscode/src/host/terminal/agentTerminals.ts` `AgentTerminals.columnFor`, `AgentTerminals.createQueuedTerminal` | `extension/vscode/src/test/integration/journey.it.ts` `New Agent with the preselected CLI creates the card and terminal at once…`; `extension/vscode/src/test/windowTerminals.test.ts` `TAB-2: a new agent's tab asks for the active group by its column…`, `TAB-2, TAB-4: a tab opened with the focus is shown again once its terminal is open…` | implemented |
| TAB-3 | THE extension MUST NOT open an agent's tab, or take the focus for one, but as TAB-2, TAB-4, TAB-29 and TAB-35 say, whoever started the agent. | `extension/vscode/src/host/framework/agents.ts` `FrameworkAgents.render`, which attaches nothing | none | implemented |
| TAB-4 | WHEN the person opens an agent from its card or Go to Agent, THE extension MUST open its tab in the active group with the focus, naming that group by its column (TAB-2), or, where it is open, show it in front of its group with the focus and make that group the active one, with the group's own focus command for the first eight and Focus Next Group or Focus Previous Group step by step after them, each step checked, MUST NOT let a step make a group, and MUST then select the card. | `extension/vscode/src/host/framework/agents.ts` `FrameworkAgents.open`; `extension/vscode/src/host/terminal/agentTerminals.ts` `AgentTerminal.reveal`, `AgentTerminals.focusColumn`, `AgentTerminals.columnFor`, `AgentTerminals.createQueuedTerminal`; `extension/vscode/src/ui/commands/panel.ts` `registerPanelUi`; `extension/vscode/src/ui/pickers/framework.ts` `goToAgent` | `extension/vscode/src/test/host.frameworkAgentPins.test.ts` `a Pin from either surface saves and updates the other…` (the opening); `extension/vscode/src/test/windowTerminals.test.ts` `TAB-2, TAB-4: a tab opened with the focus is shown again once its terminal is open…`; the groups: none | implemented |
| TAB-5 | WHEN an agent's tab opens, THE extension MUST NOT close another tab, and WHEN the person moves, drags or joins agent tabs, THE extension MUST keep them open where they are. | `extension/vscode/src/host/terminal/agentTerminals.ts` `AgentTerminals.createTerminal`, `AgentTerminals.tabsChanged` | none | implemented |
| TAB-6 | WHEN the editor reports an agent's tab closed for any reason but the window's shutdown, THE extension MUST end that tab's view only, MUST NOT stop the agent or ask a question, and MUST keep its card, from which the tab opens again. | `extension/vscode/src/host/terminal/agentTerminals.ts` `AgentTerminals` (its `onDidCloseTerminal` handler); `extension/vscode/src/host/framework/terminals.ts` `FrameworkTerminals.closeView` | `extension/vscode/src/test/frameworkTerminals.test.ts` `a tab's native Pin, its marked close and its group reach the agents…` | implemented |
| TAB-7 | WHEN an agent's tab closes, THE extension MUST end its Attach watch and keep nothing of the agent's output for it, and WHEN it opens again, MUST draw the agent's screen from a new watch's snapshot. | `extension/vscode/src/host/terminal/agentPty.ts` `AgentPty.close`, `AgentPty.open`, `AgentPty.take`; `extension/vscode/src/host/framework/terminals.ts` `FrameworkTerminals.closeView`, `FrameworkTerminals.openView` | `extension/vscode/src/test/frameworkTerminals.test.ts` `Attach redraws after a refused watch or lost connection…` | implemented |
| TAB-8 | THE extension MUST tell which agent a tab shows only from the editor's reports: the one tab that opens while the one terminal it opened is waiting for its tab; the active tab that becomes active within 250 ms of its terminal; and, where one agent's tab closes while its terminal stays open, the one terminal tab that opens within 1 s; IF the editor replaces its tab objects or several tabs move at once, THEN an unknown tab MUST count for no agent until it becomes active with its terminal; THE extension MUST NOT match a tab by its title. | `extension/vscode/src/host/terminal/agentTerminals.ts` `AgentTerminals.tabsChanged`, `AgentTerminals.correlate`, `AgentTerminals.groupsChanged`, `AgentTerminals.match`, `AgentTerminals.pairOf` | none | implemented |
| TAB-9 | WHEN an agent with a tab in this window ends, is removed, or starts a new run, THE extension MUST close its tab; WHEN this window's own resume of it is accepted, it MUST open a new one (TAB-2). | `extension/vscode/src/host/framework/agents.ts` `FrameworkAgents.render`, `FrameworkAgents.attach`, `FrameworkAgents.closeView`; `extension/vscode/src/host/framework/terminals.ts` `FrameworkTerminals.removePair` | none | implemented |
| TAB-10 | WHEN the editor opens a terminal with neither a shell, a pseudoterminal, a folder nor an environment of its own, under a name an agent's tab was opened with, THE extension MUST open in its group a terminal of the editor's default profile, in their common folder IF all matching open tabs belong to agents on the workspace host and identify one folder, ELSE in the editor's default folder, MUST close the copy once that terminal is in front (at most 1.5 s), and MUST NOT start an agent or change the copied agent. | `extension/vscode/src/host/framework/agents.ts` `FrameworkAgents.attach`; `extension/vscode/src/host/terminal/agentTerminals.ts` `AgentTerminals.maybeCopy`, `AgentTerminals.toShell`, `AgentTerminals.copyTabOf` | `extension/vscode/src/test/integration/journey.it.ts` `…a split of an agent's tab becomes, in the new group, an ordinary terminal…`; `extension/vscode/src/test/host.frameworkStart.test.ts` `…only folders on the workspace host are available to copied tabs in a Remote-SSH window`; `extension/vscode/src/test/windowTerminals.test.ts` `…a copied tab uses the common workspace-host folder only when every matching terminal has one` | implemented |
| TAB-11 | THE extension MUST title an agent's tab with its name, `{name} · {reference}` WHERE another running agent has the same trimmed name, or the reference alone for a blank name, but a tab whose title is the person's (TAB-12); an open tab MUST follow a change at once and a hidden one MUST show the current title when it opens; THE tab MUST NOT show the CLI's terminal title or the card's second line. | `extension/vscode/src/host/terminal/agentPty.ts` `AgentPty.tabName`, `AgentPty.label`; `extension/vscode/src/host/framework/terminals.ts` `FrameworkTerminals.setLabels`; `extension/vscode/src/core/names.ts` `repeatedNames` | `extension/vscode/src/test/integration/journey.it.ts` `New Agent with the preselected CLI creates the card and terminal at once…` (no CLI title); the repeated name: none | implemented |
| TAB-12 | WHEN an agent's tab opens, THE extension MUST create it under its TAB-11 title with no spinner frame, AND MUST give it a title only once the editor's `open` of its pseudoterminal has returned; WHEN the tab shows a title that is neither that title nor one the extension gave it, with or without a spinner frame before it, THE extension MUST take it for the person's title for that tab, MUST give that tab no title of its own, no spinner frame included, until the tab closes, MUST give it the person's title again WHEN one of its own reaches the tab after theirs, AND MUST NOT rename the agent. | `extension/vscode/src/host/terminal/agentPty.ts` `AgentPty.open`, `AgentPty.creationName`, `AgentPty.shown`, `AgentPty.say`; `extension/vscode/src/host/terminal/agentTerminals.ts` `AgentTerminals.observeNames`, `AgentTerminals.createTerminal` | `extension/vscode/src/test/agentPty.test.ts` `…a tab is created under the agent's name, or its reference without one, and told its title only once the editor has opened it`, `…a title the person gives the tab is theirs until it closes…theirs given again over a title of its own that comes after it…` | implemented |
| TAB-13 | WHEN an agent's tab opens, THE extension MUST read the icon of the agent's CLI entry in this machine's settings file, its `icon`, else its `type`, else the CLI's name, and MUST show a built-in's logo as the glyph `facade-cli-<id>` in the theme's `foreground`, a robot as `facade-robot-<color>`, and any other value as `facade-robot-pearl`. | `extension/vscode/src/host/framework/settings.ts` `entryIcon`; `extension/vscode/src/ui/presentation.ts` `cliTerminalIcon`, `knownIcon`; `extension/vscode/src/host/terminal/agentTerminals.ts` `AgentTerminals.createTerminal` | `extension/vscode/src/test/entryIcons.test.ts` `each CLI shows its entry's icon, else its type's, else its own ID…`; `extension/vscode/src/test/catalog.test.ts` `one view container and webview, startup activation, native New Agent and CLI icons…`; `extension/vscode/src/test/integration/journey.it.ts` `New Agent with the preselected CLI creates the card and terminal at once…` | implemented |
| TAB-14 | WHILE an agent's card shows a green dot (VIEW-23), THE extension MUST show before the name on its tab, from the tab's opening on, one of the frames `⠋⠙⠹⠸⠼⠴⠦⠧⠇⠏`, the next every 100 ms, and one frame still WHILE `workbench.reduceMotion` is `on`, or `auto` until the panel's page reports that the system allows motion; WHILE the dot is not green, the tab MUST show the name alone; a tab whose title is the person's (TAB-12) MUST show no frame. | `extension/vscode/src/host/framework/agents.ts` `busy`, `FrameworkAgents.attach`, `FrameworkAgents.render`; `extension/vscode/src/ui/cardView.ts` `statusOf`; `extension/vscode/src/host/framework/terminals.ts` `FrameworkTerminals.spin`; `extension/vscode/src/host/terminal/agentPty.ts` `AgentPty.spin`, `AgentPty.motionChanged`; `extension/vscode/src/host/terminal/agentTerminals.ts` `AgentTerminals.still`, `AgentTerminals.systemMotion` | `extension/vscode/src/test/host.frameworkAgentSpin.test.ts` `an agent's tab spins while its card's dot is green, from the tab's opening on, and stops otherwise`; `extension/vscode/src/test/panel.view.test.ts` `…the page says the system's reduced-motion preference with ready and as it changes…`; the still frame: none | implemented |
| TAB-15 | WHEN the person types, pastes or uses the mouse in an agent's tab, THE extension MUST send the bytes the editor's terminal gives, unchanged but for TAB-16, TAB-17 and TAB-23, with `agent.type` raw input, in order. | `extension/vscode/src/host/terminal/agentPty.ts` `AgentPty.handleInput`; `extension/vscode/src/host/framework/terminals.ts` `FrameworkTerminals.input`; `extension/vscode/src/host/framework/types.ts` `encodeTerminalInput` | `extension/vscode/src/test/integration/journey.it.ts` `…a person types English, Chinese and emoji in an agent terminal…` | implemented |
| TAB-16 | WHILE THE extension holds the focus for a mark, or steps through groups past the eighth to show a tab, it MUST NOT send any agent's CLI the keys typed into its tab, only the terminal's answers that TAB-23 lets through. | `extension/vscode/src/host/terminal/agentTerminals.ts` `AgentTerminals.borrow`; `extension/vscode/src/host/terminal/agentPty.ts` `AgentPty.muteInput`; `extension/vscode/src/base/terminalReplies.ts` `TerminalReplies.answersOnly` | none | implemented |
| TAB-17 | WHEN a mouse report the person's input gives has no measured position (`NaN` in the SGR, SGR-pixel or URXVT encodings, NUL in the default and UTF-8 ones), THE extension MUST give it the position of the last measured report of the same family, and IF there is none, THEN MUST leave it out and keep the rest of the input. | `extension/vscode/src/base/mouseReports.ts` `MouseReports.repair`; `extension/vscode/src/host/terminal/agentPty.ts` `AgentPty.handleInput` | `extension/vscode/src/test/mouseReports.test.ts` `a release sent after a clicked link took the terminal away keeps its press position…`, `one with no measured report before it is left out…`, `the last measured report gives the position…`, `pixel positions, URXVT and the character encodings are kept whole the same way` | implemented |
| TAB-18 | WHEN output for an agent's tab holds a run of private mode settings, written one right after another, that set only mouse modes (9, 1000, 1002, 1003, 1005, 1006, 1015, 1016) and leave the tab's mouse protocol and encoding as they were, THE extension MUST NOT write that run; it MUST write every other run whole and in order, MUST follow the tab's mouse from what was written since it opened or was drawn anew, `ESC c` resetting it, MUST hold a cut-off setting for the next write, and IF a cut-off end is longer than 256 characters, THEN MUST write everything as it comes until the next reset. | `extension/vscode/src/base/mouseModes.ts` `MouseModes.shown`, `MouseModes.reset`; `extension/vscode/src/host/terminal/agentPty.ts` `AgentPty.show` | `extension/vscode/src/test/mouseModes.test.ts` `Claude Code's settings again, which its first input after five seconds brings…` and the rest of its suite; `extension/vscode/src/test/agentPty.test.ts` `mouse settings its CLI writes again that change nothing never reach the terminal…` | implemented |
| TAB-19 | WHEN a file is dropped onto an agent's tab, THE editor MUST type its path only WHILE Shift is held, and THE extension MUST send it as TAB-15 does. | The editor's own drop on a terminal in the editor area; `extension/vscode/src/host/terminal/agentPty.ts` `AgentPty.handleInput` | none | implemented |
| TAB-20 | WHEN an agent's tab opens, THE extension MUST take the agent's record from `agent.inspect` for a card or Go to Agent, else from the start's or resume's answer, fail as TAB-24 says IF it has ended or is gone, and otherwise open one `watch attach` for that tab with `target`, `viewer` (the workspace's name, else the editor's), `keep_scrollback: true` and `size` WHERE the pane is at least 2 by 1; each tab MUST hold its own watch. | `extension/vscode/src/host/framework/agents.ts` `FrameworkAgents.open`, `FrameworkAgents.attach`; `extension/vscode/src/host/framework/terminals.ts` `FrameworkTerminals.watchAttach`, `screenSize`; `extension/vscode/src/host/framework/index.ts` `activateFramework` (`viewer`) | `extension/vscode/src/test/frameworkTerminals.test.ts` `Attach redraws after a refused watch or lost connection…` | implemented |
| TAB-21 | WHEN a snapshot or redraw arrives, THE extension MUST set the renderer's grid to its size before writing its screen, and WHEN the tab is drawn or its pane's size changes, it MUST send `attach.resize` on its watch with the pane's size. | `extension/vscode/src/host/framework/terminals.ts` `FrameworkTerminals.redraw`, `FrameworkTerminals.resize`; `extension/vscode/src/host/terminal/agentPty.ts` `AgentPty.setGrid`, `AgentPty.setDimensions` | `extension/vscode/src/test/frameworkTerminals.test.ts` `Attach redraws after a refused watch or lost connection…` | implemented |
| TAB-22 | WHEN THE extension sends `attach.resize`, it MUST send the window's foreground, background and cursor colors as `#rrggbb`: those its editor terminals last reported (OSC 10, 11, 12), else its theme kind's; WHEN the color theme changes, it MUST forget the reported colors, ask every open tab again and resize every tab. | `extension/vscode/src/host/terminal/terminalColours.ts` `WindowColours`; `extension/vscode/src/host/framework/terminals.ts` `FrameworkTerminals.resize`; `extension/vscode/src/host/terminal/agentTerminals.ts` `AgentTerminals` (its theme handler) | `extension/vscode/src/test/frameworkTerminals.test.ts` `Attach redraws after a refused watch or lost connection…`; `extension/vscode/src/test/integration/framework.it.ts` `a program that asks for its terminal's colours is told the dark theme's…` | implemented |
| TAB-23 | WHEN an agent's tab first opens, THE extension MUST ask it OSC 10, 11 and 12 and learn the window's colors from the answers; THE extension MUST NOT send the CLI an answer the editor's terminal types, except an answer of the kitty keyboard flags, XTVERSION, the terminal unit or a window report to a question of that kind written to that tab within 150 ms, and a cursor position report WHILE no cursor question written to that tab waits. | `extension/vscode/src/base/terminalReplies.ts` `TerminalReplies.typed`, `TerminalReplies.askedColours`, `FRESH_REPLY_MS`; `extension/vscode/src/host/terminal/agentPty.ts` `AgentPty.askColours`, `AgentPty.handleInput` | `extension/vscode/src/test/agentPty.test.ts` `an editor's colour report never reaches the program…`, `what ptyd answers itself never comes from the editor too…`, `a question of the editor's own it never answered stands for no later answer…`, `it asks the editor's terminal for its colours as it opens…`, `the editor's answers to the window's own colour questions…` | implemented |
| TAB-24 | IF opening an agent's tab fails, THEN THE extension MUST say `Facade Code could not open {0}: {1}.` with the agent’s name, the reason and the applicable next step (EXT-13). An ended agent offers Resume Agent. A removed agent offers a new start or a resume. Other reasons include `the terminal did not open in time` after 10 s, `the terminal was closed while connecting` for a tab closed first, `unable to reach {0}` with the machine's name for an unreachable machine, or Facade Framework's words. | `extension/vscode/src/host/framework/agents.ts` `openFailure`, `FrameworkAgents.targetOf`; `extension/vscode/src/host/framework/terminals.ts` `TerminalAgentError`, `FrameworkTerminals.checkOpened`, `FrameworkTerminals.unreachable`, `FrameworkTerminals.closedError` | `extension/vscode/src/test/frameworkTerminals.test.ts` `Attach redraws after a refused watch or lost connection…` (a closed tab); the others: none | implemented |
| TAB-25 | WHEN an open tab's watch disconnects, a key cannot be sent, the connection is down as it opens, or its agent's machine becomes unreachable, THE extension MUST write once, across the bottom rows of the tab without moving the cursor, `Reconnecting… Anything you type while disconnected will not be sent. Wait until the connection is restored.` wrapped to the available grid width, MUST drop keys until the next snapshot, MUST watch again WHEN the machine is reachable (after 250 ms for a watch that ended `unavailable`), and MUST redraw from the new snapshot without another line. | `extension/vscode/src/host/framework/terminals.ts` `FrameworkTerminals.suspend`, `FrameworkTerminals.setReachable`, `FrameworkTerminals.watchAttach`, `SCREEN_RETRY_MS`; `extension/vscode/src/host/terminal/agentPty.ts` `AgentPty.screenNote` | `extension/vscode/src/test/frameworkTerminals.test.ts` `Attach redraws after a refused watch or lost connection…` | implemented |
| TAB-26 | WHEN an agent's Pin in this workspace changes, from wherever, THE extension MUST put its tab's pin mark on or off at once, the tab in front or not (TAB-30 to TAB-33), and a pinned agent's tab MUST open wanting its mark. | `extension/vscode/src/host/framework/agents.ts` `FrameworkAgents.render`; `extension/vscode/src/host/framework/terminals.ts` `FrameworkTerminals.pin`; `extension/vscode/src/host/terminal/agentTerminals.ts` `AgentTerminals.pin`, `AgentTerminals.applyPin`, `AgentTerminals.create` | `extension/vscode/src/test/host.frameworkAgentPins.test.ts` `a Pin from either surface saves and updates the other…`; `extension/vscode/src/test/frameworkTerminals.test.ts` `a tab's native Pin, its marked close and its group reach the agents…` | implemented |
| TAB-27 | WHEN the person pins or unpins an agent's tab, THE extension MUST pin or unpin its agent (AGENT-17); IF that cannot be saved, THEN it MUST undo the mark and say `Facade Code could not pin {0}: {1}.` or `Facade Code could not unpin {0}: {1}.`; IF the agent cannot be pinned, THEN it MUST undo the mark. | `extension/vscode/src/host/terminal/agentTerminals.ts` `AgentTerminals.tabsChanged`; `extension/vscode/src/host/framework/agents.ts` `FrameworkAgents.tabPinned` | `extension/vscode/src/test/host.frameworkAgentPins.test.ts` `a Pin from either surface saves and updates the other…`; `extension/vscode/src/test/integration/journey.it.ts` `…Resuming opens the saved cwd and exact session ID, and its Pin and the native tab's follow…` | implemented |
| TAB-28 | WHEN the person closes an agent's tab that shows its pin mark, THE extension MUST unpin the agent and hide the tab, and IF the Unpin cannot be saved, THEN it MUST open the tab again with its mark and say `Facade Code could not unpin {0}: {1}.`; a close of a tab whose mark has not followed its Pin yet, and a tab gone with the window's shutdown, a move or the extension host's end, MUST NOT change the Pin. | `extension/vscode/src/host/terminal/agentTerminals.ts` `AgentTerminals` (its `onDidCloseTerminal` handler), `AgentTerminals.dispose`; `extension/vscode/src/host/framework/terminals.ts` `FrameworkTerminals.onDidCloseMarkedTab`; `extension/vscode/src/host/framework/agents.ts` `FrameworkAgents.markedTabClosed` | `extension/vscode/src/test/host.frameworkAgentPins.test.ts` `a Pin from either surface saves and updates the other…`; `extension/vscode/src/test/frameworkTerminals.test.ts` `a tab's native Pin, its marked close and its group reach the agents…` | implemented |
| TAB-29 | WHEN the person pins an agent from its card, the Command Palette or a key and the Pin is saved, THE extension MUST show its tab as TAB-4 does, opening a hidden one; WHEN the person unpins it, it MUST show an open tab so and leave a hidden one hidden; the mark MUST go on there without borrowing the focus; IF the Pin cannot be saved, THEN it MUST open nothing. | `extension/vscode/src/host/framework/agents.ts` `FrameworkAgents.setPinned`, `FrameworkAgents.showTab`; `extension/vscode/src/host/terminal/agentTerminals.ts` `AgentTerminals.markOne` (`shownAt`, `SHOWN_MARK_MS`) | `extension/vscode/src/test/host.frameworkAgentPins.test.ts` `a Pin from either surface saves and updates the other…`; `extension/vscode/src/test/commands.test.ts` `…a Pin or Unpin from a card that fails says…` | implemented |
| TAB-30 | WHEN a mark is due for the active group's front tab, THE extension MUST run the editor's Pin Editor or Unpin Editor there, without moving the focus. | `extension/vscode/src/host/terminal/agentTerminals.ts` `AgentTerminals.markOne`, `AgentTerminals.inFront`, `AgentTerminals.applyMark` | none | implemented |
| TAB-31 | WHEN a mark is due for a tab that is not the active group's front, THE extension MUST show it in front of its group, make its group the active one as TAB-4 does, check that it is in front, run Pin Editor or Unpin Editor, check that the tab took it, and then give back its group's former front without the focus and the person's group, active with the focus, with its former front; IF the tab does not come to the front, THEN it MUST give back the same and leave the mark for TAB-33. | `extension/vscode/src/host/terminal/agentTerminals.ts` `AgentTerminals.markOne`, `AgentTerminals.focusColumn`, `AgentTerminals.applyMark`, `AgentTerminals.giveBack`, `AgentTerminals.refront` | `extension/vscode/src/test/integration/pinsDriver.ts` (the pins journey) | implemented |
| TAB-32 | IF the person brings another tab to the front while a mark goes on, THEN THE extension MUST give nothing back over it; IF a mark's command changes another tab's mark, THEN it MUST undo that change, on a tab not known yet once it is known, and MUST NOT take it for the person's. | `extension/vscode/src/host/terminal/agentTerminals.ts` `AgentTerminals.noteFront` (`personMoves`), `AgentTerminals.applyMark`, `AgentTerminals.match` (`wrongMarks`) | none | implemented |
| TAB-33 | THE extension MUST put marks on one at a time, MUST wait up to 10 s until no tab of its own is opening, and IF a mark does not go on, THEN it MUST try it again only WHEN its tab is known anew, its Pin or Unpin is asked again, or the person brings its tab to the front. | `extension/vscode/src/host/terminal/agentTerminals.ts` `AgentTerminals.markQueue`, `AgentTerminals.quiet`, `AgentTerminals.inLane`, `AgentTerminals.failedMark` | none | implemented |
| TAB-34 | WHEN a tab THE extension could not tell becomes known, IF the person changed its mark after the agent's last Pin or Unpin, THEN THE extension MUST pin or unpin the agent as the mark says; otherwise the mark MUST follow the Pin. | `extension/vscode/src/host/terminal/agentTerminals.ts` `AgentTerminals.tabsChanged` (`strayMarks`), `AgentTerminals.match` | none | implemented |
| TAB-35 | WHEN a window activates, after a reload or an extension host restart too, THE extension MUST open the tabs of the pinned agents that run and no other agent's. | `extension/vscode/src/host/framework/index.ts` `activateFramework`; `extension/vscode/src/host/framework/agents.ts` `FrameworkAgents.restorePins` | `extension/vscode/src/test/integration/pinsDriver.ts` (the pins journey) | implemented |
| TAB-36 | WHEN the workspace's Pin restoration round is over, THE extension MUST open the pinned agents' tabs in the Pins' saved order, one at a time, each in its recorded group, the last group where that one is gone, or the active group without a record, in front of its group as the newest tab there, MUST put its mark on before the next opens, and IF a tab does not open within 10 s, THEN MUST say so (TAB-24) and go on with the next. | `extension/vscode/src/host/framework/agents.ts` `FrameworkAgents.restorePins`, `FrameworkAgents.attach`; `extension/vscode/src/host/framework/terminals.ts` `FrameworkTerminals.openPinned`; `extension/vscode/src/host/terminal/agentTerminals.ts` `AgentTerminal.openInTurn`, `AgentTerminals.markOpened`, `AgentTerminals.columnFor` | `extension/vscode/src/test/frameworkTerminals.test.ts` `a tab's native Pin, its marked close and its group reach the agents…`; `extension/vscode/src/test/integration/pinsDriver.ts` (the pins journey) | implemented |
| TAB-37 | WHILE the pinned tabs open, THE extension MUST NOT show again what a tab covered or give anything back, MUST leave the last tab opened in front of its group, that group the active one, and MUST NOT move the panel's selection; WHEN they are all open, it MUST select the last one's card, once, and WHERE none opened, MUST leave the selection as it was. | `extension/vscode/src/host/terminal/agentTerminals.ts` `AgentTerminals.uncover`, `AgentTerminals.markOne` (`opened`), `AgentTerminals.inTurn`, `AgentTerminals.markOpened` (`lastTurn`), `AgentTerminals.turnsOver`; `extension/vscode/src/host/framework/agents.ts` `FrameworkAgents.restorePins`, `FrameworkAgents.recoverLegacyPins`, each calling `FrameworkTerminals.pinnedOpened` once its pinned tabs are open | `extension/vscode/src/test/host.frameworkPinRestore.test.ts` `the selection moves once, to the last pinned tab, after all of them are open`; `extension/vscode/src/test/integration/pinsDriver.ts` (the pins journey); where none opened: none | implemented |
| TAB-38 | WHEN an agent's tab opens in a group, moves, or its group's number changes, THE extension MUST keep its group's number in the workspace's state under `facade.tabPlaces`, and `hidden` WHEN the tab closes for another reason than the window's shutdown; it MUST drop the entry WHEN the agent ends or runs again (TAB-9), and MUST keep it WHEN the window shuts down. | `extension/vscode/src/host/framework/terminals.ts` `FrameworkTerminals.place`, `PLACES_KEY`; `extension/vscode/src/host/terminal/agentTerminals.ts` `AgentTerminals.place`, `AgentTerminals.groupsChanged` | `extension/vscode/src/test/frameworkTerminals.test.ts` `a tab's native Pin, its marked close and its group reach the agents…` | implemented |
| TAB-39 | WHEN THE extension sends `agent.start`, `agent.resume` or New Agent's `cli.list` for this machine, it MUST compose `env` from the extension host's environment as the editor's terminal inherits it, then the destination folder's `terminal.integrated.env.<platform>`, then the `env` of the profile `terminal.integrated.defaultProfile.<platform>` names, each string setting, `null` removing, `${env:NAME}` read from the host and empty where unset, names caseless on Windows, and MUST NOT run a shell to read more. | `extension/vscode/src/base/terminalEnvironment.ts` `composeEnvironment`, `withHostVariables`, `setVariable`; `extension/vscode/src/host/terminals.ts` `destinationEnvironment`; `extension/vscode/src/host/framework/environment.ts` `startEnvironment`; `extension/vscode/src/host/framework/agents.ts` `FrameworkAgents.resume`, `FrameworkAgents.requestResume` | `extension/vscode/src/test/terminalEnvironment.test.ts` `each layer over the one before…`, `on Windows a variable named in any case is the same variable…`, `the host's environment is inherited as VS Code's integrated terminal inherits it…`; `extension/vscode/src/test/host.frameworkStart.test.ts` `…resuming an ended agent uses its folder’s terminal environment here and sends none to a peer` | implemented |
| TAB-40 | WHEN THE extension composes that `env`, it MUST then remove `ELECTRON_RUN_AS_NODE`, set `TERM_PROGRAM=vscode`, `COLORTERM=truecolor`, `CLAUDE_CODE_IDE_SKIP_AUTO_INSTALL=1` WHERE no layer set it, and `FACADE_HOME` to the window's Facade home; WHEN a start or resume goes to another machine, it MUST send no `env`. | `extension/vscode/src/base/terminalEnvironment.ts` `AGENT_TERMINAL_VARIABLES`; `extension/vscode/src/host/framework/environment.ts` `startEnvironment`, `AUTO_INSTALL_SWITCH`; `extension/vscode/src/host/framework/agents.ts` `FrameworkAgents.startRecord`, `FrameworkAgents.requestResume`; `extension/vscode/src/host/framework/index.ts` `activateFramework` (`listClis`); `extension/vscode/src/host/framework/agents.ts` `FrameworkAgents.resume`, `FrameworkAgents.requestResume` | `extension/vscode/src/test/terminalEnvironment.test.ts` `the VS Code adapter strips ELECTRON_RUN_AS_NODE and supplies terminal colors`; the switch, `FACADE_HOME` and another machine: none; `extension/vscode/src/test/host.frameworkStart.test.ts` `…resuming an ended agent uses its folder’s terminal environment here and sends none to a peer` | implemented |
| TAB-41 | WHEN a window activates on Facade Framework, THE extension MUST give its terminals `CLAUDE_CODE_IDE_SKIP_AUTO_INSTALL=1`, and `FACADE_HOME` WHERE Facade Code: Home is set, else none, through the environment variable collection, and MUST remove the `PATH` an earlier version added there. | `extension/vscode/src/host/framework/environment.ts` `facadeInTerminals`; `extension/vscode/src/host/home.ts` `useFacadeHome` | `extension/vscode/src/test/integration/framework.it.ts` `…the window's terminal gets FACADE_HOME and the auto-install switch but no PATH…` | implemented |
| TAB-42 | WHEN a window activates on Facade Framework, THE extension MUST set `facade.facadeCommandMissing` true IF no `facade` (with a `PATHEXT` extension on Windows) is in a folder of the PATH its terminals start with AND what Install writes is not in place: the line in one of its startup files, or on Windows `framework/bin` in the stored user PATH. | `extension/vscode/src/host/framework/environment.ts` `FacadeCommand.check`, `FacadeCommand.onTerminalPath`, `FacadeCommand.installed` | `extension/vscode/src/test/installCommand.test.ts` `Linux: offered while the command is missing…`, `not offered where facade is already on the terminals' PATH` | implemented |
| TAB-43 | WHEN the person runs Install 'facade' Command in PATH, THE extension MUST first show the modal `Install the 'facade' command in PATH?` with the button `Install` and the detail `This will add {0} to PATH in {1}. Open a new terminal to use 'facade'.`, the folder and `~/.zshrc` for zsh, else `~/.profile, ~/.bashrc`, or on Windows `This will add {0} to your user PATH. Restart VS Code to use 'facade'.`, and MUST change nothing without `Install`. | `extension/vscode/src/host/framework/environment.ts` `FacadeCommand.installFacadeCommand`, `FacadeCommand.startupFiles` | `extension/vscode/src/test/installCommand.test.ts` `Linux: offered while the command is missing…`, `macOS with zsh: the line goes to ~/.zshrc alone` | implemented |
| TAB-44 | WHEN the person chooses `Install`, THE extension MUST append `export PATH='<folder>':"$PATH"` to each startup file that lacks the line, or on Windows append the folder to the stored user PATH through `powershell.exe`, the folder only in the environment, keeping the other entries unexpanded, and announce the change; on success it MUST set `facade.facadeCommandMissing` false and say nothing; IF it fails, THEN it MUST say `Facade Code could not install the 'facade' command in PATH: {0}. Fix the reported problem and try again.` and keep the command. | `extension/vscode/src/host/framework/environment.ts` `FacadeCommand.installFacadeCommand`, `FacadeCommand.exportLine`, `ADD_TO_USER_PATH`, `FacadeCommand.publish` | `extension/vscode/src/test/installCommand.test.ts` `Linux: offered while the command is missing…`, `Windows: the folder is appended to the stored user PATH through powershell.exe…`, `a failure says why and keeps the entry` | implemented |
| TAB-45 | WHEN output for an agent's tab holds a control sequence that the editor's terminal reads as `ED` with first parameter 2, with no prefix and no intermediate, from ESC [ or C1 CSI wherever it starts, THE extension MUST write in its place that ESC [ or C1 CSI, the controls inside the sequence in their order, then `1J` and `ESC [ J`; it MUST write every other sequence, `CSI 3 J` and `CSI ? 2 J` among them, as it comes, MUST hold the parameters of a sequence that could still be such an erase, and nothing else, until its final byte, in the next write if it is cut off, dropping them when the tab opens, closes or is drawn anew, and IF they are more than 256 characters, THEN MUST write them as they come. | `extension/vscode/src/base/displayErases.ts` `DisplayErases.shown`, `DisplayErases.reset`, `IN_PLACE_ERASE`; `extension/vscode/src/host/terminal/agentPty.ts` `AgentPty.show`, `AgentPty.draw`, `AgentPty.open`, `AgentPty.close` | `extension/vscode/src/test/displayErases.test.ts` `Kiro's redraw after a resize leaves one frame and no old one in the history…` and the rest of its suite; `extension/vscode/src/test/agentPty.test.ts` `a full display erase its CLI writes reaches the terminal as an erase in place…` | implemented |

### Invariants

- An agent has at most one tab in a window, and a tab is a view: no tab action starts or stops an agent, except that
  the person's close of a marked tab unpins it.
- A tab is matched to its agent by the editor's reports, never by its title.
- A hidden tab has no watch and keeps nothing of its agent's output; each opening draws from a fresh snapshot.
- No answer of the editor's terminal reaches a CLI but the two kinds TAB-23 names.
- While the focus is borrowed for a mark, or groups are stepped through, no key reaches a CLI.
- Marks go on one at a time; a failed mark waits for a new reason to try, never a timer.
- A tab's mark changes the agent's Pin only by the person's own pin, unpin or close of that tab.
- A start or resume on another machine carries no environment of this editor.

### Change guide

| To change | Touch | Run | Update |
| --- | --- | --- | --- |
| Where tabs open, hiding, identity, copies | `extension/vscode/src/host/terminal/agentTerminals.ts` `AgentTerminals`; `extension/vscode/src/host/framework/terminals.ts` `FrameworkTerminals`; `extension/vscode/src/host/framework/agents.ts` `FrameworkAgents.attach`, `FrameworkAgents.render` | `npm run compile`, `npm test` (`frameworkTerminals.test.ts`, `host.frameworkAgentPins.test.ts`) | This file; WIN-35 for the Window Component's registrations |
| Titles, icons, renames, the spinner | `extension/vscode/src/host/terminal/agentPty.ts` `AgentPty.tabName`, `AgentPty.shown`, `AgentPty.spin`; `extension/vscode/src/base/tabSpinner.ts`; `extension/vscode/src/host/framework/agents.ts` `busy`; `extension/vscode/src/ui/presentation.ts` `cliTerminalIcon`; `extension/vscode/src/host/framework/settings.ts` `entryIcon` | `npm test` (`entryIcons.test.ts`, `catalog.test.ts`, `host.frameworkAgentSpin.test.ts`) | This file; VIEW-16 for the icons; VIEW-23 for the dot the spinner follows |
| Keys, mouse, terminal answers, display erases | `extension/vscode/src/host/terminal/agentPty.ts` `AgentPty.handleInput`, `AgentPty.show`; `extension/vscode/src/base/mouseReports.ts`; `extension/vscode/src/base/mouseModes.ts`; `extension/vscode/src/base/displayErases.ts`; `extension/vscode/src/base/terminalReplies.ts` | `npm test` (`mouseReports.test.ts`, `mouseModes.test.ts`, `displayErases.test.ts`, `agentPty.test.ts`) | This file |
| The Attach, colors, failure words | `extension/vscode/src/host/framework/terminals.ts`; `extension/vscode/src/host/terminal/terminalColours.ts`; `extension/vscode/src/host/framework/agents.ts` `openFailure` | `npm test` (`frameworkTerminals.test.ts`) | This file; CALL-5 for the operations |
| Pin marks and the pinned tabs after a reload | `extension/vscode/src/host/terminal/agentTerminals.ts` `markOne`, `giveBack`, `refront`, `markOpened`, `turnsOver`; `extension/vscode/src/host/framework/agents.ts` `restorePins`, `setPinned`, `tabPinned`, `markedTabClosed` | `npm test` (`host.frameworkAgentPins.test.ts`, `host.frameworkPinRestore.test.ts`); `FACADE_IT_ONLY=pins npm run test:integration`; `FACADE_IT_ONLY=probe` for focus evidence | This file; AGENT-17 and AGENT-23 for the Pin |
| The environment and Install | `extension/vscode/src/base/terminalEnvironment.ts`; `extension/vscode/src/host/terminals.ts`; `extension/vscode/src/host/framework/environment.ts` | `npm test` (`terminalEnvironment.test.ts`, `installCommand.test.ts`) | This file; CMD-9 for the context key |
| A word a person sees | The code above; `extension/l10n/` | `node scripts/l10n.mjs export`, then `node scripts/l10n.mjs check` | This file's words |

Run the commands from `extension/vscode/`. A change to a rule's behavior renames the tests that cover it to cite its TAB-n.

### Pitfalls

- `FrameworkTerminals.exited` has no caller (TAB-9): no exit line is drawn. `AgentTerminal.hide`
  (`AgentTerminals.hidePair`) has no caller either: only the editor closes an agent's tab, and Facade Extension removes
  one only as its agent ends.
- The spinner follows the card's dot through `extension/vscode/src/ui/cardView.ts` `statusOf` (TAB-14): a change to what makes the
  dot green changes which tabs spin. `FrameworkAgents.render` sets it only for an agent whose tab this window attached.
- `MOST_UNOPENED` (8 MiB) bounds output kept for a terminal not open yet, a case the Attach path never reaches: output
  arrives only for an open tab.
- `AgentTerminals.dispose` removes each agent before it disposes its terminal, so the editor's close reports find no
  agent and change no Pin. Reorder it and an extension host's end unpins every marked tab.
- The editor may give its groups and tabs new objects without a tab event (VS Code 1.105 rebuilds its model as a group
  opens or closes). Keep tabs by `AgentTerminals.match` and `AgentTerminals.groupsChanged`, never by a held `Tab`.
- Pin Editor and Unpin Editor act on whatever is in front when they run. `applyMark` checks the front before the
  command and undoes what landed elsewhere; a mark without those checks pins the person's file.
- Focus Nth Editor Group makes a group where none has that number: `focusColumn` checks the group exists, and closes a
  new empty group a command made anyway.
- VS Code loads its terminal component as a window opens its first terminal, and gives that terminal the focus before
  the component can take it (VS Code 1.150). `Terminal.show` does not wait for the component either, so
  `AgentTerminals.createQueuedTerminal` calls it again once the terminal is open.
- The tab's icon is looked up in this machine's settings file by the agent's CLI name, also for an agent on another
  machine.
- Test titles still cite the rules of the earlier documents that this one replaces; the rename gives them their TAB-n.
- The rewritten erase (TAB-45) differs from the editor's own erase in place in three ways, in VS Code 1.149's terminal
  (xterm.js 6.1.0-beta.337). With the cursor in the last column, that terminal's `CSI 1 J` clears the wrap flag of
  buffer line y + 1 counted from the oldest history line, y being the cursor's row: with a longer history, a history
  line loses its wrap, and a later resize or copy splits it. A marker on the cursor line stays, such as the one xterm.js
  keeps for a hyperlink (OSC 8), until the line leaves the history. And the marks of the person's Enter that Scroll to
  Previous Command and Scroll to Next Command go through stay listed, which the editor drops on `CSI 2 J` or `CSI 3 J`,
  so the first Scroll to Previous Command after the erase can go to an erased line or the top of the history. Right
  after `CSI 3 J`, as Kiro writes it, the history is empty and the editor drops those marks itself.

### Inconsistencies and open questions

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
5. **Rules without a test:** TAB-1, TAB-3, TAB-5, TAB-8, TAB-9, TAB-16, TAB-19, TAB-30, TAB-32, TAB-33 and
   TAB-34. Parts without a test: the group steps of TAB-4, the repeated name of TAB-11, TAB-14's still frame under
   reduced motion, four of TAB-24's reasons, and TAB-40's switch and `FACADE_HOME`. The focus probe
   (`FACADE_IT_ONLY=probe`, `extension/vscode/src/test/integration/focusProbe.ts`) gives evidence for TAB-16 and TAB-30 to
   TAB-37 but is no gate.
6. **Planned VS Code tab indicator (TAB-14).** On a default terminal tab, show one steady `! ` before
   the name for both waiting and error, for example `! Atlas`. The panel distinguishes the two.
   Keep the working spinner and its reduced-motion frame. Clear the prefix for idle, finished,
   unknown or disconnected agents. Leave user titles (TAB-12) and the Activity Bar count alone.
   Derive the prefix from the current state on open, update and restore, keeping it out of the
   saved name and tab identity. Check duplicate names and restored Pins. Before shipping, capture
   transitions in VS Code and check the title and neighboring tabs for movement as the prefix changes.
   This is follow-up work. The current TAB-14 still describes the shipped spinner.
