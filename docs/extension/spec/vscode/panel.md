# VS Code panel

Use VIEW to change a card, its actions, focus or status. For the filter itself see [pickers](pickers.md).
The [panel island](../../islands/vscode.md#panel-and-pickers) owns rendering and interaction.

The host decides what a card says from the agents watch (DAPI-19). Only the extension can add
`Reconnecting…` for an unreachable machine. The webview reports actions against a specific page
generation.

## Rules

### The view

| ID | Rule |
| --- | --- |
| VIEW-1 | THE extension MUST contribute one activity-bar container `facade`, titled `Facade Code` with the icon `$(facade-logo)`, U+E100 of `media/facade-logo.woff`, holding one webview view `facade.agents` named `Facade Code`, and MUST NOT say anything beside the view's title or change the filter icon, whatever the filter. |
| VIEW-2 | THE view's title bar MUST show Filter Agents... (`$(list-filter)`), Resume Agent... (`$(history)`) and New Agent... (`$(facade-new-agent)`, U+EC84 of `media/codicons.woff`), in that order, all three only WHILE `facade.implementation` is `framework`. |
| VIEW-3 | THE view's `…` menu MUST list Install 'facade' Command in PATH WHILE `facade.facadeCommandMissing` holds, then Manage Machines... WHILE `facade.implementation` is `framework`, then, after a separator, Open Settings. |
| VIEW-4 | WHILE the agents watch has not delivered its first snapshot, or the workspace's Pins are not read, and the watch has not failed, THE view MUST show the editor's view progress, and THE page MUST draw no card and no empty panel. |
| VIEW-5 | WHEN a state is published, THE extension MUST set the view's badge to the number of shown cards whose dot is yellow or red, with the tooltip `1 agent requires attention` or `{0} agents require attention`, and MUST set none for 0. |

### The empty panel and a failed start

| ID | Rule |
| --- | --- |
| VIEW-6 | WHEN the agents watch has loaded and the filter shows no card, THE page MUST say `No agents are running. Start a new agent or resume a previous session.` with New Agent (primary) and Resume Agent (secondary) IF the agents watch reports no running managed agent, ELSE `The current filter hides the only running agent.` or `The current filter hides all {0} running agents.`, with Show All Agents (primary) and New Agent (secondary); its buttons MUST have no ellipsis and MUST take the keyboard's focus as buttons do. |
| VIEW-7 | WHEN the person chooses New Agent, Resume Agent or Show All Agents in the empty panel, THE extension MUST open New Agent as its command does (PICK-16), open Resume Agent, or set the filter to All. |
| VIEW-8 | IF Facade Framework could not start in the window, THEN THE view MUST show, in place of its progress and cards, the failure's words as WIN-15 to WIN-17 gives them and, IF Windows Security blocked the program, a Learn More button, from a page that runs no script, loads no resource and escapes its text. |

### The cards

| ID | Rule |
| --- | --- |
| VIEW-9 | THE extension MUST show one card for each running managed agent that the agents watch (DAPI-19) reports and the filter shows, and none for a Guest; WHEN an agent ends, THE extension MUST remove its card. |
| VIEW-10 | WHILE the window's agents watch is disconnected, or Facade Framework reports an agent's machine not synced or its record unreachable (DAPI-19), THE extension MUST keep the agent's card with the state `Reconnecting…` and no dot; WHEN the machine is in step again, THE card MUST show the agent's latest record. |
| VIEW-11 | THE page MUST default to `Single-line list` (26 px row with 5 px side margins, 16 px terminal tab glyph, name and optional marker up to 60% of the text area, inline summary, 16 px toolbar ellipsis from U+EA7C of `media/codicons.woff`) and switch on changes to `facade.agentListStyle`. In two-line cards it MUST draw a card as two lines beside a 28 px round avatar with its dot, at least 44 px tall, padded 8 px at the top, bottom and left and 9 px at the right, with 4 px corners, the avatar 8 px before the text, the lines 8 px apart and centered on the avatar, each trimmed to its capitals and baseline without cutting a glyph, in whole pixels. |
| VIEW-12 | THE page MUST show the agent's name as a card's first line, or its full reference in the name's style WHERE it has no name, and MUST NOT show on a card its location, branch, CLI's name, model, YOLO or machine outside the identifying reference (VIEW-13). |
| VIEW-13 | WHEN a nonempty name repeats after case-sensitive trimming among all running cards including hidden ones, THE panel MUST append `· ` and the short agent ID 4 px after it. Visible cards with matching names and IDs MUST use full addresses in Pinned and in the flat list. Details and accessible labels MUST retain the full reference. The marker MUST use the name's 13 px style in the single-line list and the quieter 12 px style in two-line cards. |
| VIEW-14 | In the single-line list THE page MUST use at most 60% of the text area for name and marker together, without a fixed character limit. In both styles THE page MUST reserve the unabridged marker before fitting the name, allow horizontal scrolling within a marker too wide to fit alone, truncate only the name at its end with `…` between whole graphemes, collapse runs of white space, and refit from the original when its content, font or available space changes. |
| VIEW-15 | In the single-line list THE page MUST draw the tab glyph from `media/agent-icons.woff` or `media/robots.woff` (TAB-13). In two-line cards THE page MUST draw an agent's avatar as a 28 px circle with a 1 px inner edge of the text color at 14%, of `contrastBorder` in high contrast, showing the built-in's maker avatar for a built-in's icon, the robot's face with `robot-eyes.svg` over it for `facade-<robot>`, and `facade-pearl`'s for any other value. |
| VIEW-16 | WHEN a card is drawn, THE extension MUST take the icon of its agent's CLI from this machine's settings file as it is then: the entry's `icon`, else its `type`, else the CLI's name, AND MUST draw the cards of one state from one reading of it; WHEN `facade.json` is saved, created or removed, THE extension MUST draw every card again. |
| VIEW-17 | WHILE the pointer is over the panel and motion is not reduced, THE page MUST move each robot's eyes toward it a quarter of the remaining way each frame, to at most 4/32 of the face's width, the whole reach from a face and a half away; THE gaze MUST stay through focus changes, clicks, selection, details, states and scrolling, and through a menu taking the pointer inside the panel until VIEW-46's wait ends; WHEN the pointer leaves the panel, a captured pointer outside it included, THE eyes MUST return to the middle; WHILE they rest, THE page MUST compute no frame. |
| VIEW-18 | THE panel MUST keep the editor tab’s Pin (TAB-26). A pinned two-line card MUST show a 14 px filled Pin inset 7 px from the top and right. A pinned single-line row MUST show a Pin only when ungrouped, sharing its slot with the ellipsis. The passive Pin MUST give way to the controls. |
| VIEW-19 | In two-line cards, WHILE the pointer is on a card or its menu or details are open, THE page MUST show info, menu and, if available, Pin or Unpin at the end of the first line and otherwise return their room to the name except for the passive Pin. |
| VIEW-20 | THE card's buttons MUST have no Tab stop, no accessible name and no tooltip and MUST be hidden from screen readers; WHEN the person presses one, THE page MUST put the keyboard on its card, never on the button, and MUST NOT pass the press to the card's own click. |
| VIEW-21 | Both card menus MUST offer Pin Agent or Unpin Agent when applicable, targeting the exact run. A two-line card MUST also offer the same action directly with an outlined Pin or a filled Unpin button. |

### Dot, state and second line

| ID | Rule |
| --- | --- |
| VIEW-22 | THE extension MUST take a card's dot and its state's sentence from Facade Framework's state alone - an error first, then `Reconnecting…` WHILE VIEW-10 holds, then `waiting_for_you`, `starting`, `working`, `idle` and `just_done` alike, or any other - as the table gives them, adding no state but `Reconnecting…`. |
| VIEW-23 | THE page MUST draw a green dot, an overlay of the row's color breathing between 0 and 65% opacity every 1.8 s, WHILE an agent starts or works; a steady yellow one WHILE it requires attention; a red one for an error; none in any other state or WHILE VIEW-10 holds; WHILE a card is out of view, a green dot that keeps still; at the bottom right of the icon, with a 6 px diameter and 1 px ring in the single-line list, or a 10 px diameter and 2 px ring on two-line cards, the ring matching the row's color; and MUST NOT draw an unread dot, check mark, bold name or other badge. |
| VIEW-25 | THE second line MUST be one line, 12 px in the quieter color, ending in `…` where it does not fit, and MUST say the first that holds of: an error (VIEW-26); `Reconnecting…`; what the agent requires (VIEW-27); its start (VIEW-28); the last item sent (VIEW-29); its state's own words (VIEW-31). |
| VIEW-26 | WHEN a card is in Error, THE second line MUST say `Error: Startup timed out` IF Facade Framework gives the reason `not_ready` (START-44), or `Error: Facade tools unavailable` IF it gives `tools_unavailable` (START-46), never the words that come with a reason; ELSE `Error: {0}` with its CLI's words, a leading `Error:` of theirs removed; ELSE `Error: Check the terminal`. |
| VIEW-27 | WHEN a card requires attention, THE second line MUST say `Action required: {0}` with its CLI's words as Facade Framework gives them, ELSE `Action required: Check the terminal`, whatever Facade Framework's wait kind (DAPI-19). |
| VIEW-28 | WHILE a card is starting, THE second line MUST say `Starting {0}…` with its CLI's display name (`cliDisplayName`). |
| VIEW-29 | WHEN something was sent to an agent and no line before it applies, THE second line MUST say its text without its sender's name. In two-line cards THE line MUST start with the mark of its sender as Facade Framework's `said` records it (DAPI-19) - `🧑‍💻` for the person, `📨` for an agent or the command line, `🔔` for a result - and one space, never by a name or the text's first characters. THE single-line list MUST show no mark. |
| VIEW-30 | WHEN the last item sent is a result, THE second line MUST say all that follows the title of Facade Framework's notice (MSG-23, LIFE-31), AND MUST say the whole text WHERE it has no such title, as a notice from 0.1.0 or 0.1.1. |
| VIEW-31 | WHEN nothing was sent to an agent and no line before it applies, THE second line MUST say `Ready for input` WHILE idle or just done, `Working…` WHILE working and `Status unavailable: Check the terminal` WHILE unknown. |

### Details

| ID | Rule |
| --- | --- |
| VIEW-32 | WHEN the person presses a card's ⓘ or runs Show Agent Details, THE page MUST open its details with all four lines written, fading in as they slide 10 px in from the ⓘ's side over 400 ms with `cubic-bezier(0,0,0,1)`, and WHERE their card has no location, MUST keep them unseen until the extension's answer gives one; WHEN Escape is pressed, the person presses outside them, presses the ⓘ again, the focus leaves them, the list scrolls other than as it fits a resize, the view loses the focus, the gear opens its menu or the card goes, THE page MUST close them at once; a scroll within them MUST keep them open. |
| VIEW-33 | THE extension MUST give each card the session's name WHERE the agents watch gives one, and never its title, and the location it read for its agent's folder WHERE it has one (PICK-54); WHEN details open, THE extension MUST draw the known location or folder immediately, then refresh it with `location.list` on the agent's machine and answer with it, or with the folder itself WHERE it still has none, and MUST ask Facade Framework nothing else as details open; THE details MUST show four lines: the card's session's name, or `-`; the full reference; `Started {0}`; and the location's icon, name and context, with ` · {machine}` WHERE the agent is on another machine; THE panel page MUST NOT set native tooltips (VIEW-41). |
| VIEW-34 | THE details MUST be as wide as their card and within 4 px of the view's sides, in the `editorHoverWidget` colors and border with 4 px corners and the drop shadows `0 0 2px` and `0 8px 16px` in `widget.shadow`. The arrow MUST point to the opening button. Four 26 px rows MUST align their icon centres and text starts with the card and MUST NOT show an inset focus frame. The details MUST open 8 px below the card, or above it IF they do not fit below and there is more room above, keep that side while they fit there, scroll within themselves WHERE neither side has room, and be placed again WHEN their card moves or the view resizes; EACH line MUST stay on one line, cut at its end with `…` WHERE it does not fit, never wrapped. |
| VIEW-35 | WHILE details are open, THE page MUST take each fact from their card as the last state gives it, the location else from the extension's answer, MUST write a fact again only WHERE its words changed, and one holding selected text only WHEN the selection ends, MUST say the start again within a second of its words changing, and MUST let their text be selected. |
| VIEW-36 | THE page MUST say a start as `Started {0}`, how long before the extension host's clock - its time in the state plus the time since - in the steps and words of the age table, rounded, `just now` under 30 s; IF the start is ahead of that clock, THEN THE page MUST say the locale's date and time. |
| VIEW-37 | THE details MUST be a nonmodal dialog with no focus trap, named by their reference line; WHEN Show Agent Details opens them, THE page MUST scroll their card into view as little as it takes and put the focus in them, where the arrow keys, Page Up, Page Down, Home and End MUST scroll them alone, Tab and Shift+Tab MUST leave and close them and Escape MUST give the focus back to the card; a screen reader MUST hear `Session: `, `Agent reference: ` and `Location: ` before their values and `Started {0}` once. |

### Accessible text

| ID | Rule |
| --- | --- |
| VIEW-38 | THE card's accessible label MUST say, separated by commas: its name, its full reference, `Pinned` WHERE pinned, its CLI's display name, its state's sentence, and the last item sent WHERE the second line says it, as `Last input: {0}`, `Last message from agent {0}: {1}`, `Last message from the command line: {0}` or `Facade Code notification: {0}` with the notice's title. |
| VIEW-39 | THE card's accessible description MUST say, separated by commas, `Session: {0}` with the details' first line WHERE it has one, `Agent reference: {0}`, `Started {0}` in the age table's full words with the editor language's plural forms, and `Path: {0}` with the folder's whole path, and MUST be written again WHEN the card gets the focus, only WHERE its words changed. |
| VIEW-40 | THE list named `Agents` MUST be a tree of level-one headings and level-two cards when grouped, and a listbox of options otherwise. Each card MUST carry `aria-selected` with decorative icons hidden from screen readers. WHEN cards' state words change, THE page MUST say `{name}: {state}` for each, its reference for an agent without a name, politely in a live region, once for the whole state, and nothing again for the same words. |

### Order and selection

| ID | Rule |
| --- | --- |
| VIEW-41 | THE panel MUST list every running Pin once regardless of the filter, in roster order, before the other cards. With grouping enabled by default, THE panel MUST put Pins under Pinned before nonempty folder groups. With grouping off it MUST show one continuous list without headings or separators and preserve folder order and folded groups for later. All headings MUST be 26 px high without margins, use the semibold label font (12 px, weight 600), and reserve the chevron slot 4 px after the name. Both directions MUST use the same 12 px SVG with a 1 px stroke and its centre 0.5 px below the row centre. A heading with keyboard focus MUST show the editor’s focus outline, using the active contrast border in high contrast. A folded group MUST show a right chevron. An open group MUST show a down chevron only on hover, keyboard focus or while its menu is open. Same-name folders on one machine MUST add the shortest distinct parent suffix. Remote groups MUST append the machine name or ID and local groups MUST omit it. Folder names MUST NOT have a native tooltip. A new Pin MUST go last in Pinned and an unpinned card first among ordinary cards in its area. WHEN the selected agent changes groups, THE page MUST expand its new group. Restoring the grouped view alone MUST preserve collapsed groups. |
| VIEW-42 | Folders MUST start in name order with ties by path. Moving a folder heading MUST exchange adjacent visible groups and persist their order without reordering agents. After a move, the workspace MUST retain absent and hidden folder slots and append new folders in name order per batch. WHEN the person runs Move Up or Move Down on a card, THE extension MUST trade its place with the next visible card within Pins or among ordinary agents (restricted to the same folder only when grouped), leaving the hidden cards' places, MUST offer neither where the card cannot move that way, and MUST save the Pins' order in the roster and the order of all cards in the workspace's state by agent reference. |
| VIEW-43 | WHEN the person clicks a card, THE page MUST highlight it at once, and THE extension MUST select it and open its terminal; WHEN this window's New Agent or Resume Agent starts an agent, THE extension MUST select its card and THE page MUST scroll it into view once it has opened; THE selection MUST follow the agent tab that becomes active, MUST stay WHILE a file or another terminal is active, MUST go with its card and MUST be kept across reloads by agent reference; THE keyboard's card MUST NOT follow the selection once the person has moved it. |

### The card menu

| ID | Rule |
| --- | --- |
| VIEW-44 | A folder heading menu MUST offer New Agent Here... and Resume Agent Here..., each valid folder move and Stop All in This Group. Pinned MUST offer only Stop and Unpin All. Folder and single-line list ellipsis buttons MUST use a 20 px square centred vertically with the same inset at the right. Each stop command MUST immediately target only current members of the selected group without confirmation, excluding Pins for a folder and stopping only Pins for Pinned. In the single-line list THE page MUST show the ellipsis only on hover or while the menu or details are open. Unless occupied by a Pin, its 23 px of space MUST otherwise go to the summary without moving the icon or name. The single-line list MUST include Show Agent Details first. Both card styles MUST open the editor's native menu with the card's context, offering Pin or Unpin when available, Rename Agent..., available moves and Stop Agent in CMD-4 order. The menu MUST operate on its own card. |
| VIEW-45 | THE page MUST open no menu on the person's right click, on a card or elsewhere, and MUST keep the webview's default Cut, Copy and Paste out of every menu. |
| VIEW-46 | WHILE a card's menu shows, THE page MUST keep the card's buttons with the gear pressed; WHEN the page hears the pointer leave while a menu shows, THE page MUST keep the card it was on as under the pointer until it hears of the pointer again or 1000 ms after the menu is gone; IF the editor shows no menu within 1 s of the page opening one, THEN THE page MUST drop the card's menu mark. |

### Look

| ID | Rule |
| --- | --- |
| VIEW-47 | THE page MUST draw with the theme's tokens of the Look table, in whole pixels, and THE extension MUST contribute no color. |
| VIEW-48 | In the single-line list THE page MUST show the selected summary in the selection foreground. In two-line cards THE page MUST draw a selected card's quieter text at 80% only WHERE that keeps 4.5:1 on the selection, else whole; WHERE the theme's quieter color reads as its text color and the theme is not high contrast, THE page MUST draw quieter text in `foreground` at 75% WHERE that keeps 4.5:1 on `sideBar.background` and `editorHoverWidget.background`; WHERE the quieter color reads below 4.5:1 on the details' background, THE details' quieter words and icons MUST take the text color. |
| VIEW-49 | WHILE a high contrast theme applies, THE page MUST underline the selected name without outlining the row, outline the card under the pointer with a dashed `contrastActiveBorder` WHILE no menu shows, a button under the pointer or pressed with a dashed `toolbar.hoverOutline`, and the avatar with `contrastBorder`, and MUST draw a selected card's quieter text whole. |

### Motion

| ID | Rule |
| --- | --- |
| VIEW-50 | WHEN a card arrives after the first draw, under the same filter and WHILE motion is not reduced, THE page MUST open it from no height to its own as it fades in, over 200 ms with `cubic-bezier(0,0,0,1)`. |
| VIEW-51 | WHEN a card leaves because its agent ended normally, WHILE it is wholly in view, the list does not glide and motion is not reduced, THE page MUST fade it as its row closes up from its own height over 150 ms with `cubic-bezier(1,0,1,1)`, out of the Tab order and the accessibility tree at once; any other card that leaves MUST go at once. |
| VIEW-52 | WHILE VS Code's `workbench.reduceMotion` marks the page or the system asks for reduced motion, THE page MUST NOT breathe a dot, open or close a card, animate the details, move a robot's eyes, glide a scroll or fade the scrollbar; WHEN reduced motion turns on, THE eyes MUST return to the middle at once; THE page MUST send the extension the system's preference with `ready` and WHEN it changes. |

### Keyboard

| ID | Rule |
| --- | --- |
| VIEW-53 | THE list MUST be one Tab stop, on the focused folder heading or, where all are folded, a heading, otherwise on the visible card the person last moved the keyboard to while it is listed, else the selected card, else the first. |
| VIEW-54 | WHEN a key of the Keys table is pressed on the keyboard's card without Ctrl, Alt or Cmd, THE page MUST do what the table says, moving the focus and scrolling its card into view as little as it takes and ending a wheel's glide; a key held with Ctrl, Alt or Cmd MUST be left to the editor. |
| VIEW-55 | WHEN the person types a character on the list, THE page MUST go to the next card, wrapping, whose name starts with the characters typed within 750 ms of each other, ignoring letter case, a Space within that time counting as one of them. |
| VIEW-56 | THE page MUST NOT outline or frame a card for the focus, whether the keys, a click or the view getting the focus back put it there, nor the card a menu is open on; WHEN the keyboard's card goes while it has the focus, THE card in its place MUST take it; WHEN the view gets the focus back on no card, THE keyboard's card MUST have it. |

### The page

| ID | Rule |
| --- | --- |
| VIEW-57 | THE extension MUST send the visible page one state at the end of the moment in which things changed, every change of a shown card included, with no wait of its own (Facade Framework coalesces, MSG-50), MUST take the badge and context keys from that state, and MUST send nothing for a change to a hidden card, a change to the session's name or title alone, or a state equal to the last; FOR a report of a shown agent WHILE no state is waiting to be sent, THE extension MUST make that agent's card again to compare it with the card last sent, AND MUST make the other cards and the state again only WHERE that card changed. |
| VIEW-58 | THE page MUST draw only what the extension sends and report what the person did, MUST keep a card's element, face and dot through every change of what it says, and MUST write only the parts that changed, nothing of a card the state leaves as it was. |
| VIEW-59 | THE extension MUST send only to the page generation that last said `ready`, MUST keep it while the view is hidden and forget it on disposal or replacement, and MUST NOT act on what another generation says; THE page MUST ignore what is sent to another generation. |
| VIEW-60 | WHEN the page sends an action, IT MUST name the card's agent, for a card's action, and an action ID of its generation; THE extension MUST act on that agent alone WHILE it runs, answer `gone` otherwise, and send the outcome only to the page that asked; WHEN a click's open fails, THE page MUST give the highlight back to the selected card. |
| VIEW-61 | WHEN either side receives a message of a type it does not have, without a field its type has, with a field of another type or with any other field, IT MUST refuse it and do nothing; THE extension MUST log it and THE page MUST tell the extension. |
| VIEW-62 | THE extension MUST request that VS Code retain the agent list when hidden. WHEN it returns, THE extension MUST send updated list settings and the latest changed state before queued commands without waiting for a second `ready`. WHEN VS Code creates a replacement page, THE page MUST restore folded groups by their keys before laying out the list, the scroll position within the list, and the keyboard's card, WHERE it is still listed, that the page before saved in the webview's state, without taking the focus. |

### Page security

| ID | Rule |
| --- | --- |
| VIEW-63 | THE page MUST have the policy `default-src 'none'; style-src <cspSource>; img-src <cspSource>; font-src <cspSource>; script-src 'nonce-<nonce>';` with 16 random bytes of nonce for each page, and THE extension MUST let it load from `media/` and `dist/webview/` alone. |
| VIEW-64 | THE page MUST draw every word from outside as text, never as HTML or a command link, THE extension MUST escape `<` in the words it embeds in the page, and THE page MUST fetch nothing. |

### Scrolling

| ID | Rule |
| --- | --- |
| VIEW-65 | WHEN a wheel turns over the page without Ctrl, THE page MUST read it as VS Code's lists do, MUST scroll 50 px a line times `mouseWheelScrollSensitivity`, `fastScrollSensitivity` times more with Alt, along the main direction alone, rounded away from zero to whole pixels, within the list's ends, and MUST keep the wheel within the list. A horizontal wheel MUST scroll an oversized marker on the targeted card (VIEW-14). WHEN Ctrl is held, IT MUST leave the wheel to the editor. |
| VIEW-66 | WHERE `workbench.list.smoothScrolling` is on and motion is not reduced, THE page MUST glide a physical mouse wheel's scroll over 125 ms, easing out, by VS Code's classifier with the window's zoom taken out; WHEN a key or another scroll moves the list, THE page MUST end the glide where it is. |
| VIEW-67 | THE page MUST hide the browser's scrollbar and draw over the right edge, WHERE the list overflows, a scrollbar 10 px wide with square corners, or 8 px with `cornerRadius.small` corners WHERE `workbench.experimental.modernUI` is on, in the `scrollbarSlider` colors over `scrollbar.background`, its slider proportional and at least 20 px, taking no width. |
| VIEW-68 | THE scrollbar MUST show WHILE the pointer is over the view or drags it and for 500 ms after a scroll, appearing over 100 ms and fading over 800 ms, both linear; WHEN a drag is released outside the view or cancelled, or the window loses the focus, IT MUST NOT stay shown. |
| VIEW-69 | WHEN the person clicks the scrollbar's track, THE page MUST center the slider there, or move one page WHERE `workbench.list.scrollByPage` is on; WHEN the person drags the slider, IT MUST hold the pointer, and on Windows MUST put the list back where the drag began WHILE the pointer is more than 140 px to the side. |
| VIEW-70 | THE page MUST fit its content and scrollbar to the part of the view the editor shows, keeping the right and bottom edges one device pixel inside reported bounds, the list's 4 px sides, and with `modernUI` 2 px at the scrollbar's ends and 1 px at its side, so that the last card and the scrollbar stay whole at every display scale. |

## The empty panel

| Why | Says | Buttons |
| --- | --- | --- |
| The agents watch reports no running managed agent, whatever the filter and whether a folder is open | `No agents are running. Start a new agent or resume a previous session.` | New Agent (primary), Resume Agent (secondary) |
| The filter shows no card while agents run elsewhere | `The current filter hides the only running agent.` or `The current filter hides all {0} running agents.` | Show All Agents (primary), New Agent (secondary) |

The words wrap; each button is as wide as the view, at most 300 px, the buttons 8 px apart. No folder is needed: New
Agent starts where PICK-16 says. There is no field for writing to agents.

## A card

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
`avatar-grok.png`, `avatar-kiro.png` (`kiro-cli`), `avatar-qoder.png`, `avatar-omp.png`, `avatar-copilot.png`,
`avatar-kimi.png` and `avatar-qwen.png`. The `kimi` and `qwen` images are available for display. New Agent lists only the available entries
returned by Facade Framework (PICK-18). With Framework 0.1.1, an added entry named `kimi` of type `custom`
keeps its configured icon or the pearl robot when this machine can read the entry (VIEW-16). Remote
agents use this same local lookup. Without a matching entry, the name can select the Kimi Code icon.

A robot `facade-<color>` is `robot-<color>-face.svg` with `robot-eyes.svg` over it, for each of the 16 robots.

The buttons on two-line cards use the editor’s `info` and `gear` icons. At rest they are in the quieter color, at 80% on a selected card; under the pointer or pressed, in
`icon.foreground` on `toolbar.hoverBackground` or `toolbar.activeBackground`. The overlay scrollbar may cover the last
button's hover color, never its icon.

## Dot, state and second line

Facade Framework decides the state (MSG-48); the extension gives each its dot
and its sentence. The first row that holds decides.

| Facade Framework's state | Dot | Second line |
| --- | --- | --- |
| `error` | Red | `Error: {0}`, what went wrong as below |
| Any other, its machine out of reach (VIEW-10) | None | `Reconnecting…` |
| `waiting_for_you`, whatever kind of wait (DAPI-19) | Yellow, steady | `Action required: {0}` with its CLI's words, else `Action required: Check the terminal` |
| `starting` | Green, breathing | `Starting {0}…`, such as `Starting Codex…` or `Starting Codex · work…` |
| `working` | Green, breathing | The last item sent, else `Working…` |
| `idle` or `just_done` | None | The last item sent, else `Ready for input` |
| `unknown`, or any other | None | The last item sent, else `Status unavailable: Check the terminal` |

The green dot breathes every 1.8 s, an overlay of the row's own color going from 0 to 65% and back, by opacity alone.

What went wrong, by what Facade Framework gives with the error (`state_detail`):

| It gives | Second line |
| --- | --- |
| The reason `not_ready` (START-44) | `Error: Startup timed out` |
| The reason `tools_unavailable` (START-46) | `Error: Facade tools unavailable` |
| No reason, but its CLI's words | `Error: {0}`, a leading `Error:` of theirs removed |
| Neither | `Error: Check the terminal` |

The last item sent:

| Sent by, as Facade Framework records it (DAPI-19) | Second line | Accessible label |
| --- | --- | --- |
| The person (`human`) | `🧑‍💻 {0}` | `Last input: {0}` |
| Another agent, by its ID | `📨 {0}` | `Last message from agent {0}: {1}`, `{0}` the sender's recorded name, else its alias |
| The command line (`command_line`), such as `facade send` | `📨 {0}` | `Last message from the command line: {0}` |
| Facade Framework (`facade`): a result | `🔔 {0}`, what follows the notice's title | `Facade Code notification: {0}`, the whole notice |

The single-line list leaves out the mark. The title of a notice, such as `Agent Cedar (a7@mac) · Blocked`, ends with
`Not delivered`, `Delivery unconfirmed`, `Blocked`, `Error` or `Ended`. From this one the card shows
`🔔 The CLI is waiting for a response. …`.

## Details

Use `facade status <reference>` to inspect the effective YOLO setting. The age is relative to
the extension host’s clock and the run’s `started_at`. A future start shows the date and time (VIEW-36).

| Icon | Line | A screen reader hears |
| --- | --- | --- |
| `comment-discussion` | The CLI's session name (`session_name`) from the agents watch (DAPI-17), else `-`. The terminal title is never shown here: it is the CLI's own words and names no session. | `Session: {0}` |
| `tag` | The full reference, such as `a3@devbox` | `Agent reference: {0}` |
| `clockface` | `Started {0}` | `Started {0}` |
| `repo`, `worktree` or `folder` | Its folder name and, in quieter text, its context as PICK-5 writes it, with ` · {machine}` for an agent on another machine | `Location: {0}` |

Each fact uses 13 px text and a 16 px icon centred in a 26 px row. The rows share their card's columns.
The text stays on one line, cut at its end with `…` where it does not fit. The location name and context
are cut together. Details whose card has no location yet stay unseen while the extension reads it, then
enter with all four lines. Show Agent Details acts on the selected card while it is shown
(CMD-7) and opens nothing for a card gone meanwhile.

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

Each unit is rounded. Open details reckon their start again every second.

## Keys

| Key | Does |
| --- | --- |
| Tab, Shift+Tab | Leaves the list, which is one Tab stop |
| Up, Down, Home, End | The card before or after, the first or the last |
| Page Up, Page Down | As many cards as are wholly in view, less one, at least one |
| Enter, Space | Opens the card, as a click does |
| F2 | Rename Agent (AGENT-10) |
| Shift+F10, the menu key | The card's menu, under its gear |
| A character | The next card whose name starts with what was typed |
| Escape | Closes the details |

Each move scrolls its card into view as little as it takes and ends a wheel's glide. The extension contributes no key
binding (CMD-8).

## Look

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

## The page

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

## Why it works this way

- Agents start agents, many at a time, so the panel lights only what needs the person: a finished turn stays quiet,
  and the badge counts only yellow and red.
- Unknown and `Reconnecting…` are never red: neither asks anything of the person, and one machine's lost connection
  would turn every card on it red at once.
- A state has one sentence, on the card and for a screen reader alike, so a change of words has one place.
- A finished turn says `Ready for input`, as an idle agent does: either way the agent can take the next message.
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

## Not done

- No unread dot, check mark, bold name or other badge; no queue of agents needing attention and no command to go to
  the next one.
- No location, branch, CLI, model or YOLO on a card, and no tooltip for text a card cuts off.
- No grouping by creation tree. Each group stop affects only the chosen group.
- No agent menu outside a card and no right-click menu.
- No field for writing to an agent: the terminal is where the person types.
- No mark of which filter applies.
- No page for a missing Window Component: without one, stale tab cleanup is skipped (WIN-33).

## Pitfalls

- Rendering tests can supply cards the host never sends, including a blocker without a dot or a
  normal end (VIEW-51). Check host decisions separately. Make a card visible before testing updates.
- A session rename alone may wait for the next card update. Keep the session title for pickers.
  Details use the name from the agents watch, which can be absent (DAPI-17).
- Show the known location immediately and request a fresh location when details open (VIEW-33,
  PICK-55). A retained page keeps its generation. A replacement must say `ready` before receiving state.
- Both sides validate whole messages. Adding a field to one side alone can make the other side
  reject the entire message. Check the host and the webview together.
- The menu's handoff of the pointer relies on the `vscode-context-menu-visible` class the editor puts on the page's
  body, which no VS Code API promises; if it goes, a card under a menu loses its buttons.
- `NOTICE_TITLE` knows a notice's title as Facade Framework writes it (MSG-23, LIFE-31). A card shows a title with other
  words whole, before the rest of the notice (VIEW-30).

## Inconsistencies and open questions

1. **Status dot.** Rendering tests draw the dot they receive. Check the mapping from a blocker
   to its dot separately (VIEW-23).
2. **An agent on another machine and its icon.** `entryIcon` reads this machine's `facade.json` by the CLI's name, so
   an agent on another machine shows the icon this machine's settings give that name, else `facade-pearl`, whatever
   its own machine says. Options: keep; or a Framework field with the entry's icon on each agent.
