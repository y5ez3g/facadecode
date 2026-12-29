# Panel

## Guide

The panel is where a person sees their agents at work. It is one list in its own place on the activity bar: a card for
each running agent the filter shows, whatever its machine. A card says who the agent is, lights a dot only when the
agent needs the person - yellow when it requires attention, red on an error - and says on its second line the most
useful thing known: an error, what the agent requires, or the last thing sent to it and by whom. A click opens the
agent's terminal. The single-line list puts the summary beside the name and the actions under `…`.
Two-line cards put the summary below the name.

What a card says comes from Facade Framework's agents watch
([DAPI-19](../../framework/spec/interfaces/daemon-api.md)): the agents, their states and what was last sent to them are
Facade Framework's answers, which the extension shows. It adds two things of its own: `Reconnecting…` while an agent's
machine is out of reach, and Done's editor layer, a turn that ended while the agent's tab was not in front of the
person.

The panel is a webview: a **page** the editor loads in the view, made anew each time the view shows. Each page is one
**page generation**, named by the random ID it makes as it loads. The extension decides every card - which, in what
order, its dot, its words, its details, its menu - and sends the page one state; the page draws it and reports what
the person did. The extension acts only on what the current page reports, and only on the card's own agent.

This page owns the view, its title bar and `…` menu, the activity bar's badge, the empty panel, the failed-start page,
the cards and their details, accessible text, order and selection, the card menu, the look, motion, keys, the page,
its security and scrolling. Which agents the filter shows, and its picker, are [Pickers](pickers.md) (PICK-1 to
PICK-14). Starting, resuming, names, Stop and Pins are [AGENT-4 to AGENT-33](workspace-agents.md); an agent's tab is
[TAB-1 to TAB-36](terminals.md); commands and their conditions are [CMD-1 and CMD-5](interfaces/commands.md). The
island that implements this page is [Panel and pickers](../islands/panel-and-pickers.md), and the words are those of
the [glossary](../../framework/glossary.md).

```mermaid
flowchart LR
    F["Facade Framework<br/>agents watch, every machine"] -->|"a snapshot, then each change"| X["Facade Extension<br/>cards, order, filter, words"]
    X -->|"one state for each moment"| P["The page<br/>draws the cards"]
    P -->|"what the person did,<br/>with its page generation"| X
    X -->|"location.list each time details open"| F
    X -->|"the person's actions on one agent"| F
```

### Rules

**The view**

1. **VIEW-1** The panel is one webview view, `facade.agents`, in an activity-bar container of its own, `facade`, with
   Facade Code's logo for its icon: a font icon of one color, which an editor colors as it colors its own icons, and
   which keeps a gap between the logo's cards where `media/facade.svg` shades them lighter. Both are titled
   `Facade Code`, which the side bar shows in capitals. Nothing is said beside the title and the filter icon never
   changes: neither shows which filter applies. Filter Agents shows it as it opens ([PICK-1](pickers.md)).
2. **VIEW-2** The title bar holds, from left to right, Filter Agents... (`list-filter`), Resume Agent... (`history`)
   and New Agent..., whose icon is Facade Extension's own copy of the `new-session` codicon. All three appear together
   once Facade Framework is ready; while the window starts, the title bar shows none of them.
3. **VIEW-3** The view's `…` menu holds Install 'facade' Command in PATH while `facade` is neither found nor installed
   ([TAB-42](terminals.md)), then Manage Machines... once Facade Framework is ready ([PICK-47](pickers.md)), then, in a
   group of its own, Open Settings ([CMD-10](interfaces/commands.md)).
4. **VIEW-4** Until the agents watch has delivered its first snapshot and the workspace's Pins are read, or the watch
   has failed, the view shows the editor's own progress, and the page draws no card and no empty panel.
5. **VIEW-5** The activity bar's badge counts the cards the filter shows whose dot is yellow or red, its tooltip
   `1 agent requires attention` or `{0} agents require attention`. At 0 there is no badge.

**The empty panel and a failed start**

6. **VIEW-6** With no card to show, the page says why and which of its buttons to click next, as the table under
   "The empty panel" says: no agent runs, or the filter hides those that run, and how many. Its buttons have no
   ellipsis, as VS Code's welcome buttons have none, and the keyboard reaches them as any button.
7. **VIEW-7** New Agent opens New Agent ([PICK-15](pickers.md)), Resume Agent opens Resume Agent
   ([PICK-30](pickers.md)), and Show All Agents sets the filter to All ([PICK-11](pickers.md)).
8. **VIEW-8** Where Facade Framework could not start in the window, the view shows the reason in place of its progress
   and cards, in [WIN-15 to WIN-17](window.md)'s words, with a Learn More button where Windows Security blocked the
   program. That page runs no script and loads nothing.

**The cards**

9. **VIEW-9** There is one card for each running managed agent that the agents watch reports and the filter shows
   ([PICK-11](pickers.md)), whoever started it: the person, Shell, another window or another agent. A Guest has no
   card. A card leaves as soon as its agent ends, however it ended ([LIFE-15](../../framework/spec/lifecycle.md)).
10. **VIEW-10** While Facade Framework reports an agent's machine not synced or its record unreachable
    ([DAPI-19](../../framework/spec/interfaces/daemon-api.md)), or the window's agents watch is reconnecting, the
    agent's card stays and says `Reconnecting…`, with no dot. Back in step, it shows its latest content at once.
11. **VIEW-11** Agent List Style (`facade.agentListStyle`) defaults to `Single-line list` (`session`) for all users.
    The list shows a 26 px row
    with the terminal tab’s 16 px icon, the name and its optional ID, the quieter summary and a horizontal
    ellipsis menu using the toolbar’s 16 px Codicon. Hover and selection leave 5 px on each side. Inside the row
    the icon starts 8 px in, with 6 px before the name and 6 px before the summary. The summary uses the picker’s
    smaller label type and the selection foreground when selected. `Two-line cards` (`contact`) use the geometry and hover buttons below. The same content, details,
    accessible text, ordering, folder groups and selection apply to both. A style change redraws immediately.
    References to the second line mean the inline summary in the single-line list, and references to the gear mean its menu button.
12. **VIEW-12** The first line is the agent's name. No card shows its location, branch, CLI's name, model, YOLO or
    machine outside the identifying reference (VIEW-13). VIEW-33 and VIEW-38 to VIEW-39 specify the details
    and accessible text. To see a run's effective YOLO setting, use [`facade status <reference>`](../../framework/spec/interfaces/shell.md).
    An agent without a name shows its full reference, such as `a3@devbox`, in the name's place and style.
13. **VIEW-13** Compare running agents' names after trimming, with case preserved, including agents hidden
    by the filter. Each repeated name gets a middle dot and the agent ID on both local and remote folders,
    as in `Stylus · a2`. Only when two visible agents share both name and ID in Pinned or in the ungrouped list do those
    cards show their full references, as in `Stylus · a2@devbox`. Details and accessible names keep the full
    reference. The marker uses the name's type in the single-line list and the quieter label type in two-line cards.
14. **VIEW-14** In the single-line list, the name and marker together take their natural width up to 60% of the text area,
    with no character count limit. Two-line cards use the available first line. Reserve the whole marker first.
    Shorten only the name, at its end and between whole graphemes, with `…`. If even the marker alone is
    too wide, keep it intact and allow horizontal scrolling within the marker. Measure in the drawn font and
    refit as the view, font, name, marker or buttons change. Keep the original name for widening the view.
15. **VIEW-15** The single-line list uses the terminal tab glyph (TAB-13) in the theme foreground or the robot’s own colors.
    A two-line card shows the agent's icon in a circle, a built-in CLI's maker avatar, or a robot's face with its
    eyes over it. A value the extension has no image for, `custom` among them, shows the robot `facade-pearl`.
16. **VIEW-16** The icon is read from this machine's settings file as the card is drawn: the entry's `icon`, else its
    `type`, else the CLI's name ([SET-7](../../framework/spec/interfaces/settings.md)). The cards of one state are drawn
    from one reading of it, however many there are. Saving, creating or removing
    `facade.json` draws every card again, so a changed icon shows at once. Tabs and pickers show the same icon
    ([TAB-11](terminals.md), [PICK-18](pickers.md), [PICK-35](pickers.md)).
17. **VIEW-17** In two-line cards, while the pointer is over the panel, each robot's eyes look toward it: at most 4/32 of the face's width,
    the whole reach from a face and a half away, a quarter of the remaining way each frame. They keep their gaze while
    a click focuses a terminal, through selection, details, new states and scrolling, and while a menu has the pointer
    until a second after it closes; they go back to the middle when the pointer leaves the panel. Once they rest, no
    frame is computed.
18. **VIEW-18** A pinned two-line card shows a filled 14 px Pin at the top right, inset 7 px.
    A pinned single-line row shows a filled Pin only when grouping is off, centred in the menu slot.
    The passive Pin gives way to the controls without shifting the text in a single-line row. The native
    editor tab keeps its pin ([TAB-26](terminals.md)).
19. **VIEW-19** On hover or with details or a menu open, a two-line card shows info, menu and, when applicable,
    Pin or Unpin at the end of its first line. The 18 px buttons sit 2 px apart, 5 px from the top and right.
    Their 14 px icons put the Pin exactly over its passive position. The name regains the space when they hide.
20. **VIEW-20** The buttons are the pointer's alone: no Tab stop, no accessible name, no tooltip, hidden from a screen
    reader. A press on one puts the keyboard on its card, never on the button, and never reaches the card's own click.
    The keyboard reaches what they do with Shift+F10 or the menu key and with Pin Agent, Unpin Agent and Show Agent
    Details in the Command Palette ([CMD-5](interfaces/commands.md)); a screen reader hears the details in the card's
    description.
21. **VIEW-21** Each style offers Pin Agent or Unpin Agent in its card menu when applicable
    ([AGENT-17](workspace-agents.md)). The command targets that exact agent. The two-line card’s button performs the same action
    directly, with an outline for Pin and a filled icon for Unpin.

**Dot, state and second line**

22. **VIEW-22** A card's state is Facade Framework's ([MSG-48](../../framework/spec/messaging.md)), said in the words of
    the table under "Dot, state and second line". The extension adds only `Reconnecting…` and Done's editor layer. An
    error comes first, then `Reconnecting…`, then the state.
23. **VIEW-23** The dot shows activity, required attention, or an error. It pulses green while the agent starts or
    works, shows steady yellow while it requires attention, and shows red on an error. Done, Idle, Unknown, and
    `Reconnecting…` have no dot. A card out of view keeps its dot still until it comes into view.
    There is no unread dot, check mark, bold name or other badge.
24. **VIEW-24** A card is Done while Facade Framework's state is Just done
    ([MSG-49](../../framework/spec/messaging.md)), or by the editor's layer: a turn that ends while the agent's tab is
    not the active terminal, or while the window has no focus, is Done until its tab comes to the front of the focused
    window or its next turn starts.
25. **VIEW-25** The second line is one line, ending in `…` where it does not fit; the accessible label says all of it,
    and the terminal shows the rest. It says the first of six that holds: an error; `Reconnecting…`; what the agent
    requires the person for; its start; the last item sent to it; else its state's own words.
26. **VIEW-26** An error says `Error:` and what went wrong: its CLI's words, a leading `Error:` of theirs removed;
    else Facade's own reason - `Facade tools disconnected` or `Facade tools unavailable` where Facade Framework
    reports its tools disconnected or otherwise unavailable ([START-46](../../framework/spec/startup.md)),
    `startup timed out` where it gives the reason `not_ready` ([START-44](../../framework/spec/startup.md)); else
    `check terminal`.
27. **VIEW-27** What the agent requires says `Action required:` and its CLI's words, else `check terminal`, whatever
    kind of wait Facade Framework reports ([DAPI-19](../../framework/spec/interfaces/daemon-api.md)). The kind is
    Facade Framework's reading of the CLI, so the card never calls a wait an approval, a question or a sign-in.
28. **VIEW-28** A starting agent says `Starting {0}…`, `{0}` its CLI's display name (`cliDisplayName`).
29. **VIEW-29** The single-line list omits only the source emoji and its space, retaining sender names and the original text.
    Two-line cards use these marks. The last item sent is said with a mark of who sent it, from the sender Facade Framework recorded
    ([DAPI-19](../../framework/spec/interfaces/daemon-api.md)), never from a name or from how the text starts: `🧑‍💻`
    for the person, `📨` and the sender's name (falling back to the sender's alias) for another agent, `📨` alone for `facade send`, and `🔔` and a summary
    for a result. The marks are the editor's color emoji, one space before the text.
30. **VIEW-30** A result's summary sums up the sentence of Facade Framework's notice
    ([MSG-23 to MSG-26](../../framework/spec/messaging.md)) as the table under "Dot, state and second line" gives,
    else `Agent update`.
31. **VIEW-31** With nothing sent yet, the second line says `Ready for input` while idle, `Working…` while working,
    `New response` while Done and `Status unavailable: Check the terminal` while unknown.

**Details**

32. **VIEW-32** A card's details open from its ⓘ, or from Show Agent Details for the keyboard. Escape, a press
    elsewhere, the ⓘ again, the focus leaving them, a scroll of the list, the view losing the focus, the gear's menu
    and the card going close them; a scroll within them keeps them. They enter whole, all four lines written, as
    Fluent's popover does - fading in as they slide 10 px in from the ⓘ's side over 400 ms - and leave at once. The location line initially uses the last known location or the agent’s folder (VIEW-33).
33. **VIEW-33** The four detail lines show the session name, the full reference, `Started {0}`, and the agent's
    location. Each line follows its icon. The first line is the session name from the agents watch, else `-`
    ([DAPI-17](../../framework/spec/interfaces/daemon-api.md)); never the terminal title, which names no session. The extension
    draws the location from memory, using the folder as the fallback. Each opening asks the agent’s machine for the current location and updates the open details if it changed ([PICK-55](pickers.md)).
    The panel page uses no native tooltips, including on folder names (VIEW-41).
34. **VIEW-34** The details are as wide as their card, in the editor's hover colors, border and corners with Fluent's
    popover shadow. Their arrow points to the opening button. Four 26 px rows use the same icon centres and text
    start as the card. Focus adds no inner frame.
    They open 8 px below the card, or above it where they do not fit below and
    there is more room above; they keep the side they opened on while they fit there, scroll within themselves where
    neither side has room, and follow their card as it moves or the view resizes. Each line stays on one line, cut at
    its end with `…` where it does not fit, never wrapped: a person widens the panel to see more.
35. **VIEW-35** Open details follow their card with no new entrance: each new state writes again, from the card, a
    fact whose words changed, and one with selected text in it once the selection ends. Their start is said again as
    soon as its words would change. Their text can be selected.
36. **VIEW-36** `Started {0}` says how long ago the agent's run started, by the extension host's clock: `just now` under
    30 seconds, then the steps of the table under "Details", in lower case within the sentence. A start ahead of that
    clock says its date and time instead. The start is the run's `started_at`, as Facade Framework gives it.
37. **VIEW-37** The details are a nonmodal dialog named by their reference line. Show Agent Details puts the focus in
    them: the arrow keys, Page Up, Page Down, Home and End scroll them alone, Tab and Shift+Tab leave and close them,
    and Escape takes the focus back to the card. A screen reader hears `Session: {0}`,
    `Agent reference: {0}`, `Started {0}` once, and `Location: {0}`. An unavailable time uses `Start time: {0}` with a dash.

**Accessible text**

38. **VIEW-38** A card's accessible label says, separated by commas: its name, its full reference, `Pinned` where it is
    pinned, its CLI, its state's words and its second line, the second line's source said in words rather than by its
    mark: `Last input: {0}`, `Last message from agent {0}: {1}`, `Last message from the command line: {0}` or
    `Facade Code notification: {0}`.
39. **VIEW-39** A card's accessible description says `Session: {0}`, the details' first line, where it has one,
    `Agent reference: {0}`, `Started {0}` in full words using the editor language's plural forms, and `Path: {0}`,
    its folder's whole path, as of the moment the card gets the focus.
40. **VIEW-40** The folder tree is named `Agents`. Every expandable heading, including Pinned, is a level-one item.
    Grouped cards are level-two items. With grouping off, `Agents` is a listbox of options. Each card carries `aria-selected` and hides decorative icons from
    screen readers. A change of a card's state is said politely, once, in a live region, and the same words never twice.

**Order and selection**

41. **VIEW-41** Always show running workspace Pins first, once each, in roster order. Filter only the other cards.
    Group Agents By Folder (`facade.groupAgentsByFolder`, default on) shows a collapsible Pinned heading
    and one heading per folder, including its linked worktrees (PICK-11). Hide empty groups. Turning it off
    removes every heading, separator and group action. The flat list shows all matching agents, including
    those from folded folders. Switching back restores folder order and folds. A new agent goes last, a new
    Pin last among Pins and an unpinned card first among the others in its area. When a selection changes
    groups, reveal it. A state change alone never moves a card. Headings are 26 px high without outer margins.
    They use the same semibold label font (12 px, weight 600) and secondary colour. Both directions use a
    12 px chevron with a 1 px stroke, centred half a pixel below the row centre to align with the text.
    Folded headings always show a right chevron.
    Expanded headings show the same mark pointing down on hover, keyboard focus or while their menu is open.
    Reserve the same slot 4 px after the name in either state.
    Folders with the same name on a machine add the shortest distinguishing suffix of their parent paths.
    Remote folders always append the machine name or, when unknown, the machine ID. A local folder omits
    the machine. Folder headings have no tooltip.
42. **VIEW-42** On a folder, Move Up or Move Down swaps it with the next visible folder in that direction.
    Folders start in name order, then path order for ties. The first move saves a workspace order (DATA-7).
    Hidden and absent folders keep their slots across further moves. New folders go at the end in name order
    within each new batch. A returning folder resumes its slot by machine and main folder.
    A Pin moves only among Pins. A regular card moves within its folder when grouped and across folders
    when ungrouped. The Pins' order is the roster's, shared by the workspace's windows
    ([DATA-4](interfaces/storage.md)); the order of all cards is kept in the workspace's state
    ([DATA-7](interfaces/storage.md)).
43. **VIEW-43** A click selects its card at once and opens its terminal ([TAB-20](terminals.md)). A card this window's
    New Agent or Resume Agent started is selected and scrolled into view once it has opened
    ([AGENT-4, AGENT-6](workspace-agents.md)); one started elsewhere only appears. The selection follows the agent tab
    that becomes active, stays while a file or another terminal is in front, goes with its card, and is kept across
    reloads by agent reference. Selection and the keyboard's card are apart.

**The card menu**

44. **VIEW-44** A folder heading offers New Agent Here... and Resume Agent Here..., then available moves and Stop All in This Group. Pinned stays first and offers
    only Stop and Unpin All. Shift+F10 or the menu key opens the same menu as the ellipsis. Each stop command acts immediately on
    the displayed group's current members, even when folded. Folders exclude Pins. Stopping an agent from
    Pinned removes its Pin in this workspace on success (AGENT-13).
    The 20 px heading and single-line list menu buttons have equal top, bottom and right insets.
    The single-line list shows the horizontal ellipsis on hover and while its menu or details are open. Selection
    alone leaves it hidden. Only the summary gives up space for the button. The icon and name stay fixed.
    Show Agent Details leads the single-line list menu and points at the menu button. A two-line card keeps its details button.
    Both styles use the editor's native menu with Pin Agent or Unpin Agent when applicable, then Rename Agent...
    Available moves follow in their own group. Stop Agent comes last and stops the agent at once without confirmation
    ([AGENT-12](workspace-agents.md)). It acts on the card's own agent, by its machine and number.
45. **VIEW-45** No other menu opens in the panel: the person's right click opens nothing, on a card or anywhere else,
    and the webview's own Cut, Copy and Paste are never offered.
46. **VIEW-46** While a card's menu shows, the card keeps its buttons, the gear pressed. Where the editor's menu takes
    the pointer from the page, the card the pointer was on stays as under it - its buttons and its hover color - until
    the page hears of the pointer again, or 1000 ms after the menu is gone.

**Look**

47. **VIEW-47** The panel draws in the editor's theme, with the tokens and sizes of the table under "Look", in whole
    pixels, and contributes no color of its own.
48. **VIEW-48** Quieter text stays readable. In two-line cards a selected card's quieter text is drawn at 80% only where that keeps 4.5:1
    on the selection. Where a theme's quieter color is its text color, quieter text takes the text color at 75% where
    that keeps 4.5:1. The details' quieter words and icons take the text color where the quieter one reads below 4.5:1
    on their background.
49. **VIEW-49** High contrast underlines the selected name without framing the row. The card under the pointer
    while no menu shows and the button under the pointer have dashed outlines. The avatar’s edge uses
    `contrastBorder` and no quieter text fades.

**Motion**

50. **VIEW-50** A new card opens from nothing in 200 ms as it fades in, the cards below moving with it; not on the
    first draw, after a change of filter or with reduced motion.
51. **VIEW-51** A card whose agent ended normally, wholly in view, fades in 150 ms as its row closes up from its own
    height, the cards below rising with it; one out of view, cut by an edge or ending while the list glides goes at
    once.
52. **VIEW-52** Reduced motion - VS Code's `workbench.reduceMotion` or the system's preference - stills the dots'
    breathing, the cards' opening and closing, the details' entrance, the robots' eyes, the wheel's glide and the
    scrollbar's fades. The page tells the extension the system's preference, which the extension host cannot read, for
    the tabs' spinners ([TAB-11](terminals.md)).

**Keyboard**

53. **VIEW-53** The agent list is one Tab stop in both layouts. The focused heading takes it, otherwise the last card the person
    focused, the selected card or the first visible card. If all groups are collapsed it stays on a heading.
54. **VIEW-54** Up and Down include headings. Left goes to a card’s heading or collapses a group. Right opens a
    group or goes to its first card. Enter or Space on a heading toggles the group. Other keys follow VS Code’s lists, as the table under "Keys" says; a key held with Ctrl, Alt or Cmd
    is the editor's.
55. **VIEW-55** Typing goes to the next card whose name starts with what was typed, ignoring letter case and wrapping;
    characters within 750 ms of each other combine, and a Space among them is part of the name.
56. **VIEW-56** Selection uses the list background without an extra focus border. No card is outlined or framed for the focus, whether the keys, a click or the view getting the focus
    back put it there, and neither is the card a menu is open on: a card with the focus looks as it does without it.
    Where the keyboard's card goes while it has the focus, the card in its place takes the focus; where the view gets
    the focus back, the keyboard's card has it again.

**The page**

57. **VIEW-57** The extension updates the badge and context keys from the same state it sends to the visible page.
    While visible, the page gets one state per batch of changes. Facade Framework coalesces an agent's changes
    and publishes waits and errors at once ([MSG-50](../../framework/spec/messaging.md)), and what a card says reaches
    the page in the moment Facade Framework publishes it. A change to a card the filter hides, a change to a session's
    name or title alone and a state equal to the last send nothing. A report of a card left as it was costs the work of
    that card alone: the extension makes it again to compare, and only a card that changed makes the whole state again.
58. **VIEW-58** The extension applies every rule, and the page draws only what it is sent and reports what the person
    did. A card keeps its element, its face and its dot through every change of what it says, and only the parts that
    changed are written: a card a state leaves as it was is not written at all.
59. **VIEW-59** The extension sends only to the page generation that last said it is ready. What another generation
    says, late, is not acted on, and what was sent to another does nothing on the page made since.
60. **VIEW-60** An action on a card names the card's agent and an action ID of its page. The extension acts on that
    agent while it runs and never on another, and sends the outcome to the page that asked alone. A click highlights
    its card at once; an open that fails gives the highlight back to the selected card.
61. **VIEW-61** Each side refuses a message it does not know: another type, a missing field, a field of another type,
    or any other field. The extension logs what it refused; the page tells the extension what it refused.
62. **VIEW-62** Switching to another sidebar view keeps the agent list in memory. While hidden, the panel's badge
    and commands stay current. On return the page receives the list settings and the latest changed state
    before pending commands run. If VS Code replaces the page, the new one restores folded groups, the scroll
    position and the keyboard's card where still listed, without taking focus.

**Page security**

63. **VIEW-63** The page loads only the extension's own bundled styles, page script and images, under the policy
    `default-src 'none'; style-src <cspSource>; img-src <cspSource>; font-src <cspSource>; script-src 'nonce-<nonce>';`, with a new nonce of
    16 random bytes for each page.
64. **VIEW-64** Every word from outside - a CLI's, an agent's, a person's, a folder's - is drawn as text, never as HTML
    or a command link, and the words embedded in the page have `<` escaped. The page fetches nothing.

**Scrolling**

65. **VIEW-65** The wheel scrolls the list as it does a VS Code list, by VS Code's own code ported: 50 px a line times
    `workbench.list.mouseWheelScrollSensitivity`, `workbench.list.fastScrollSensitivity` times more with Alt, along the
    main direction alone, in whole pixels. The list takes every wheel but Ctrl's, which the editor keeps, so nothing
    scrolls past its ends. A horizontal wheel over a card whose marker alone exceeds the available width
    scrolls that marker (VIEW-14).
66. **VIEW-66** With `workbench.list.smoothScrolling`, a physical mouse wheel's scroll glides for 125 ms, easing out, by
    VS Code's own test of what is a mouse wheel; a key or any other scroll ends the glide where it is.
67. **VIEW-67** The list scrolls natively, the browser's scrollbar hidden under VS Code's list scrollbar drawn over the
    right edge: 10 px wide with square corners, or 8 px with rounded corners where `workbench.experimental.modernUI` is
    on, in the `scrollbarSlider` colors. It takes no width, shown or not, and is absent where nothing overflows.
68. **VIEW-68** The scrollbar shows while the pointer is over the view or drags it, and for 500 ms after a scroll; it
    appears in 100 ms and fades in 800 ms. A release outside the view, a cancelled drag or the window losing the focus
    never leaves it shown.
69. **VIEW-69** A click on the track centers the slider there, or moves one page where `workbench.list.scrollByPage` is
    on. A drag holds the pointer outside the view; on Windows, moving more than 140 px sideways puts the list back
    where the drag began.
70. **VIEW-70** The page and its scrollbar fit the part of the view the editor really shows, its rounded clip
    included, at every display scale: the last card, both ends of the scrollbar and its whole width stay visible, and
    the list keeps its 4 px sides.

### The empty panel

| Why | Says | Buttons |
| --- | --- | --- |
| The agents watch reports no running managed agent, whatever the filter and whether a folder is open | `No agents are running. Start a new agent or resume a previous session.` | New Agent (primary), Resume Agent (secondary) |
| The filter shows no card while agents run elsewhere | `The current filter hides the only running agent.` or `The current filter hides all {0} running agents.` | Show All Agents (primary), New Agent (secondary) |

The words wrap; each button is as wide as the view, at most 300 px, the buttons 8 px apart. No folder is needed: New
Agent starts where [PICK-16](pickers.md) says. There is no field for writing to agents.

### A card

The single-line list shows the name and reference in the 13 px body font and the summary in the 12 px label font.
Its 16 px icon has a 6 px status dot at the bottom right with a 1 px ring in the row's color (VIEW-23).
The following dimensions apply to two-line cards.

| Part | Value |
| --- | --- |
| Card | At least 44 px tall; padding 8 px at the top, bottom and left and 9 px at the right; 4 px corners |
| Avatar | A 28 px circle, 8 px before the text, with a 1 px inner edge of the text color at 14%, never an opaque border over the icon |
| Dot | 10 px at the avatar's bottom right, 1 px outside it, in a 2 px ring of the color the row shows |
| First line | The name, 13 px; where it repeats, the marker (VIEW-13), 12 px and quieter, 4 px after it |
| Buttons | 18 px each, 2 px apart, 5 px from the card's top and right, each a 14 px icon with 2 px round it |
| Second line | 12 px, quieter, one line ending in `…` |
| The two lines | 8 px from the first's baseline to the second's capitals, together centered on the avatar; accents and descenders never cut |

The maker avatars in `media/agents` are `avatar-claude.png`, `avatar-codex.png`,
`avatar-antigravity.png` (`agy`), `avatar-muse.png`, `avatar-opencode.png`, `avatar-pi.png`, `avatar-devin.png`,
`avatar-grok.png`, `avatar-kiro.png` (`kiro-cli`), `avatar-qoder.png`, `avatar-omp.png`, `avatar-copilot.png` and
`avatar-kimi.png`. The `kimi` image is available for display. New Agent lists only the available entries
returned by Facade Framework (PICK-18). With Framework 0.1.1, an added entry named `kimi` of type `custom`
keeps its configured icon or the pearl robot when this machine can read the entry (VIEW-16). Remote
agents use this same local lookup. Without a matching entry, the name can select the Kimi Code icon.

A robot `facade-<color>` is `robot-<color>-face.svg` with `robot-eyes.svg` over it, for each of the 16 robots.

The buttons on two-line cards use the editor’s `info` and `gear` icons. At rest they are in the quieter color, at 80% on a selected card; under the pointer or pressed, in
`icon.foreground` on `toolbar.hoverBackground` or `toolbar.activeBackground`. The overlay scrollbar may cover the last
button's hover color, never its icon.

### Dot, state and second line

Facade Framework decides the state ([MSG-48](../../framework/spec/messaging.md)); the extension gives each its dot
and words.

| Dot | State's words | Facade Framework's state |
| --- | --- | --- |
| Green, breathing | `Starting` | `starting` |
| Green, breathing | `Working` | `working` |
| Yellow, steady | `Action required` | `waiting_for_you` |
| Red | `Error` | `error` |
| None | `Done` | `just_done`, or the editor's layer |
| None | `Idle` | `idle` |
| None | `Unknown` | `unknown`, or any other |
| None | `Reconnecting…` | None: the extension's own (VIEW-10) |

The green dot breathes every 1.8 s, an overlay of the row's own color going from 0 to 65% and back, by opacity alone.

Done has two deciders: Facade Framework's `just_done` ([MSG-49](../../framework/spec/messaging.md)), and the editor's
layer, the extension's own. For that layer a turn ends where Facade Framework's state goes from `working` to `idle`,
and the next starts where it is `working` again.

| A turn ends while | Done until |
| --- | --- |
| The agent's tab is not the active terminal, or the window has no focus | Its tab comes to the front of the focused window, or its next turn starts |

The second line says the first of these that holds:

1. An error, red:

   | Facade Framework reports | Second line |
   | --- | --- |
   | An error with its CLI's words | `Error: {0}`, its words, a leading `Error:` of theirs removed |
   | Its Facade tools disconnected ([START-46](../../framework/spec/startup.md)) | `Error: Facade tools disconnected` |
   | Its Facade tools unavailable otherwise (START-46) | `Error: Facade tools unavailable` |
   | The reason `not_ready` ([START-44](../../framework/spec/startup.md)) | `Error: Startup timed out` |
   | An error without words | `Error: Check the terminal` |

2. Its machine out of reach: `Reconnecting…`.
3. It requires the person, yellow, whatever kind of wait Facade Framework reports
   ([DAPI-19](../../framework/spec/interfaces/daemon-api.md)): `Action required: {0}` with its CLI's words, else
   `Action required: Check the terminal`.

4. It starts, green: `Starting {0}…`, such as `Starting Codex…` or `Starting Codex · work…`.
5. The last item sent:

   | Sent by, as Facade Framework records it ([DAPI-19](../../framework/spec/interfaces/daemon-api.md)) | Second line | Accessible label |
   | --- | --- | --- |
   | The person (`human`) | `🧑‍💻 {0}` | `Last input: {0}` |
   | Another agent, by its ID | `📨 {0}: {1}`, the sender's recorded name, else its sender alias, else `-` | `Last message from agent {0}: {1}` |
   | The command line (`command_line`), such as `facade send` | `📨 {0}` | `Last message from the command line: {0}` |
   | Facade Framework (`facade`): a result | `🔔 {0}`, its summary | `Facade Code notification: {0}` |

6. Nothing sent yet: `Ready for input`, `Working…`, `New response` or `Status unavailable: Check the terminal`.

| Facade Framework's notice | Summary |
| --- | --- |
| Waiting ([MSG-24](../../framework/spec/messaging.md)): for permission, an answer, a sign-in or the person | `{0} requires attention` |
| Error (MSG-24), its Facade tools unavailable or any other | `{0} encountered an error` |
| Ended ([MSG-25](../../framework/spec/messaging.md)): stopped, crashed or ended | `{0} stopped`, `{0} crashed`, `{0} ended` |
| Start result ([MSG-26](../../framework/spec/messaging.md)) | `{0} started` |
| Failed send ([MSG-23](../../framework/spec/messaging.md)) | `Message to {0} failed`, the recipient's reference, such as `a3@devbox` |
| Any other | `Agent update` |

`{0}` is the other agent's name as the notice gives it.

### Details

| Icon | Line | A screen reader hears |
| --- | --- | --- |
| `comment-discussion` | The CLI's session name (`session_name`) from the agents watch ([DAPI-17](../../framework/spec/interfaces/daemon-api.md)), else `-`. The terminal title is never shown here: it is the CLI's own words and names no session. | `Session: {0}` |
| `tag` | The full reference, such as `a3@devbox` | `Agent reference: {0}` |
| `clockface` | `Started {0}` | `Started {0}` or `Start time: -` |
| `repo`, `worktree` or `folder` | Its folder name and, in quieter text, its context as [PICK-5](pickers.md) writes it, with ` · {machine}` for an agent on another machine | `Location: {0}` |

Each fact uses 13 px text and a 16 px icon centred in a 26 px row. The rows share their card's columns.
The text stays on one line, cut at its end with `…` where it does not fit. The location name and context
are cut together. Details whose card has no location yet stay unseen while the extension reads it, then
enter with all four lines. Show Agent Details acts on the selected card while it is shown
([CMD-7](interfaces/commands.md)) and opens nothing for a card gone meanwhile.

The table shows the English wording. The full forms use the editor language's relative-time grammar.

| Age | Shown | Heard |
| --- | --- | --- |
| Under 30 s | `just now` | `just now` |
| Under a minute | `{0} seconds ago` | `{0} seconds ago` |
| Under an hour | `{0} minute ago`, `{0} minutes ago` | `{0} minute ago`, `{0} minutes ago` |
| Under a day | `{0} hour ago`, `{0} hours ago` | `{0} hour ago`, `{0} hours ago` |
| Under a week | `{0} day ago`, `{0} days ago` | The same |
| Under 30 days | `{0} week ago`, `{0} weeks ago` | `{0} week ago`, `{0} weeks ago` |
| Under 365 days | `{0} month ago`, `{0} months ago` | `{0} month ago`, `{0} months ago` |
| Later | `{0} year ago`, `{0} years ago` | `{0} year ago`, `{0} years ago` |
| Ahead of the clock | The locale's date and time | The same |

Each unit is rounded. Open details say their start again where its words change: at 30 rounded seconds, each second
up to a minute, each half minute the minutes round up, then each minute. `Started 5 minutes ago` is kept on one line.

### Keys

| Key | Does |
| --- | --- |
| Tab, Shift+Tab | Leaves the list, which is one Tab stop |
| Up, Down, Home, End | The card before or after, the first or the last |
| Page Up, Page Down | As many cards as are wholly in view, less one, at least one |
| Enter, Space | Opens the card, as a click does |
| F2 | Rename Agent ([AGENT-10](workspace-agents.md)) |
| Shift+F10, the menu key | The card's menu, under its gear |
| A character | The next card whose name starts with what was typed |
| Escape | Closes the details |

Each move scrolls its card into view as little as it takes and ends a wheel's glide. The extension contributes no key
binding ([CMD-8](interfaces/commands.md)).

### Look

| Part | Token or value |
| --- | --- |
| Text, quieter text | `foreground`, `descriptionForeground` |
| Card under the pointer | `list.hoverBackground`, `list.hoverForeground` |
| Selected card | `list.activeSelectionBackground`, `list.activeSelectionForeground`, also once the panel loses the focus |
| Dots | `charts.green`, `charts.yellow`, `charts.red` |
| Empty panel's buttons | `button.*`, a secondary one `button.secondary*` |
| A card's buttons | `toolbar.hoverBackground`, `toolbar.activeBackground`, `icon.foreground` |
| Details | `editorHoverWidget.background`, `editorHoverWidget.foreground`, `editorHoverWidget.border`, shadow `widget.shadow` |
| Scrollbar | `scrollbarSlider.background`, `.hoverBackground`, `.activeBackground`; track `scrollbar.background`, else none |
| Type | The workbench font: 13 px, 12 px for the quieter lines |
| Corners | `cornerRadius.small`, 4 px where the theme has none |

### Motion

| What moves | How | Not |
| --- | --- | --- |
| A new card | Opens from nothing as it fades in, the cards below moving with it: 200 ms, `cubic-bezier(0,0,0,1)` | On the first draw, after a change of filter |
| A card whose agent ended normally | Fades as its row closes up from its own height: 150 ms, `cubic-bezier(1,0,1,1)` | Out of view, cut by an edge, or while the list glides |
| Details | Fade in as they slide 10 px in from the ⓘ's side: 400 ms, `cubic-bezier(0,0,0,1)`; leave at once | - |
| A green dot | Its overlay breathes from 0 to 65% and back every 1.8 s | - |
| A robot's eyes | A quarter of the remaining way each frame | - |
| A mouse wheel's scroll | Glides 125 ms, cubic ease-out | Without `smoothScrolling`, or for a touchpad |
| The scrollbar | Appears in 100 ms, fades in 800 ms, linear | - |

With reduced motion nothing moves: each part appears, goes or stays at once, and the eyes rest in the middle.

### The page

| From | Message | Says |
| --- | --- | --- |
| The page | `ready` | It has loaded; with the system's reduced-motion preference |
| The page | `motion` | The system's preference changed |
| The page | `act` | What the person did, with an action ID: `open`, `rename`, `pin` or `unpin` on a card's agent; `new`, `resume` or `showAll` from the empty panel |
| The page | `inspect` | A card's details opened without its location: where its agent works is wanted |
| The page | `error` | Something failed in the page, for the extension's log |
| The extension | `state` | The one state, with the extension host's clock as it was sent |
| The extension | `scrolling` | The list settings and the window's zoom, before the first state and as they change |
| The extension | `details` | Show Agent Details' agent |
| The extension | `inspected` | Where the card's agent works, read for its details |
| The extension | `outcome` | An action's result: done, `gone` or `failed` |

Every message carries its page generation. A state holds its revision, whether the panel is loading, the shown cards in
order, how many agents run and how many the filter hides, why the panel is empty, the filter's key and the agents whose
run ended normally since the last state.

| Setting the page follows | Default | Used by |
| --- | --- | --- |
| `workbench.list.mouseWheelScrollSensitivity`, `workbench.list.fastScrollSensitivity` | 1, 5 | VIEW-65 |
| `workbench.list.smoothScrolling` | false | VIEW-66 |
| `workbench.list.scrollByPage` | false | VIEW-69 |
| `workbench.experimental.modernUI` | false | VIEW-67, VIEW-70 |
| `window.zoomLevel` | 0 | VIEW-66: a wheel's movement taken out of the zoom |
| `workbench.reduceMotion`, which VS Code marks on the page | `auto` | VIEW-52 |

A value that is not a number takes VS Code's default. Where `workbench.experimental.modernUI` is on, the scrollbar
keeps 2 px from its ends and 1 px from the right edge.

### Scenarios

- You open the panel while three agents run: one you started, one Shell started in this folder and a helper the first
  started. You see three cards, the newest last, each with its CLI's avatar; the helper's terminal stays closed.
- `Ada` asks for permission to run the tests. Its dot turns yellow, its second line says
  `Action required: Run tests?`, and the activity bar shows 1, `1 agent requires attention`.
- You type `fix the login bug` in Ada's terminal. Its card says `🧑‍💻 fix the login bug`, the dot green and breathing.
  Another agent then sends Ada `tests pass`: the card says `📨 Bolt: tests pass`.
- Ada's turn ends while you read a file. Its dot goes out and a screen reader hears it Done; when you bring Ada's tab
  to the front, it is Idle again.
- Two agents are named `Ada`. The cards show `Ada · a3` and `Ada · a7`.
- `gpu` stops answering. Its agents' cards say `Reconnecting…`; once it answers, they show their latest content.
- You click a card's ⓘ. At once you see the title its CLI set, `a3@devbox`, `Started 5 minutes ago` and `fix-login`
  with `facadecode` after it; Escape closes them.
- You set `"icon": "facade-blue"` on `Codex · work` and save `facade.json`. Its cards show a blue robot at once.
- The filter checks `api` on `gpu`, where nothing runs now. You see `No agents match the current filter, but 2 agents are running elsewhere. Click Show All Agents to view them, or New Agent to start one.`, Show All Agents and New Agent.
- You press F2 on a card and Rename Agent opens; Shift+F10 opens its menu under its gear.
- You hide the panel and show it again. It is scrolled where it was, the keyboard on the same card.

### Why it works this way

- Agents start agents, many at a time, so the panel lights only what needs the person: a finished turn stays quiet,
  and the badge counts only yellow and red.
- Unknown and `Reconnecting…` are never red: neither asks anything of the person, and one machine's lost connection
  would turn every card on it red at once.
- Done has an editor's layer because only the editor knows whether the agent's tab is in front of the person.
- The extension applies every rule and the page only draws, so the rules live in one place and a new page draws the
  same cards. Retaining one page costs memory but avoids an empty sidebar and a flash of the host focus outline
  while VS Code loads a replacement on each switch.
- Page generations keep late replies from reaching a different page if VS Code replaces the webview.
- A card's buttons are the pointer's alone; the keyboard has F2, Shift+F10, the menu key and the Command Palette, so
  the list stays one Tab stop.
- A right click opens nothing: on macOS it leaves an inactive window inactive, and the editor then shows the menu in
  the active window, while a left click activates its own window first.
- An agent on another machine is not marked: the machines a person reaches are one place to work.
- The wheel and the scrollbar are VS Code's own code, so the panel scrolls as every list beside it does.
- No card is outlined for the focus: an outline also showed where the person had not used the keys, such as when
  the view got the focus back, and the list is used with the pointer. One can come back if people ask for it.
- New Agent's icon is bundled: VS Code has the `new-session` codicon only from 1.111, after the extension's minimum
  editor.
- The icon is read from `facade.json` as each card is drawn, so a save shows at once and nothing kept goes stale.

### Not done

- No unread dot, check mark, bold name or other badge; no queue of agents needing attention and no command to go to
  the next one.
- No location, branch, CLI, model or YOLO on a card, and no tooltip for text a card cuts off.
- No grouping by creation tree. Each group stop affects only the chosen group.
- No agent menu outside a card and no right-click menu.
- No field for writing to an agent: the terminal is where the person types.
- No mark of which filter applies.
- No page for a missing Window Component: without one, stale tab cleanup is skipped ([WIN-33](window.md)).

## Reference

### Rules

| ID | Rule (EARS, RFC 2119) | Implementation | Test | Status |
| --- | --- | --- | --- | --- |
| VIEW-1 | THE extension MUST contribute one activity-bar container `facade`, titled `Facade Code` with the icon `$(facade-logo)`, U+E100 of `media/facade-logo.woff`, holding one webview view `facade.agents` named `Facade Code`, and MUST NOT say anything beside the view's title or change the filter icon, whatever the filter. | `extension/vscode/package.json` `contributes.viewsContainers`, `contributes.views`, `contributes.commands`, `contributes.icons`; `extension/vscode/scripts/logo-icon.py`; `extension/vscode/src/ui/catalog.ts` `PANEL_VIEW`; `extension/vscode/src/ui/panel.ts` `PanelView.publish` | `extension/vscode/src/test/catalog.test.ts` `one view container and webview, startup activation…`; `extension/vscode/src/test/panel.view.test.ts` `…the badge counts the shown cards whose dot is yellow or red…` | implemented |
| VIEW-2 | THE view's title bar MUST show Filter Agents... (`$(list-filter)`), Resume Agent... (`$(history)`) and New Agent... (`$(facade-new-agent)`, U+EC84 of `media/codicons.woff`), in that order, all three only WHILE `facade.implementation` is `framework`. | `extension/vscode/package.json` `contributes.menus` `view/title`, `contributes.icons`; `extension/vscode/src/host/service.ts` `activateFacade` | `extension/vscode/src/test/catalog.test.ts` `menus and their conditions are…`, `one view container and webview, startup activation…`; `extension/vscode/src/test/webview.test.ts` `New Agent's own icon draws where codicons'…` | implemented |
| VIEW-3 | THE view's `…` menu MUST list Install 'facade' Command in PATH WHILE `facade.facadeCommandMissing` holds, then Manage Machines... WHILE `facade.implementation` is `framework`, then, after a separator, Open Settings. | `extension/vscode/package.json` `contributes.menus` `view/title` (groups `1_facade`, `9_configure`) | `extension/vscode/src/test/catalog.test.ts` ``…the view's native `…` menu is Install 'facade' Command in PATH while offered…`` | implemented |
| VIEW-4 | WHILE the agents watch has not delivered its first snapshot, or the workspace's Pins are not read, and the watch has not failed, THE view MUST show the editor's view progress, and THE page MUST draw no card and no empty panel. | `extension/vscode/src/ui/panel.ts` `PanelView.showLoading`; `extension/vscode/src/ui/model.ts` `PanelModel` (`loading` until `ready` settles); `extension/vscode/src/host/framework/agents.ts` `FrameworkAgents.loadWorkspace`; `extension/vscode/src/webview/panel.ts` `renderList` | `extension/vscode/src/test/model.test.ts` `…until the agents watch loads it is loading and says no empty state…`; `extension/vscode/src/test/panel.view.test.ts` `the view shows its own progress while this window's runs are not yet known…`; `extension/vscode/src/test/webview.test.ts` `…the empty panel says why…` | implemented |
| VIEW-5 | WHEN a state is published, THE extension MUST set the view's badge to the number of shown cards whose dot is yellow or red, with the tooltip `1 agent requires attention` or `{0} agents require attention`, and MUST set none for 0. | `extension/vscode/src/ui/panel.ts` `PanelView.publish` | `extension/vscode/src/test/panel.view.test.ts` `…the badge counts the shown cards whose dot is yellow or red…` | implemented |
| VIEW-6 | WHEN the agents watch has loaded and the filter shows no card, THE page MUST say `No agents are running. Start a new agent or resume a previous session.` with New Agent (primary) and Resume Agent (secondary) IF the agents watch reports no running managed agent, ELSE `The current filter hides the only running agent.` or `The current filter hides all {0} running agents.`, with Show All Agents (primary) and New Agent (secondary); its buttons MUST have no ellipsis and MUST take the keyboard's focus as buttons do. | `extension/vscode/src/ui/model.ts` `PanelModel.compute` (`empty`, `hidden`); `extension/vscode/src/webview/panel.ts` `emptyParts`, `renderEmpty`; `extension/vscode/src/webview/dom.ts` `button`; `extension/vscode/src/ui/panel.ts` `PanelView.html` | `extension/vscode/src/test/model.test.ts` `…until the agents watch loads it is loading and says no empty state…`; `extension/vscode/src/test/webview.test.ts` `…the empty panel says why…`; `extension/vscode/src/test/panel.view.test.ts` `…the empty panel's words name the buttons beside them to click…`; `extension/vscode/src/test/integration/journey.it.ts` `…the filtered empty page counts the others and Show All Agents shows them…` | implemented |
| VIEW-7 | WHEN the person chooses New Agent, Resume Agent or Show All Agents in the empty panel, THE extension MUST open New Agent as its command does (PICK-16), open Resume Agent, or set the filter to All. | `extension/vscode/src/ui/commands/panel.ts` `registerPanelUi` (`act`: `new`, `resume`, `showAll`); `extension/vscode/src/webview/panel.ts` `emptyParts` | `extension/vscode/src/test/panel.view.test.ts` `what the person did on the page goes to the panel's actions with its card's run…`; `extension/vscode/src/test/catalog.test.ts` `…New Agent from the filtered empty panel passes no location to the launch flow`; `extension/vscode/src/test/integration/journey.it.ts` `…the filtered empty page counts the others and Show All Agents shows them…` | implemented |
| VIEW-8 | IF Facade Framework could not start in the window, THEN THE view MUST show, in place of its progress and cards, the failure's words as WIN-15 to WIN-17 gives them and, IF Windows Security blocked the program, a Learn More button, from a page that runs no script, loads no resource and escapes its text. | `extension/vscode/src/host/service.ts` `sayActivationFailed`, `failurePage`, `escaped` | `extension/vscode/src/test/host.activation.test.ts` `a Windows block points Learn More to facadecode.com's Windows Security page…`; `extension/vscode/src/test/integration/frameworkMultiWindow.ts` `incompatibleActivation` | implemented |
| VIEW-9 | THE extension MUST show one card for each running managed agent that the agents watch (DAPI-19) reports and the filter shows, and none for a Guest; WHEN an agent ends, THE extension MUST remove its card. | `extension/vscode/src/host/framework/agents.ts` `FrameworkAgents.render`; `extension/vscode/src/host/framework/agentFacts.ts` `agentFacts`; `extension/vscode/src/ui/model.ts` `PanelModel.compute` | `extension/vscode/src/test/integration/framework.it.ts` `…a stop from the command line and a crash keep the Pin, the card leaving each time…` | implemented |
| VIEW-10 | WHILE the window's agents watch is disconnected, or Facade Framework reports an agent's machine not synced or its record unreachable (DAPI-19), THE extension MUST keep the agent's card with the state `Reconnecting…` and no dot; WHEN the machine is in step again, THE card MUST show the agent's latest record. | `extension/vscode/src/host/framework/agents.ts` `FrameworkAgents.machineState`, `FrameworkAgents.markUnreachable`, `FrameworkAgents.unreachable`, `FrameworkAgents.snapshot`; `extension/vscode/src/core/status.ts` `cardStateOf` | `extension/vscode/src/test/cardView.test.ts` `…an unreachable machine says Reconnecting… over what it requires and what was sent…`; the reading of the watch's machine states: none | implemented |
| VIEW-11 | THE page MUST default to `Single-line list` (26 px row with 5 px side margins, 16 px terminal tab glyph, name and optional marker up to 60% of the text area, inline summary, 16 px toolbar ellipsis from U+EA7C of `media/codicons.woff`) and switch on changes to `facade.agentListStyle`. In two-line cards it MUST draw a card as two lines beside a 28 px round avatar with its dot, at least 44 px tall, padded 8 px at the top, bottom and left and 9 px at the right, with 4 px corners, the avatar 8 px before the text, the lines 8 px apart and centered on the avatar, each trimmed to its capitals and baseline without cutting a glyph, in whole pixels. | `extension/vscode/media/panel.css` `.item`, `.avatar`, `.body`, `.line`, `.name`, `.title`; `extension/vscode/src/webview/panel.ts` `make` | `extension/vscode/src/test/webview.test.ts` `…first-line bounds survive narrow widths, theme changes and zoom scales`, `…a repeated name yields to its full marker…` | implemented |
| VIEW-12 | THE page MUST show the agent's name as a card's first line, or its full reference in the name's style WHERE it has no name, and MUST NOT show on a card its location, branch, CLI's name, model, YOLO or machine outside the identifying reference (VIEW-13). | `extension/vscode/src/ui/cardView.ts` `cardOf`; `extension/vscode/src/webview/panel.ts` `update`, `refit` | `extension/vscode/src/test/webview.test.ts` `…a repeated name yields to its full marker…`, `…an agent without a name is said by its full reference when its state changes`; `extension/vscode/src/test/cardView.test.ts` `…a card is its name and full reference…` | implemented |
| VIEW-13 | WHEN a nonempty name repeats after case-sensitive trimming among all running cards including hidden ones, THE panel MUST append `· ` and the short agent ID 4 px after it. Visible cards with matching names and IDs MUST use full addresses in Pinned and in the flat list. Details and accessible labels MUST retain the full reference. The marker MUST use the name's 13 px style in the single-line list and the quieter 12 px style in two-line cards. | `extension/vscode/src/core/names.ts` `repeatedNames`; `extension/vscode/src/ui/model.ts` `PanelModel.compute`, `PanelModel.repeated`; `extension/vscode/src/ui/cardView.ts` `cardOf`; `extension/vscode/src/webview/panel.ts` `update` | `extension/vscode/src/test/model.test.ts` `…equal names among all of this window's cards each show their short ID…`; `extension/vscode/src/test/webview.test.ts` `…a state the extension sends is drawn whichever of a card's fields it has…`, `…Pin and Unpin refit the same card…` | implemented |
| VIEW-14 | In the single-line list THE page MUST use at most 60% of the text area for name and marker together, without a fixed character limit. In both styles THE page MUST reserve the unabridged marker before fitting the name, allow horizontal scrolling within a marker too wide to fit alone, truncate only the name at its end with `…` between whole graphemes, collapse runs of white space, and refit from the original when its content, font or available space changes. | `extension/vscode/src/webview/cardLayout.ts` `fitCardTop`; `extension/vscode/src/webview/panel.ts` `fitPlaces`, `refit` | `extension/vscode/src/test/webview.test.ts` `…a repeated name yields to its full marker…`, `…first-line bounds survive narrow widths, theme changes and zoom scales` | implemented |
| VIEW-15 | In the single-line list THE page MUST draw the tab glyph from `media/agent-icons.woff` or `media/robots.woff` (TAB-13). In two-line cards THE page MUST draw an agent's avatar as a 28 px circle with a 1 px inner edge of the text color at 14%, of `contrastBorder` in high contrast, showing the built-in's maker avatar for a built-in's icon, the robot's face with `robot-eyes.svg` over it for `facade-<robot>`, and `facade-pearl`'s for any other value. | `extension/vscode/src/ui/cardView.ts` `avatarOf`; `extension/vscode/src/base/robot.ts` `robotOf`, `PROGRAM_ICON`; `extension/vscode/src/webview/dom.ts` `face`; `extension/vscode/media/panel.css` `.face` | `extension/vscode/src/test/cardView.test.ts` `avatars: each built-in's maker avatar and each robot…`; `extension/vscode/src/test/webview.test.ts` `a robot's face is its face with its eyes over it…`, `a card's face is its CLI's maker avatar…` | implemented |
| VIEW-16 | WHEN a card is drawn, THE extension MUST take the icon of its agent's CLI from this machine's settings file as it is then: the entry's `icon`, else its `type`, else the CLI's name, AND MUST draw the cards of one state from one reading of it; WHEN `facade.json` is saved, created or removed, THE extension MUST draw every card again. | `extension/vscode/src/host/framework/settings.ts` `entryIcon`, `entryIcons`; `extension/vscode/src/host/framework/index.ts` `activateFramework` (`icon`, `settingsWatcher`); `extension/vscode/src/ui/commands/panel.ts` `registerPanelUi`, `FrameworkUiDeps.icons`; `extension/vscode/src/ui/model.ts` `PanelModel.refresh`, `PanelModel.compute` | `extension/vscode/src/test/entryIcons.test.ts` `each CLI shows its entry's icon, else its type's, else its own ID…`, `saving, creating or removing facade.json draws the cards again…`, `the cards' icons come from one reading of facade.json…`; `extension/vscode/src/test/model.test.ts` `VIEW-16, VIEW-57: 100 cards are drawn from one reading of the settings file…` | implemented |
| VIEW-17 | WHILE the pointer is over the panel and motion is not reduced, THE page MUST move each robot's eyes toward it a quarter of the remaining way each frame, to at most 4/32 of the face's width, the whole reach from a face and a half away; THE gaze MUST stay through focus changes, clicks, selection, details, states and scrolling, and through a menu taking the pointer inside the panel until VIEW-46's wait ends; WHEN the pointer leaves the panel, a captured pointer outside it included, THE eyes MUST return to the middle; WHILE they rest, THE page MUST compute no frame. | `extension/vscode/src/webview/panel.ts` `look`, `lookSoon`, `lookAhead`, `insidePanel`, `menuGone`, `EYE_REACH`, `EYE_EASE` | `extension/vscode/src/test/webview.test.ts` `a robot's eyes go a quarter of the way each frame…`, `a robot's eyes follow the pointer up to 4/32 of its face…`, `…a robot keeps looking at the pointer through a card click…`, `…real pointer exits at every panel edge center the eyes…`, `…a menu taking the pointer inside the panel keeps the gaze…`, `…pointer entry and presses update a robot's gaze without a move…` | implemented |
| VIEW-18 | THE panel MUST keep the editor tab’s Pin (TAB-26). A pinned two-line card MUST show a 14 px filled Pin inset 7 px from the top and right. A pinned single-line row MUST show a Pin only when ungrouped, sharing its slot with the ellipsis. The passive Pin MUST give way to the controls. | `extension/vscode/src/ui/model.ts` `PanelModel.compute`, `extension/vscode/src/webview/panel.ts`, `extension/vscode/media/panel.css` | `extension/vscode/src/test/model.test.ts`, `extension/vscode/src/test/webview.test.ts`, `extension/vscode/src/test/integration/journey.it.ts` | implemented |
| VIEW-19 | In two-line cards, WHILE the pointer is on a card or its menu or details are open, THE page MUST show info, menu and, if available, Pin or Unpin at the end of the first line and otherwise return their room to the name except for the passive Pin. | `extension/vscode/src/ui/model.ts` `PanelModel.compute`, `extension/vscode/src/webview/panel.ts`, `extension/vscode/media/panel.css` | `extension/vscode/src/test/model.test.ts`, `extension/vscode/src/test/webview.test.ts`, `extension/vscode/src/test/integration/journey.it.ts` | implemented |
| VIEW-20 | THE card's buttons MUST have no Tab stop, no accessible name and no tooltip and MUST be hidden from screen readers; WHEN the person presses one, THE page MUST put the keyboard on its card, never on the button, and MUST NOT pass the press to the card's own click. | `extension/vscode/src/webview/panel.ts` `make`, `action`, `keyboardTo` | `extension/vscode/src/test/webview.test.ts` `…a press on any of a card's buttons puts the keyboard on that card…`, `…menus reflect exact Pin capabilities…`, `…cards have no native tooltip…` | implemented |
| VIEW-21 | Both card menus MUST offer Pin Agent or Unpin Agent when applicable, targeting the exact run. A two-line card MUST also offer the same action directly with an outlined Pin or a filled Unpin button. | `extension/vscode/src/ui/model.ts` `PanelModel.compute`, `extension/vscode/src/webview/panel.ts`, `extension/vscode/media/panel.css` | `extension/vscode/src/test/model.test.ts`, `extension/vscode/src/test/webview.test.ts`, `extension/vscode/src/test/integration/journey.it.ts` | implemented |
| VIEW-22 | THE extension MUST take a card's state from Facade Framework's - an error first, then `Reconnecting…` WHILE VIEW-10 holds, then `starting`, `working`, `waiting_for_you`, `just_done`, `idle` or any other - and MUST say it `Starting`, `Working`, `Action required`, `Error`, `Done`, `Idle`, `Unknown` or `Reconnecting…`, adding no state but Done's editor layer. | `extension/vscode/src/core/status.ts` `cardStateOf`; `extension/vscode/src/ui/cardView.ts` `cardWords`, `statusOf` | `extension/vscode/src/test/cardView.test.ts` `…the dot lights what the person must act on…`, `…an error says Error: and its CLI's words without a leading Error: of theirs…` | implemented |
| VIEW-23 | THE page MUST draw a green dot, an overlay of the row's color breathing between 0 and 65% opacity every 1.8 s, WHILE a card is `Starting` or `Working`; a steady yellow one WHILE `Action required`; a red one for `Error`; none for `Done`, `Idle`, `Unknown` or `Reconnecting…`; WHILE a card is out of view, a green dot that keeps still; at the bottom right of the icon, with a 6 px diameter and 1 px ring in the single-line list, or a 10 px diameter and 2 px ring on two-line cards, the ring matching the row's color; and MUST NOT draw an unread dot, check mark, bold name or other badge. | `extension/vscode/src/core/status.ts` `dotOf`; `extension/vscode/src/webview/panel.ts` `update`, `outOfView`; `extension/vscode/media/panel.css` `.dot`, `facade-breathe`, `.out-of-view` | `extension/vscode/src/test/cardView.test.ts` `…the dot lights what the person must act on…`; `extension/vscode/src/test/webview.test.ts` `…green work breathes and a red error is still…`, `VIEW-23: the single-line dot stays 6 px…`, `the dot's cut-out ring is the colour the row shows…`, `a card has no unread dot, completed check, bold name or extra badge…`, `VIEW-23: a working card out of view keeps its dot still…` | implemented |
| VIEW-24 | WHILE Facade Framework's state is `just_done`, THE card MUST be Done; WHEN Facade Framework's state goes from `working` to `idle` WHILE the agent's tab is not the active terminal or the window has no focus, THE card MUST be Done until its tab is the active terminal of a focused window or its state is `working` again. | `extension/vscode/src/ui/model.ts` `PanelModel.remember`, `PanelModel.activated`, `PanelModel.focusChanged`; `extension/vscode/src/core/status.ts` `cardStateOf` | `extension/vscode/src/test/model.test.ts` `…a turn that ends while its tab is not in front of the person is Done…`; `extension/vscode/src/test/cardView.test.ts` `…Done by either decider…` | implemented |
| VIEW-25 | THE second line MUST be one line, 12 px in the quieter color, ending in `…` where it does not fit, and MUST say the first that holds of: an error (VIEW-26); `Reconnecting…`; what the agent requires (VIEW-27); its start (VIEW-28); the last item sent (VIEW-29); its state's own words (VIEW-31). | `extension/vscode/src/ui/cardView.ts` `statusOf`; `extension/vscode/media/panel.css` `.title` | `extension/vscode/src/test/cardView.test.ts` `…an error says Error: and its CLI's words without a leading Error: of theirs…`, `…an unreachable machine says Reconnecting… over what it requires and what was sent…`, `…what it requires says Action required and its CLI's words, else check terminal, whatever the kind of wait…` | implemented |
| VIEW-26 | WHEN a card is in Error, THE second line MUST say `Error: {0}` with its CLI's words, a leading `Error:` of theirs removed; ELSE `Error: Facade tools disconnected` IF Facade Framework reports its tools disconnected, or `Error: Facade tools unavailable` IF it reports them unavailable otherwise (START-46); ELSE `Error: Startup timed out` IF it gives the reason `not_ready` (START-44); ELSE `Error: Check the terminal`. | `extension/vscode/src/ui/cardView.ts` `statusOf`, `wordsOf`; `extension/vscode/src/host/framework/agentFacts.ts` `agentFacts` (`error`, `toolsProblem`, `notReady`) | `extension/vscode/src/test/cardView.test.ts` `…an error says Error: and its CLI's words without a leading Error: of theirs…` | implemented |
| VIEW-27 | WHEN a card requires attention, THE second line MUST say `Action required: {0}` with its CLI's words as Facade Framework gives them, ELSE `Action required: Check the terminal`, whatever Facade Framework's wait kind (DAPI-19). | `extension/vscode/src/ui/cardView.ts` `statusOf`; `extension/vscode/src/host/framework/agentFacts.ts` `agentFacts` (`blocker`) | `extension/vscode/src/test/cardView.test.ts` `…what it requires says Action required and its CLI's words, else check terminal, whatever the kind of wait…` | implemented |
| VIEW-28 | WHILE a card is starting, THE second line MUST say `Starting {0}…` with its CLI's display name (`cliDisplayName`). | `extension/vscode/src/ui/cardView.ts` `statusOf`; `extension/vscode/src/host/framework/agentFacts.ts` `agentFacts` (`displayName`) | `extension/vscode/src/test/cardView.test.ts` `…the dot lights what the person must act on…` | implemented |
| VIEW-29 | THE single-line list MUST omit only the generated sender marks. In two-line cards, WHEN something was sent to an agent and no line before it applies, THE second line MUST say it marked by its sender as Facade Framework's `said` records it (DAPI-19) - `🧑‍💻 {0}` for the person, `📨 {0}: {1}` with the sender's name (falling back to its sender alias, else `-`) for an agent, `📨 {0}` for the command line, `🔔 {0}` with VIEW-30's summary for a result - and never by a name or the text's first characters. | `extension/vscode/src/ui/cardView.ts` `statusOf`, `PERSON_MARK`; `extension/vscode/src/host/framework/agentFacts.ts` `saidSource` | `extension/vscode/src/test/cardView.test.ts` `…the last item sent says who sent it by its mark…` | implemented |
| VIEW-30 | WHEN the last item sent is a result, THE summary MUST sum up the sentence of Facade Framework's notice (MSG-23 to MSG-26) as the summary table gives, `{0}` the other agent's name or the recipient's reference, and MUST be `Agent update` for any other. | `extension/vscode/src/host/framework/agentFacts.ts` `facadeResult`; `extension/vscode/src/ui/cardView.ts` `resultText`, `cardWords` | `extension/vscode/src/test/cardView.test.ts` `…a Facade result is worded from what Facade Framework's record says it reports…` | implemented |
| VIEW-31 | WHEN nothing was sent to an agent and no line before it applies, THE second line MUST say `Ready for input` WHILE idle, `Working…` WHILE working, `New response` WHILE Done and `Status unavailable: Check the terminal` WHILE unknown. | `extension/vscode/src/ui/cardView.ts` `statusOf` | `extension/vscode/src/test/cardView.test.ts` `…Done by either decider…`, `…the dot lights what the person must act on…` | implemented |
| VIEW-32 | WHEN the person presses a card's ⓘ or runs Show Agent Details, THE page MUST open its details with all four lines written, fading in as they slide 10 px in from the ⓘ's side over 400 ms with `cubic-bezier(0,0,0,1)`, and WHERE their card has no location, MUST keep them unseen until the extension's answer gives one; WHEN Escape is pressed, the person presses outside them, presses the ⓘ again, the focus leaves them, the list scrolls other than as it fits a resize, the view loses the focus, the gear opens its menu or the card goes, THE page MUST close them at once; a scroll within them MUST keep them open. | `extension/vscode/src/webview/panel.ts` `toggleDetails`, `openDetails`, `revealDetails`, `placeOfCard`, `closeDetails`; `extension/vscode/media/panel.css` `.details`, `.details.open` | `extension/vscode/src/test/webview.test.ts` `…the ⓘ opens its card's details under it, as wide as it…`, `…a card's details are four lines drawn at once from the card…`, `…the view losing the focus closes the details…`, `…with the focus in the details - pressed in, by real input - the ⓘ closes them once…`, `…a view resize keeps open details open…` | implemented |
| VIEW-33 | THE extension MUST give each card the session's name WHERE the agents watch gives one, and never its title, and the location it read for its agent's folder WHERE it has one (PICK-54); WHEN details open, THE extension MUST draw the known location or folder immediately, then refresh it with `location.list` on the agent's machine and answer with it, or with the folder itself WHERE it still has none, and MUST ask Facade Framework nothing else as details open; THE details MUST show four lines: the card's session's name, or `-`; the full reference; `Started {0}`; and the location's icon, name and context, with ` · {machine}` WHERE the agent is on another machine; THE panel page MUST NOT set native tooltips (VIEW-41). | `extension/vscode/src/host/framework/agentFacts.ts` `agentFacts`, `sessionNameOf`; `extension/vscode/src/ui/model.ts` `PanelModel.compute`, `PanelModel.details`; `extension/vscode/src/ui/commands/panel.ts` `placeOfRun`, `detailsOf`; `extension/vscode/src/ui/cardView.ts` `cardOf`; `extension/vscode/src/webview/panel.ts` `openDetails`, `placeOfCard`, `fillDetails` | `extension/vscode/src/test/webview.test.ts` `…a card's details are four lines drawn at once from the card…`, `…cards have no native tooltip…`, `…Pinned and folder headings have no native tooltips…`; `extension/vscode/src/test/model.test.ts` `…a card carries all its details say, from memory…`; `extension/vscode/src/test/host.frameworkAgentFacts.test.ts` `where the agents watch gives the editor the CLI's name for the session…`, `where it gives none…` | implemented |
| VIEW-34 | THE details MUST be as wide as their card and within 4 px of the view's sides, in the `editorHoverWidget` colors and border with 4 px corners and the drop shadows `0 0 2px` and `0 8px 16px` in `widget.shadow`. The arrow MUST point to the opening button. Four 26 px rows MUST align their icon centres and text starts with the card and MUST NOT show an inset focus frame. The details MUST open 8 px below the card, or above it IF they do not fit below and there is more room above, keep that side while they fit there, scroll within themselves WHERE neither side has room, and be placed again WHEN their card moves or the view resizes; EACH line MUST stay on one line, cut at its end with `…` WHERE it does not fit, never wrapped. | `extension/vscode/src/webview/panel.ts` `placeDetails`, `fact`; `extension/vscode/media/panel.css` `.details`, `.details-scroll`, `.details-arrow`, `.details-fact`, `.details-value` | `extension/vscode/src/test/webview.test.ts` `…the ⓘ opens its card's details under it, as wide as it…`, `…details open above only where they do not fit below…`, `…open details follow their card when a card above it closes up and goes`, `…a view resize's own scroll re-places open details on their card`, `…each details line stays on one line, cut at its end with an ellipsis where it does not fit…` | implemented |
| VIEW-35 | WHILE details are open, THE page MUST take each fact from their card as the last state gives it, the location else from the extension's answer, MUST write a fact again only WHERE its words changed, and one holding selected text only WHEN the selection ends, MUST say the start again WHEN its words would change, and MUST let their text be selected. | `extension/vscode/src/webview/panel.ts` `fillDetails`, `placeOfCard`, `write`, `scheduleDetailsClock`; `extension/vscode/src/webview/dom.ts` `agoChangesIn` | `extension/vscode/src/test/webview.test.ts` `…a fact with selected text keeps its words across a new state…`, `…open details say their start again at the next age where its words change…`, `…open details keep where the person scrolled them…` | implemented |
| VIEW-36 | THE page MUST say a start as `Started {0}`, how long before the extension host's clock - its time in the state plus the time since - in the steps and words of the age table, rounded, `just now` under 30 s, the first letter in lower case, the words kept on one line; IF the start is ahead of that clock, THEN THE page MUST say the locale's date and time. | `extension/vscode/src/webview/panel.ts` `startedOf`, `nowOf`; `extension/vscode/src/webview/dom.ts` `agoOf`; `extension/vscode/src/ui/panel.ts` `PanelView.html` | `extension/vscode/src/test/webview.test.ts` `…the start says how long ago by the host's clock…`, `…a start ahead of the clock says the locale's whole date and time…` | implemented |
| VIEW-37 | THE details MUST be a nonmodal dialog with no focus trap, named by their reference line; WHEN Show Agent Details opens them, THE page MUST scroll their card into view as little as it takes and put the focus in them, where the arrow keys, Page Up, Page Down, Home and End MUST scroll them alone, Tab and Shift+Tab MUST leave and close them and Escape MUST give the focus back to the card; a screen reader MUST hear `Session: `, `Agent reference: ` and `Location: ` before their values and `Started {0}` once for a known time. A missing time MUST retain the `Start time: ` label. | `extension/vscode/src/webview/panel.ts` `openDetails`, `revealDetails`, `focusDetails`, `detailsByKey`, `DETAIL_SCROLL_KEYS`, `fact`, `labelOf`; `extension/vscode/src/ui/panel.ts` `PanelView.showDetails` | `extension/vscode/src/test/webview.test.ts` `…Show Agent Details opens a card's details with the focus in them…`, `…with the focus in the details Home scrolls them…`, `…Show Agent Details scrolls its card into view…`, `…their card going with the focus in its details…`; `extension/vscode/src/test/panel.view.test.ts` `…Show Agent Details focuses the view, then tells the page that said it is ready…`; `extension/vscode/src/test/l10n.test.ts` `…each label a screen reader says before a card's details' facts…` | implemented |
| VIEW-38 | THE card's accessible label MUST say, separated by commas: its name, its full reference, `Pinned` WHERE pinned, its `cli`, its state's words, and its second line WHERE that differs from the state's words, an item sent said as `Last input: {0}`, `Last message from agent {0}: {1}`, `Last message from the command line: {0}` or `Facade Code notification: {0}`. | `extension/vscode/src/ui/cardView.ts` `cardOf`, `statusOf` | `extension/vscode/src/test/cardView.test.ts` `…a card is its name and full reference…`, `…the last item sent says who sent it by its mark…` | implemented |
| VIEW-39 | THE card's accessible description MUST say, separated by commas, `Session: {0}` with the details' first line WHERE it has one, `Agent reference: {0}`, `Started {0}` in the age table's full words with the editor language's plural forms, and `Path: {0}` with the folder's whole path, and MUST be written again WHEN the card gets the focus, only WHERE its words changed. | `extension/vscode/src/webview/panel.ts` `descriptionOf`, `describe`; `extension/vscode/src/webview/dom.ts` `agoOf` | `extension/vscode/src/test/webview.test.ts` `…a card's accessible description says how long ago it started…`, `…the full age uses the editor language's plural forms`, `…a card's details are four lines drawn at once from the card…` | implemented |
| VIEW-40 | THE list named `Agents` MUST be a tree of level-one headings and level-two cards when grouped, and a listbox of options otherwise. Each card MUST carry `aria-selected` with decorative icons hidden from screen readers. WHEN cards' state words change, THE page MUST say `{name}: {state}` for each, its reference for an agent without a name, politely in a live region, once for the whole state, and nothing again for the same words. | `extension/vscode/src/ui/panel.ts` `PanelView.html`; `extension/vscode/src/webview/panel.ts` `make`, `update`, `draw` | `extension/vscode/src/test/webview.test.ts` `a state change is said politely, once, in a live region…`, `…an agent without a name is said by its full reference when its state changes` | implemented |
| VIEW-41 | THE panel MUST list every running Pin once regardless of the filter, in roster order, before the other cards. With grouping enabled by default, THE panel MUST put Pins under Pinned before nonempty folder groups. With grouping off it MUST show one continuous list without headings or separators and preserve folder order and folded groups for later. All headings MUST be 26 px high without margins, use the semibold label font (12 px, weight 600), and reserve the chevron slot 4 px after the name. Both directions MUST use the same 12 px SVG with a 1 px stroke and its centre 0.5 px below the row centre. A heading with keyboard focus MUST show the editor’s focus outline, using the active contrast border in high contrast. A folded group MUST show a right chevron. An open group MUST show a down chevron only on hover, keyboard focus or while its menu is open. Same-name folders on one machine MUST add the shortest distinct parent suffix. Remote groups MUST append the machine name or ID and local groups MUST omit it. Folder names MUST NOT have a native tooltip. A new Pin MUST go last in Pinned and an unpinned card first among ordinary cards in its area. WHEN the selected agent changes groups, THE page MUST expand its new group. Restoring the grouped view alone MUST preserve collapsed groups. | `extension/vscode/src/ui/model.ts` `PanelModel.compute`, `extension/vscode/src/webview/panel.ts`, `extension/vscode/media/panel.css` | `extension/vscode/src/test/model.test.ts`, `extension/vscode/src/test/webview.test.ts`, `extension/vscode/src/test/integration/journey.it.ts` | implemented |
| VIEW-42 | Folders MUST start in name order with ties by path. Moving a folder heading MUST exchange adjacent visible groups and persist their order without reordering agents. After a move, the workspace MUST retain absent and hidden folder slots and append new folders in name order per batch. WHEN the person runs Move Up or Move Down on a card, THE extension MUST trade its place with the next visible card within Pins or among ordinary agents (restricted to the same folder only when grouped), leaving the hidden cards' places, MUST offer neither where the card cannot move that way, and MUST save the Pins' order in the roster and the order of all cards in the workspace's state by agent reference. | `extension/vscode/src/ui/model.ts` `PanelModel.move`, `PanelModel.compute` (`menu`); `extension/vscode/src/ui/order.ts` `moved`, `PanelPrefs.setOrder`; `extension/vscode/src/host/framework/workspace.ts` `FrameworkWorkspace.reorderPins` | `extension/vscode/src/test/order.test.ts` `Move Up/Down trades places with the next card…`; `extension/vscode/src/test/model.test.ts` `…Pinned moves use the same order across filters…`, `…Pins come first in their kept order…` | implemented |
| VIEW-43 | WHEN the person clicks a card, THE page MUST highlight it at once, and THE extension MUST select it and open its terminal; WHEN this window's New Agent or Resume Agent starts an agent, THE extension MUST select its card and THE page MUST scroll it into view once it has opened; THE selection MUST follow the agent tab that becomes active, MUST stay WHILE a file or another terminal is active, MUST go with its card and MUST be kept across reloads by agent reference; THE keyboard's card MUST NOT follow the selection once the person has moved it. | `extension/vscode/src/ui/model.ts` `PanelModel.select`, `PanelModel.activated`, `PanelModel.changed`, `PanelModel.compute`; `extension/vscode/src/ui/order.ts` `PanelPrefs.selection`; `extension/vscode/src/webview/panel.ts` `open`, `highlight`, `draw`, `revealArrived`, `rove` | `extension/vscode/src/test/model.test.ts` `…selection follows the last active agent terminal…`, `…a reload keeps the selected card by its agent reference…`; `extension/vscode/src/test/webview.test.ts` `…a new card goes last; the one the person started, selected, scrolls into view…`, `…a click posts the page's generation…` | implemented |
| VIEW-44 | A folder heading menu MUST offer New Agent Here... and Resume Agent Here..., each valid folder move and Stop All in This Group. Pinned MUST offer only Stop and Unpin All. Folder and single-line list ellipsis buttons MUST use a 20 px square centred vertically with the same inset at the right. Each stop command MUST immediately target only current members of the selected group without confirmation, excluding Pins for a folder and stopping only Pins for Pinned. In the single-line list THE page MUST show the ellipsis only on hover or while the menu or details are open. Unless occupied by a Pin, its 23 px of space MUST otherwise go to the summary without moving the icon or name. The single-line list MUST include Show Agent Details first. Both card styles MUST open the editor's native menu with the card's context, offering Pin or Unpin when available, Rename Agent..., available moves and Stop Agent in CMD-4 order. The menu MUST operate on its own card. | `extension/vscode/src/ui/commands/panel.ts` `stopProjectAgents`, `extension/vscode/src/ui/model.ts` `projectMembers`, `extension/vscode/src/webview/panel.ts` `openMenu`, `menuByKey`, `contextOf`; `extension/vscode/package.json` `contributes.menus` `webview/context`; `extension/vscode/src/ui/commands/agent.ts` `targetOf` | `extension/vscode/src/test/webview.test.ts` `…the gear opens its card's native menu under it…`, `…a card's menu carries its exact run…`; `extension/vscode/src/test/catalog.test.ts` `menus and their conditions are…`; `extension/vscode/src/test/commands.test.ts` `…a card's menu names its exact run…` | implemented |
| VIEW-45 | THE page MUST open no menu on the person's right click, on a card or elsewhere, and MUST keep the webview's default Cut, Copy and Paste out of every menu. | `extension/vscode/src/webview/panel.ts` (the `contextmenu` listener, `data-vscode-context`); `extension/vscode/src/ui/panel.ts` `PanelView.html` | `extension/vscode/src/test/webview.test.ts` `…outside a card there is no menu at all…`, `…the gear opens its card's native menu under it…` | implemented |
| VIEW-46 | WHILE a card's menu shows, THE page MUST keep the card's buttons with the gear pressed; WHEN the page hears the pointer leave while a menu shows, THE page MUST keep the card it was on as under the pointer until it hears of the pointer again or 1000 ms after the menu is gone; IF the editor shows no menu within 1 s of the page opening one, THEN THE page MUST drop the card's menu mark. | `extension/vscode/src/webview/panel.ts` `openMenu`, `clearMenu`, `pointerLeft`, `menuGone`, `POINTER_AWAITED_MS` | `extension/vscode/src/test/webview.test.ts` `…the editor's menu over the page takes the pointer from it…`, `…a menu the keys open on one card while the pointer rests on another…`, `…a card going while its menu shows leaves the pointer the menu's…`, `…a menu the editor shows only after the page took it for one never shown…`, `…a menu opened again, which the editor shows late…`, `…once the editor's menu closes, the card it took the pointer from loses its buttons…`, `…Shift+F10 opens the card's menu, F10 alone does not…` | implemented |
| VIEW-47 | THE page MUST draw with the theme's tokens of the Look table, in whole pixels, and THE extension MUST contribute no color. | `extension/vscode/media/panel.css`; `extension/vscode/package.json` `contributes` | `extension/vscode/src/test/webview.test.ts` `…the stylesheet - a card's close is 150 ms…`, `…first-line bounds survive narrow widths, theme changes and zoom scales`; `extension/vscode/src/test/catalog.test.ts` `one view container and webview, startup activation…` | implemented |
| VIEW-48 | In the single-line list THE page MUST show the selected summary in the selection foreground. In two-line cards THE page MUST draw a selected card's quieter text at 80% only WHERE that keeps 4.5:1 on the selection, else whole; WHERE the theme's quieter color reads as its text color and the theme is not high contrast, THE page MUST draw quieter text in `foreground` at 75% WHERE that keeps 4.5:1 on `sideBar.background` and `editorHoverWidget.background`; WHERE the quieter color reads below 4.5:1 on the details' background, THE details' quieter words and icons MUST take the text color. | `extension/vscode/src/webview/panel.ts` `checkQuietText`, `checkFlatDim`, `checkDetailQuiet`; `extension/vscode/media/panel.css` `body.flat-dim`, `body.whole-quiet-text`, `.details.plain-quiet` | `extension/vscode/src/test/webview.test.ts` `…flat dim takes the text colour at 75% only where that keeps 4.5:1…`, `…where the theme's quieter colour is its text colour…` | implemented |
| VIEW-49 | WHILE a high contrast theme applies, THE page MUST underline the selected name without outlining the row, outline the card under the pointer with a dashed `contrastActiveBorder` WHILE no menu shows, a button under the pointer or pressed with a dashed `toolbar.hoverOutline`, and the avatar with `contrastBorder`, and MUST draw a selected card's quieter text whole. | `extension/vscode/media/panel.css` (its high contrast rules) | `extension/vscode/src/test/webview.test.ts` `…the stylesheet - a card's close is 150 ms…`, `…a menu the keys open on one card while the pointer rests on another…` | implemented |
| VIEW-50 | WHEN a card arrives after the first draw, under the same filter and WHILE motion is not reduced, THE page MUST open it from no height to its own as it fades in, over 200 ms with `cubic-bezier(0,0,0,1)`. | `extension/vscode/src/webview/panel.ts` `draw`, `animate`; `extension/vscode/media/panel.css` `.item.opening` | `extension/vscode/src/test/webview.test.ts` `…a new card opens in 200 ms, but not on the first draw…` | implemented |
| VIEW-51 | WHEN a card leaves because its agent ended normally, WHILE it is wholly in view, the list does not glide and motion is not reduced, THE page MUST fade it as its row closes up from its own height over 150 ms with `cubic-bezier(1,0,1,1)`, out of the Tab order and the accessibility tree at once; any other card that leaves MUST go at once. | `extension/vscode/src/host/framework/agents.ts` `FrameworkAgents.render`; `extension/vscode/src/ui/model.ts` `PanelModel.changed` (`exited`); `extension/vscode/src/webview/panel.ts` `draw`, `collapse`, `inView` | `extension/vscode/src/test/webview.test.ts` `…a card whose process ended, in view, fades as its row closes up…`, `…a card that ends while the list glides goes at once…`, `…a closing card where its animation does not run goes all the same…`; `extension/vscode/src/test/host.frameworkStart.test.ts` `…only a normal process end tells the panel to animate its card leaving` | implemented |
| VIEW-52 | WHILE VS Code's `workbench.reduceMotion` marks the page or the system asks for reduced motion, THE page MUST NOT breathe a dot, open or close a card, animate the details, move a robot's eyes, glide a scroll or fade the scrollbar; WHEN reduced motion turns on, THE eyes MUST return to the middle at once; THE page MUST send the extension the system's preference with `ready` and WHEN it changes. | `extension/vscode/src/webview/panel.ts` `reducedMotion`, `look`, `systemMotion`; `extension/vscode/media/panel.css` (`vscode-reduce-motion`, `prefers-reduced-motion`); `extension/vscode/src/ui/panel.ts` `PanelView.received` | `extension/vscode/src/test/webview.test.ts` `…with the editor's workbench.reduceMotion…`, `working dots breathe without per-frame style recalculation…`, `a robot's eyes looking aside stand in the middle at once when reduced motion turns on…`, `…scrollbar follows both reduced-motion preferences…`; `extension/vscode/src/test/panel.view.test.ts` `…the page says the system's reduced-motion preference with ready and as it changes…` | implemented |
| VIEW-53 | THE list MUST be one Tab stop, on the focused folder heading or, where all are folded, a heading, otherwise on the visible card the person last moved the keyboard to while it is listed, else the selected card, else the first. | `extension/vscode/src/webview/panel.ts` `rove` | `extension/vscode/src/test/webview.test.ts` `…the list is one Tab stop the keys move…`, `…the keyboard's card closed with the focus on it gives the focus to the card in its place…` | implemented |
| VIEW-54 | WHEN a key of the Keys table is pressed on the keyboard's card without Ctrl, Alt or Cmd, THE page MUST do what the table says, moving the focus and scrolling its card into view as little as it takes and ending a wheel's glide; a key held with Ctrl, Alt or Cmd MUST be left to the editor. | `extension/vscode/src/webview/panel.ts` (the `keydown` listener), `goTo`, `pageOf`, `menuByKey`, `open` | `extension/vscode/src/test/webview.test.ts` `…the list is one Tab stop the keys move…`, `…Shift+F10 opens the card's menu, F10 alone does not…`, `filtering preserves keyboard navigation and F2 targets the visible custom agent` | implemented |
| VIEW-55 | WHEN the person types a character on the list, THE page MUST go to the next card, wrapping, whose name starts with the characters typed within 750 ms of each other, ignoring letter case, a Space within that time counting as one of them. | `extension/vscode/src/webview/panel.ts` `typeahead`, `TYPEAHEAD_MS` | `extension/vscode/src/test/webview.test.ts` `…typing goes to the next card whose name starts with what was typed within 750 ms…` | implemented |
| VIEW-56 | THE page MUST NOT outline or frame a card for the focus, whether the keys, a click or the view getting the focus back put it there, nor the card a menu is open on; WHEN the keyboard's card goes while it has the focus, THE card in its place MUST take it; WHEN the view gets the focus back on no card, THE keyboard's card MUST have it. | `extension/vscode/media/panel.css` `#list .item:focus`; `extension/vscode/src/webview/panel.ts` `draw`, (the window's `focus` listener) | `extension/vscode/src/test/webview.test.ts` `…typing goes to the next card whose name starts with what was typed within 750 ms…`, `…the card a context menu is open on gets no frame`, `…no card is outlined for the focus…`, `…the keyboard's card closed with the focus on it gives the focus to the card in its place…` | implemented |
| VIEW-57 | THE extension MUST send the visible page one state at the end of the moment in which things changed, every change of a shown card included, with no wait of its own (Facade Framework coalesces, MSG-50), MUST take the badge and context keys from that state, and MUST send nothing for a change to a hidden card, a change to the session's name or title alone, or a state equal to the last; FOR a report of a shown agent WHILE no state is waiting to be sent, THE extension MUST make that agent's card again to compare it with the card last sent, AND MUST make the other cards and the state again only WHERE that card changed. | `extension/vscode/src/ui/model.ts` `PanelModel.changed`, `PanelModel.schedule`, `PanelModel.send`, `PanelModel.fingerprint`; `extension/vscode/src/ui/panel.ts` `PanelView.publish`; `PanelModel.sameCard`, `PanelModel.cardFor`; `extension/vscode/src/host/framework/agents.ts` `FrameworkAgents.render` (the change's kind, `CardSource`) | `extension/vscode/src/test/model.test.ts` `…whatever changes in one moment goes out as one state…`, `…reported changes publish in the same turn, while hidden and title-only changes send nothing`, `…100 cards are drawn in their order and counted`, `…of 100 cards, a report that leaves its card as drawn makes that card alone again…`; `extension/vscode/src/test/host.frameworkAgentReports.test.ts` `rebuilds that agent's card alone…` | implemented |
| VIEW-58 | THE page MUST draw only what the extension sends and report what the person did, MUST keep a card's element, face and dot through every change of what it says, and MUST write only the parts that changed, nothing of a card the state leaves as it was. | `extension/vscode/src/webview/protocol.ts`; `extension/vscode/src/webview/panel.ts` `draw`, `make`, `update`, `highlight`; `extension/vscode/src/webview/dom.ts` `lookOf` | `extension/vscode/src/test/webview.test.ts` `a card keeps its element, face and dot through every change of what it says…`, `…a state the extension sends is drawn whichever of a card's fields it has…`, `VIEW-58, VIEW-14: a state that changes one card of thirty writes to that card alone…`, `VIEW-58, VIEW-43: a clicked card is highlighted at once…` | implemented |
| VIEW-59 | THE extension MUST send only to the page generation that last said `ready`, MUST keep it while the view is hidden and forget it on disposal or replacement, and MUST NOT act on what another generation says; THE page MUST ignore what is sent to another generation. | `extension/vscode/src/webview/dom.ts` `page`, `post`; `extension/vscode/src/ui/panel.ts` `PanelView.received`, `PanelView.post`, `PanelView.resolveWebviewView`; `extension/vscode/src/webview/panel.ts` (the `message` listener) | `extension/vscode/src/test/panel.view.test.ts` `VIEW-59, VIEW-62: a retained page receives…`, `each state goes to the page that said it is ready…`, `…an action of an earlier page is not done…`, `…the outcome goes to the page that asked alone…`; `extension/vscode/src/test/webview.test.ts` `…a state meant for an earlier page does nothing on the page made since…`, `the Facade Framework cards, revision and pending open belong to the current page…` | implemented |
| VIEW-60 | WHEN the page sends an action, IT MUST name the card's agent, for a card's action, and an action ID of its generation; THE extension MUST act on that agent alone WHILE it runs, answer `gone` otherwise, and send the outcome only to the page that asked; WHEN a click's open fails, THE page MUST give the highlight back to the selected card. | `extension/vscode/src/ui/panel.ts` `PanelView.received`, `ACTS`; `extension/vscode/src/ui/commands/panel.ts` `registerPanelUi` (`act`); `extension/vscode/src/webview/dom.ts` `act`; `extension/vscode/src/webview/panel.ts` `open`, `highlight` | `extension/vscode/src/test/panel.view.test.ts` `what the person did on the page goes to the panel's actions with its card's run…`, `the Facade Framework host answers the new ready page…`; `extension/vscode/src/test/webview.test.ts` `…a click posts the page's generation…` | implemented |
| VIEW-61 | WHEN either side receives a message of a type it does not have, without a field its type has, with a field of another type or with any other field, IT MUST refuse it and do nothing; THE extension MUST log it and THE page MUST tell the extension. | `extension/vscode/src/ui/panel.ts` `MESSAGES`, `webviewMessageOf`, `isShaped`; `extension/vscode/src/webview/panel.ts` `INCOMING`, `isState`, `isCard`; `extension/vscode/src/webview/dom.ts` `isShaped` | `extension/vscode/src/test/panel.view.test.ts` `a message of an unknown type, without a field its type has…`; `extension/vscode/src/test/webview.test.ts` `a message for this page of an unknown type…` | implemented |
| VIEW-62 | THE extension MUST request that VS Code retain the agent list when hidden. WHEN it returns, THE extension MUST send updated list settings and the latest changed state before queued commands without waiting for a second `ready`. WHEN VS Code creates a replacement page, THE page MUST restore folded groups by their keys before laying out the list, the scroll position within the list, and the keyboard's card, WHERE it is still listed, that the page before saved in the webview's state, without taking the focus. | `extension/vscode/src/webview/dom.ts` `savedBrowsing`, `saveBrowsing`; `extension/vscode/src/webview/panel.ts` `restoreBrowsing`, `rememberBrowsing`; `extension/vscode/src/ui/commands/panel.ts` `registerPanelUi`, `extension/vscode/src/ui/panel.ts` `PanelView.syncPage` | `extension/vscode/src/test/integration/journey.it.ts` `VIEW-62: switching sidebar views keeps the same agent list page`, `extension/vscode/src/test/webview.test.ts` `…a page made as the view shows again restores the still-valid scroll position…` | implemented |
| VIEW-63 | THE page MUST have the policy `default-src 'none'; style-src <cspSource>; img-src <cspSource>; font-src <cspSource>; script-src 'nonce-<nonce>';` with 16 random bytes of nonce for each page, and THE extension MUST let it load from `media/` and `dist/webview/` alone. | `extension/vscode/src/ui/panel.ts` `PanelView.html`, `PanelView.resolveWebviewView` | `extension/vscode/src/test/panel.view.test.ts` `the page loads only bundled resources under an exact CSP…` | implemented |
| VIEW-64 | THE page MUST draw every word from outside as text, never as HTML or a command link, THE extension MUST escape `<` in the words it embeds in the page, and THE page MUST fetch nothing. | `extension/vscode/src/webview/panel.ts` `update`; `extension/vscode/src/webview/dom.ts` `el`; `extension/vscode/src/ui/panel.ts` `PanelView.html`, `escapeAttribute` | `extension/vscode/src/test/webview.test.ts` `CLI words in the card, accessible label and details are literal text…`; `extension/vscode/src/test/panel.view.test.ts` `the page loads only bundled resources under an exact CSP…` | implemented |
| VIEW-65 | WHEN a wheel turns over the page without Ctrl, THE page MUST read it as VS Code's lists do, MUST scroll 50 px a line times `mouseWheelScrollSensitivity`, `fastScrollSensitivity` times more with Alt, along the main direction alone, rounded away from zero to whole pixels, within the list's ends, and MUST keep the wheel within the list. A horizontal wheel MUST scroll an oversized marker on the targeted card (VIEW-14). WHEN Ctrl is held, IT MUST leave the wheel to the editor. | `extension/vscode/src/webview/wheel.ts` `takeWheel`, `wheelOf`; `extension/vscode/src/ui/panel.ts` `scrollingOf` | `extension/vscode/src/test/webview.test.ts` `…a wheel scrolls the page as it does a VS Code list…`; `extension/vscode/src/test/panel.view.test.ts` `the page that said it is ready is told the list settings its wheel follows…` | implemented |
| VIEW-66 | WHERE `workbench.list.smoothScrolling` is on and motion is not reduced, THE page MUST glide a physical mouse wheel's scroll over 125 ms, easing out, by VS Code's classifier with the window's zoom taken out; WHEN a key or another scroll moves the list, THE page MUST end the glide where it is. | `extension/vscode/src/webview/wheel.ts` `smoothTo`, `MouseWheelClassifier`, `cancelSmoothScroll` | `extension/vscode/src/test/webview.test.ts` `…a mouse wheel's scroll glides over 125 ms…` | implemented |
| VIEW-67 | THE page MUST hide the browser's scrollbar and draw over the right edge, WHERE the list overflows, a scrollbar 10 px wide with square corners, or 8 px with `cornerRadius.small` corners WHERE `workbench.experimental.modernUI` is on, in the `scrollbarSlider` colors over `scrollbar.background`, its slider proportional and at least 20 px, taking no width. | `extension/vscode/src/webview/scrollbar.ts` `installScrollbar`; `extension/vscode/media/panel.css` `.facade-scrollbar`, `.facade-scrollbar-thumb` | `extension/vscode/src/test/webview.test.ts` `…a wheel scrolls the page as it does a VS Code list…`, `…Modern UI changes width, painted corners and hit area live…`, `…resizing and changing card counts never reserve a gutter…`; `extension/vscode/src/test/panel.view.test.ts` `…effective Modern UI is sent before cards…`; `extension/vscode/src/test/integration/journey.it.ts` `…native Modern UI settings reach the webview initially and on live changes…` | implemented |
| VIEW-68 | THE scrollbar MUST show WHILE the pointer is over the view or drags it and for 500 ms after a scroll, appearing over 100 ms and fading over 800 ms, both linear; WHEN a drag is released outside the view or cancelled, or the window loses the focus, IT MUST NOT stay shown. | `extension/vscode/src/webview/scrollbar.ts` `installScrollbar`; `extension/vscode/media/panel.css` `.facade-scrollbar` | `extension/vscode/src/test/webview.test.ts` `…the overlay reveals on hover/scroll and fades while idle…`, `…dragging outside stays visible…`, `…entering the overlay thumb fades its hover color too`, `…scrollbar follows both reduced-motion preferences…` | implemented |
| VIEW-69 | WHEN the person clicks the scrollbar's track, THE page MUST center the slider there, or move one page WHERE `workbench.list.scrollByPage` is on; WHEN the person drags the slider, IT MUST hold the pointer, and on Windows MUST put the list back where the drag began WHILE the pointer is more than 140 px to the side. | `extension/vscode/src/webview/scrollbar.ts` `installScrollbar` | `extension/vscode/src/test/webview.test.ts` `…track clicks center the slider or page by the live list setting…`, `…canceled, interrupted and touch drags release capture and visibility…` | implemented |
| VIEW-70 | THE page MUST fit its content and scrollbar to the part of the view the editor shows, keeping the right and bottom edges one device pixel inside reported bounds, the list's 4 px sides, and with `modernUI` 2 px at the scrollbar's ends and 1 px at its side, so that the last card and the scrollbar stay whole at every display scale. | `extension/vscode/src/webview/viewport.ts` `installViewport`, `pageDimensions`; `extension/vscode/media/panel.css` `body`, `#list`, `body.facade-modern` | `extension/vscode/src/test/webview.test.ts` `…host clipping is corrected and removed…`, `…both modern caps survive the rounded host clip at four display scales…`, `…resizing and changing card counts never reserve a gutter…` | implemented |

### Invariants

- The page draws only what the extension sends: every rule of this page is applied in the extension.
- A card's state is Facade Framework's; the extension adds only `Reconnecting…` and Done's editor layer.
- An action names one card's agent by machine and number, and the extension never acts on another agent, nor on the
  selected card in its place.
- The extension answers only the page generation that said `ready` last.
- A word from outside is drawn as text.
- Nothing moves a card but its arrival, a Pin, an Unpin, Move Up and Move Down.
- What the page keeps - its scroll position, the keyboard's card, the characters typed, what is open - decides
  nothing a card says.

### Change guide

| To change | Touch | Run | Update |
| --- | --- | --- | --- |
| Which agents have cards, and their facts | `extension/vscode/src/host/framework/agents.ts` `FrameworkAgents.render`; `extension/vscode/src/host/framework/agentFacts.ts` `agentFacts` | `npm test` (`cardView.test.ts`, `model.test.ts`, `host.frameworkAgentFacts.test.ts`) | This file; AGENT-1 |
| The dot, the state's words, the second line, the summaries | `extension/vscode/src/core/status.ts`; `extension/vscode/src/ui/cardView.ts`; `extension/vscode/src/host/framework/agentFacts.ts` `facadeResult` | `npm test` (`cardView.test.ts`) | This file; `extension/l10n/` |
| Order, selection, Done, what is sent when | `extension/vscode/src/ui/model.ts` `PanelModel`; `extension/vscode/src/ui/order.ts` | `npm test` (`model.test.ts`, `order.test.ts`) | This file; DATA-7 for a stored key |
| A card's details and the background refresh on each opening | `extension/vscode/src/ui/commands/panel.ts` `placeOfRun`, `detailsOf`; `extension/vscode/src/ui/model.ts` `PanelModel.compute`; `extension/vscode/src/webview/panel.ts` `openDetails`, `fillDetails` | `npm test` (`model.test.ts`, `webview.test.ts`) | This file; PICK-54, PICK-55 |
| The view, badge, context keys, page HTML and message checks | `extension/vscode/src/ui/panel.ts` `PanelView` | `npm test` (`panel.view.test.ts`) | This file; CMD-9 for a context key |
| The page: drawing, details, menu, keys, eyes, scrolling | `extension/vscode/src/webview/`; `extension/vscode/media/panel.css` | `npm test` (`webview.test.ts`) | This file |
| A message between the extension and the page | `extension/vscode/src/webview/protocol.ts`, `extension/vscode/src/ui/panel.ts` `MESSAGES` and `extension/vscode/src/webview/panel.ts` `INCOMING`, together | `npm test` (`panel.view.test.ts`, `webview.test.ts`) | This file |
| The title bar and the menus | `extension/vscode/package.json` `contributes.menus` | `npm test` (`catalog.test.ts`) | This file; CMD-2, CMD-3, CMD-4 |
| The entry's icon | `extension/vscode/src/host/framework/settings.ts` `entryIcon`, `entryIcons`; `extension/vscode/src/ui/cardView.ts` `avatarOf` | `npm test` (`entryIcons.test.ts`, `cardView.test.ts`) | This file; TAB-11, PICK-18 |
| A word a person sees | The code above; `extension/l10n/` | `node scripts/l10n.mjs export`, then `node scripts/l10n.mjs check` | EXT-12 |

Run the commands from `extension/vscode/`. `webview.test.ts` drives the page in an isolated Chromium.

### Pitfalls

- `webview.test.ts` gives the page cards each test makes, so it checks the drawing, not the extension's decisions: its
  cards may hold what the extension never sends, such as a blocker without a dot or a normal end (VIEW-51).
- The unit tests' facts set `displayName` to the product name, `Claude Code`; `agentFacts` sets it to
  `AgentInfo.cli`, such as `claude`.
- `PanelModel.fingerprint` leaves out the cards' sessions, so a session's name or title alone sends no state: the
  description and the details take it at the next state.
- `sessionNameOf` reads `session_name` from the agents watch's records. Facade Framework includes the field once it
  has read a name ([DAPI-17](../../framework/spec/interfaces/daemon-api.md)). `host.frameworkAgentFacts.test.ts` covers
  both a native session name and its absence; the facts keep the title for the pickers, never for the details.
- The page keeps each `inspected` answer while it lives, and a card's own location goes first: a read that failed,
  answered with the folder itself, is not tried again until the card carries a location or the page is made anew.
- A reported change of a card the filter hides is dropped (`PanelModel.shown`): a test must show the card first.
- `PanelView` answers only the page that said `ready` last. A retained page keeps its generation while hidden.
  A replacement sends its own `ready` before it receives any state.
- Each side checks every message whole (`MESSAGES`, `INCOMING`): a field added on one side only makes the other refuse
  the whole message. Change `webview/protocol.ts`, `ui/panel.ts` and `webview/panel.ts` together.
- Reading the location of a card that has none as its details open, `FrameworkLocations.refresh` also reads the
  workspace's folders again (PICK-55).
- The menu's handoff of the pointer relies on the `vscode-context-menu-visible` class the editor puts on the page's
  body, which no VS Code API promises; if it goes, a card under a menu loses its buttons.
- `facadeResult` tells a notice by its sentence as Facade Framework writes it (MSG-23 to MSG-26): a sentence it does
  not recognize sums up as `Agent update` (VIEW-30).
- Code comments and test titles cite the earlier documents' rule IDs until the rename.

### Inconsistencies and open questions

1. **The CLI's name on a card.** `agentFacts` sets `displayName` to `AgentInfo.cli`, so a built-in is said by its ID:
   `Starting claude…`, and `claude` in the accessible label (VIEW-28, VIEW-38). The earlier text and the unit tests'
   facts say `Starting Claude Code…`, and `extension/vscode/src/ui/presentation.ts` `cliDisplayName` holds the product
   names. Options: (a) say a built-in by its product name; (b) keep the ID, as written here.
2. **A blocker's dot in test titles.** The `webview.test.ts` test `…green work breathes and a red error is still…` and
   a comment of `…first-line bounds survive narrow widths…` say a blocker shows no dot; `dotOf` gives it steady yellow
   (VIEW-23), and those tests draw the dot they are given. The rows file retitles them.
3. **An agent on another machine and its icon.** `entryIcon` reads this machine's `facade.json` by the CLI's name, so
   an agent on another machine shows the icon this machine's settings give that name, else `facade-pearl`, whatever
   its own machine says. Options: keep; or a Framework field with the entry's icon on each agent.
4. **Rules without a test:** VIEW-10's reading of the watch's machine states (`FrameworkAgents.machineState`,
   `markUnreachable`). VIEW-8's words and VIEW-9 are tested only in the editor integration suite.
