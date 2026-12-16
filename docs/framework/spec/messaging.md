# Messaging

## Guide

Messaging is how agents, Guests and the person's Shell send text to each other through Facade Framework. A message
is saved in its recipient's inbox on the recipient's machine, then typed into a managed agent's input box by that
agent's typist, or read by a Guest with `read_messages`. This document covers the two ways to send (MCP
`send_message` and Shell `facade send` with `-w` and `-r`), storing, the delivery deadline and withdrawal, replies and
addresses, 🔔 notices, how the typist reads the input box and types into each of the twelve CLIs, how agent states
affect delivery, delivery after a daemon takeover or crash, and how a message and its reply cross machines. It was
written against the 0.0.2 candidate; every rule cites its code and a covering test in the Reference.

```mermaid
flowchart TD
    S1["Agent or Guest: send_message"] --> A
    S2["Shell: facade send, -w, -r"] --> A
    A["Sender's daemon: check text, resolve address, check reply_to and request ID"]
    A -->|"recipient on another machine"| F["Forward one agent.send over SSH: wake, never install"]
    A -->|"same machine"| I
    F --> I["Recipient's daemon: save in inbox as mN, pending, with a deadline"]
    I -->|"managed agent"| T["Typist: wait for an empty input box, probe if unsure, paste, Enter, confirm"]
    I -->|"Guest"| R["read_messages takes it"]
    T --> D{"Settled"}
    R --> D
    I -->|"deadline passes first"| W["Fail, and withdraw it if nothing was typed"]
    W --> N["Failed-send notice to an agent or Guest sender"]
    D -->|"-w or -r"| P["Shell prints the receipt or the reply"]
```

### Rules

1. **MSG-1** `send_message` saves the message in the recipient's inbox and returns at once with its full address
   (such as `m42@devbox`); it does not wait for delivery.
2. **MSG-2** `facade send` returns once the message is saved and prints `Saved …`; with `-w` it waits for the
   delivery's outcome; with `-r` it waits for one linked reply and prints its text.
3. **MSG-3** A message is nonblank, at most 8,000 characters and 540 lines, with no control characters but tab and
   line breaks; anything else is refused before it is kept.
4. **MSG-4** A send repeated with the same request ID (same sender and target, within an hour) gets the first
   message's answer; no second message is kept.
5. **MSG-5** Sends made over one MCP connection are saved and handed to each typist in the order they were made.
6. **MSG-6** With YOLO off, an agent or Guest can message only agents of its own creation tree.
7. **MSG-7** A send to an ended agent or a run whose stop has been accepted is refused as `ended` before
   anything is kept (LIFE-7).
8. **MSG-8** A custom program (a run with no CLI rule) cannot send; a send to one is refused over MCP, while the
   Shell's send is saved and then fails as unsupported.
9. **MSG-9** Each machine numbers the messages it receives (m1, m2, …) from its own counter, never reuses a number,
   and keeps messages for 30 days.
10. **MSG-10** Every delivery fact is written to the store before it is acted on, so a restart never types a message
    twice.
11. **MSG-11** A managed agent sees one `📨 Message mN from <sender>` line above the text. An agent or Guest
    sender appears as `Name (address)` when its name is known. A waiting Shell request shows
    `from command line (cN@machine)`. A plain Shell message shows `from command line`. A reply adds
    `· in reply to mK`. These headings are fixed to the format shipped in 0.0.2. A notice starts with
    `🔔 Facade (cannot reply) ·`.
12. **MSG-12** `reply_to` must name a message in the replier's own inbox from the agent being answered; messages from
    the command line without a reply wait and notices take no reply.
13. **MSG-13** An agent answers a waiting `facade send -r` by sending to `cN@machine` with `reply_to` `mN`; only the
    original recipient can answer, the first reply wins, and the Shell prints it; nothing is typed.
14. **MSG-14** For `-r`, delivery and the reply share the one `-t` budget (default 30 seconds).
15. **MSG-15** A Guest's messages are never typed; they wait in its inbox until `read_messages` returns them or their
    deadline passes.
16. **MSG-16** Messages that `read_messages` returns count as delivered; a managed agent's read can take a message
    before its typist pastes it, and then it is never typed.
17. **MSG-17** Only a Guest may wait in `read_messages`; a managed agent with a CLI rule is refused and told to end
    its turn.
18. **MSG-18** An MCP or plain Shell message has 29.5 seconds from its save to be delivered; a `-w` or `-r` message
    has the command's remaining budget (at most 300 seconds) less 0.75 seconds. MSG-55 moves the deadline on while
    the draft grows.
19. **MSG-19** A message whose paste never began by its deadline fails with nothing typed and is withdrawn, so it
    can safely be sent again.
20. **MSG-20** A message whose paste began but was not confirmed fails as `submission_unconfirmed` half a second
    after its deadline, as MSG-55 moved it.
21. **MSG-21** Cancelling a send before its paste begins withdraws the message and keeps nothing; once the paste
    began, delivery goes on.
22. **MSG-22** Notices are never withdrawn; a notice that could not be typed stays readable with `read_messages`.
23. **MSG-23** When an agent's or Guest's MCP send fails, the sender gets a 🔔 notice saying why, what reached the
    terminal and whether it can resend.
24. **MSG-24** The agent or Guest that started an agent gets one notice per incident when that agent has waited 30
    seconds for permission, an answer or sign-in, or for any input while its start prompt is still to be typed, or
    has been in Error for 30 seconds.
25. **MSG-25** The creator gets a notice when its agent ends, unless the creator stopped it.
26. **MSG-26** A failed first prompt from an agent or Guest becomes a start result in the starter's inbox.
27. **MSG-27** A notice for another machine is tried once; without a connection it is logged and dropped.
28. **MSG-28** The typist pastes one message at a time: the start prompt first, then messages by number.
29. **MSG-29** Nothing is pasted until the input box reads empty; a draft that is not the message's own is never
    typed over.
30. **MSG-30** A menu shown in place of the input, or a question the CLI reports, holds delivery until an ordinary
    frame shows the input again. When the reader cannot locate an input or a native menu, it checks
    for a full row of the CLI rule's dialog text near the bottom before reporting unknown input.
    A match counts as a menu with no specific wait kind. It can show Waiting for you (MSG-48),
    pause the startup deadline (START-45) and determine the reason given for a failed delivery.
31. **MSG-31** When the box shows text that may be a hint or a draft, the typist types one space and one Backspace
    to tell them apart. It remembers findings for each row until the person or a key call edits the input or
    the CLI starts a new run. A row drawn in a synchronized update closed by the CLI can
    confirm the effect of a probe key immediately. Unsynchronized output needs two matching complete readings.
    A new ambiguous frame can be probed after a message reserves its paste and before any paste bytes go in.
    Before Backspace, Facade verifies that its space still occupies the expected input position.
    After Backspace, a complete redraw of the same input on another row, where output above moved it,
    counts as the input.
    A complete reading that shows the original text shifted by Space holds the draft, even before
    the first read after the key. A complete reading that contradicts a hint discards that verdict
    for this probe. A blank paint with the caret still one cell past the probe's starting caret
    cannot establish a usable input while that Space is outstanding.
    If a complete frame still shows a draft when delivery expires, the receipt gives the draft
    as the reason while Backspace remains unconfirmed.
32. **MSG-32** A probe space that the CLI draws late (after 2 seconds) where the input started is still taken back.
    A complete redraw after a late Backspace can restore the verdict if no other input went in. Ordinary
    output needs two matching readings of the restored input. A synchronized update after the Backspace
    write can supply an ordinary reading when the CLI closes it after the viewer's timeout.
    If the first ordinary reading is still current at the probe deadline, the second uses the
    first reading's original time.
33. **MSG-33** The message goes in as one bracketed paste with line breaks as carriage returns (on Windows, CLIs
    with a console rule get key presses instead), plus one trailing space when it ends in a visible character.
    On Windows, where Enter waits for the end of the paste (key presses, and OpenCode's paste), a message whose final
    whitespace holds a line break goes without that whitespace, so the trailing space follows its last visible
    character. A console rule can add one press of a key that types nothing after the text, for a CLI that takes an
    Enter during fast typing as a line break. On Windows, Oh My Pi's rule asks for key records: its whole paste,
    brackets and line breaks too, goes as key-down records, and the Enter after it and other keys go as before. Oh My
    Pi turns on win32-input-mode itself and keeps a paste's content as it arrives, and the console host makes each
    carriage return of a plain paste an Enter record, which would stay in the message as text.
34. **MSG-34** Enter is pressed once the paste has shown unchanged for the CLI's settle time.
    With a zero settle time, the typist can press Enter as soon as it sees the message's own draft.
    The submission check in MSG-39 also applies after an overlapping edit. The message's own draft shows
    its text or the placeholder the CLI's paste rule draws for it. Where the rule lets the placeholder
    stand among typed text, as Codex and Muse Code fold each run of keys they take at once, the draft
    can show parts of the text as typed and each other part as a placeholder whose number counts
    exactly that part's characters, in order. A fold can end between an emoji and the U+FE0F that
    follows it, which then shows nowhere, so the one right after a counted part need not show. A
    box can hide the start of a long message: rows scrolled out above, or a full editor that cuts
    its top without a mark. Facade Framework then takes what the box shows for the message's end only where it is that end and no earlier part of
    the message would draw the same: typed text and counted placeholders, read backwards from the
    end, or a full editor's rows up to a cursor that stays on the last character of a full row.
    Comparing leaves whitespace out, so a part folded after a blank line can draw as one that ends
    two characters earlier would. On Windows, the blank rows a box shows above a placeholder rule
    out an earlier point whose text has no such blank lines before that part.
35. **MSG-35** A message counts as typed only when the CLI visibly takes it: an empty box after the Enter, the CLI's
    submission hint after Facade Framework's own Enter, or the person's Enter over the whole paste.
36. **MSG-36** Where the CLI's rule allows, the typist retries Enter on its own unchanged, unedited draft while
    writing is allowed. Grok Build can use the same draft without a new redraw when MSG-39 permits it.
    A live delivery with a retry interval allows up to three Enters. Qoder has no retry interval.
    A daemon that restarts may begin again.
37. **MSG-37** At the deadline the delivery is reported and the typist erases nothing: what it typed stays in the
    input, where it can be read and submitted by hand. The message is reported as not confirmed, with what is known
    of its text and its Enter, and is never withdrawn; a crash before the write's receipt is kept can leave its
    Enter unknown. No other message is pasted while the input shows that text. The typist lets the input go once it
    reads empty after showing the paste, shows other text in its place, or takes a person's keys; a delivery whose
    Enter is written also lets go of an input that a complete reading shows empty, without waiting for a new frame.
    A paste the CLI has yet to draw keeps the input, so that no other message joins it. An edited, collapsed or
    revealed paste is the person's from the deadline on.
38. **MSG-38** Working does not hold delivery; the input box alone decides.
39. **MSG-39** Attached keys and structured typing go before delivery. After an edit reaches the terminal,
    delivery waits for a complete input frame that shows its effect. Some keys never show one: a CLI can
    ignore keys that leave no text, such as an Escape with nothing to cancel, a menu can close on a key
    that answers it, a key that can bring earlier text back, such as Up, Down, Tab, Ctrl+N or Ctrl+P,
    can find none for an empty input, and a prompt of the CLI's own that its rule does not read can take
    keys written while a complete frame could not read the input. Once a complete frame shows the input
    empty, delivery stops waiting for keys that leave no text 2.5 seconds after the write. It stops
    waiting for keys a menu could take, and for text written while a complete frame could not read the
    input, once the complete frames drawn after them have shown the input empty for 2.5 seconds. It
    stops waiting for a key that can bring earlier text back, written while a complete frame showed the
    input empty, once the input has read empty for 2.5 seconds since that key. Other text, such as text
    written into a readable input or while a frame was still being drawn, and a clear to the line start
    that may leave text unshown still wait for their frame. The messages waiting when delivery stops
    waiting this way overlap those keys, and so do the messages that come within the next 2.5 seconds
    when the keys wrote text or could bring earlier text back. A delivery that overlaps an edit keeps
    that fact even after the composer redraws.
    Before issuing or retrying an automatic Enter for that delivery, the actor checks a complete,
    unobstructed frame drawn after the last composer or delivery byte reached the terminal. The draft must show the whole original text or exactly one
    placeholder for the paste, with no other visible text. The CLI's paste rule defines the marker
    and how its displayed size is measured. An exact displayed size must match the paste.
    A marker with no exact size is evidence only while the paste is the last composer write.
    Terminal reports and replies preserve the order of the bytes and leave that boundary in place.
    The comparison ignores display padding at
    the ends of rows and blank lines at the end of the draft. A displayed row break counts as a line break
    unless the terminal marked it as a soft wrap. Before the first automatic Enter for a paste that the
    current daemon began, while the paste is still the last composer write, the actor may compare the
    whole visible text of the draft with the paste after normalizing both to NFC and removing all
    whitespace from both. The results must be identical. If it cannot confirm the draft by its deadline
    (MSG-55), the sender gets an unconfirmed outcome and the composer keeps its text. A person's Enter can still
    confirm delivery under MSG-35.
40. **MSG-40** Kiro's collapsed paste gets one Tab to reveal it, and Enter waits for the whole draft.
41. **MSG-41** After a daemon restart, each waiting message is taken up with only the time it had left; a paste in
    progress is finished, not typed again.
42. **MSG-42** During a takeover, a paste in progress is settled first and no new paste starts; waiting messages are
    typed by the next daemon.
43. **MSG-43** After recovery, a CLI whose state came from its own reports is narrowed by one column so it redraws,
    and delivery waits for a fresh frame; Muse keeps the narrower width until it draws.
44. **MSG-44** A message to another machine is forwarded once over SSH, waking that machine with the Facade Framework
    it has (never installing or upgrading), and is saved only on the recipient's machine.
45. **MSG-45** If a forward's outcome is unknown, it is sent once more with the same request ID, and the recipient
    answers with the first message.
46. **MSG-46** A `-r` across machines keeps its connection open on both ends until the reply arrives or the wait
    ends.
47. **MSG-47** An SSH session stays open for 10 minutes after its last work, so an ordinary reply can come back over
    a connection that only the other machine can open.
48. **MSG-48** The state is decided in a fixed order: Ended; a blocked or error report; a question or menu; lost
    tools; Just finished; Working (held two seconds after it stops); Starting; Idle; Error (showed nothing); Unknown.
    A CLI whose state is read around its message input shows it by the whole screen, at any terminal height. Where the
    CLI frames its input, the input's edge is the screen's lowest row of frame characters alone; elsewhere it is the
    line the terminal's cursor is on, visible or hidden, or goes on from, when that line starts with a prompt sign to
    the left of the cursor. A dialog control below the edge or a starting cue anywhere means that no input shows. A
    working line counts on the edge or anywhere above it. Where no input shows, a sign-in or approval cue counts anywhere on the
    screen, and no working line does. Reading an input this way cannot authorize typing into it.
    When the output of a custom program contains a shell prompt marker (`OSC 133 ; A`), Facade
    Framework clears the Working or Waiting for you state. The custom program may be a shell that
    has just regained control from a CLI. If Facade Framework started a CLI using that CLI's rule,
    it ignores the marker because the CLI itself may emit it. Devin emits the marker for every
    message it displays in the conversation. If a person starts Devin from a shell running as a
    custom program, a message that arrives while Devin is working still causes the agent's card to
    show Unknown until Devin reports its state again.
    Tools that never connected to a CLI that has shown nothing yet count as showing nothing (START-46). When the
    state falls from Idle or Just finished to Unknown, as when a CLI clears its screen to exit, clients keep seeing
    the earlier state for up to two seconds. After a person types in an attached terminal, until Facade next types into
    the CLI or a new run starts, this also applies when clients last received Idle or Just finished and a state
    decided since, such as Working reported for an exit command, has not reached them yet. Facade Framework decides
    as it would without that.
49. **MSG-49** A turn that ends while nobody watches shows Just finished until someone attaches.
50. **MSG-50** Waiting for you and Error are published at once; other state changes within 200 ms.
51. **MSG-51** Grok Build takes no message while `Starting session…` shows above its box or its `/model` menu is
    open. Its trust question and tool approval cards wait for permission. Its AskQuestion form waits for an answer
    when a numbered radio-option row and its submit hint appear together; a quoted form above an ordinary composer
    does not make that composer a question. Its `[Pasted: N lines]` and
    `[Pasted: N KB]` placeholders count as the message's own paste. The typist presses Enter once the draft
    has settled (MSG-34).
53. **MSG-53** A box reads the same when its CLI's look varies around it. A row of only rules, blocks, background
    color or scattered dots counts as blank where the reading expects a blank row, and dots scattered after the cursor
    on its row are not text. A box that misses one of its rules or borders still reads where the cursor places it, the
    CLI's menus and questions first. So an empty box still reads as empty with a rule line more or fewer, a background
    band in place of a blank row, a startup animation, a notice above it, also one whose first rows have scrolled out
    of view, a notice before the mode its footer names, or another width, and a draft, menu, question, sign-in or
    start never does. A placeholder that lost its dim attribute reads as a draft unless the CLI's rule probes it
    (MSG-31).
54. **MSG-54** When a delivery fails, the sender's reason adds what Facade Framework saw: why the input was not
    recognized, or what it showed after an Enter that was not confirmed. The daemon logs a warning for each failed
    message with its sender, recipient, reason, what the input showed, the CLI and where the recipient's screen log
    has it. The phrases describe observations: text could have been a hint or an unfinished draft, and a line break
    or the message still showing after Enter does not prove submission. When submission is unconfirmed for an
    unwithdrawn message whose full text and submission key were written, the failure notice gives the text fact,
    the key fact, then the unconfirmed submission with any observation, and the instruction to check before resending.
    Without an observation, that notice says submission could not be confirmed without adding a deadline. The Shell
    names the recipient's message input and gives attach or screen commands to check its terminal.
55. **MSG-55** A paste's deadline moves on while its draft grows. The first reading of the input that shows part of
    the paste only marks how much it shows. Each later reading that shows more of the paste typed, in order, than
    every reading before it moves the deadline to 29.5 seconds after that reading. It never moves earlier, and never
    past 300 seconds after the paste began, the longest a `-w` send can wait. A
    CLI's redraws and animations show no more of the paste, so they never move it: a draft that never grows fails at
    the deadline MSG-18 set, and one that stops growing fails 29.5 seconds after it last grew. Every CLI's draft is
    measured the same way, and the CLI may wrap its rows between two words or two characters. A draft that scrolled
    or folded parts of the paste, or is long and begins as the paste does but does not read on from there, is read
    from its end: its last 32 characters, placeholders whole, count the paste as far as the earliest point that draws
    them. So a repeated passage can only count for less, and a character that a console left or lost above them hides
    no growth. This count only moves the deadline: it never shows that a paste is whole (MSG-34). A send's `-t` budget
    stays how long the command waits: where it ends first, the command reports that it timed out waiting for the
    delivery, and the delivery goes on. The deadline a send forwarded from another machine carries (DAPI-26) works
    the same way: the paste's deadline may move past it, the waiting sender sees the same timeout as a local `-t`
    wait, and the cancel its machine then sends withdraws the message only if its paste has not begun. A restart
    takes the message up with the deadline saved for it.
56. **MSG-56** A draft is what was typed. Text a CLI draws after the cursor on its row in another color than the text
    before it, or dim after text that is not, such as Oh My Pi's prediction, is left out of it. So is a command's
    argument hint that an editor's rail rule describes, after that command at the start of the draft, even in the typed
    text's own color, such as Copilot's `[print]` after `/exit`. So are the rows under the cursor's row that show the
    CLI's suggestions for what is typed, down to the frame's lower rule, as Muse Code's `/usage  Show session usage`,
    where its rule describes such a row. Those rows are told by the pattern the rule gives, not by their color: Muse
    Code 1.4.25 colors a slash command the person typed as it colors its suggestions, so color alone could take typed
    text for one.
57. **MSG-57** A draft that changed after Enter stays as it is: the typist neither erases it nor pastes the message
    again, whether the CLI or a person changed it, and the delivery fails at its deadline as not confirmed (MSG-37).
58. **MSG-58** A line a person types by hand and enters is said by them once the CLI shows that it took the line, with
    none of the checks that prove a message's delivery. When their Enter goes on, after its hold of up to 150 ms, the
    line is the draft a complete frame shows, also one the CLI drew before their last key or before a terminal report,
    but not one it drew before their Ctrl+C. Where that frame may not show their last keys, because the CLI drew nothing
    after the last bytes they or their terminal wrote or a synchronized update was open, the last draft the CLI draws
    after the Enter, before the person or Facade Framework edits the input again, is the line. A cursor move after the
    Enter leaves the line as it is, and any other key but text ends it, whoever sends it; while the person's Escape may
    still be a key of its own, frames give the line its draft but do not say it. The person's Ctrl+C before an Enter
    takes what they pasted before it out of that Enter's line. Another Enter before the CLI takes the line goes on over
    it: with no edit since, with what was pasted into it, and with its draft where that Enter's frame shows none. After
    text or a paste, a draft that goes on from the earlier line keeps that line's text, and only what was pasted since
    fills the placeholders after it; a frame that may not show the person's last keys and still shows only the earlier
    line shows nothing of a new paste. A paste of only whitespace, or one the draft shows as itself outside every
    placeholder a paste fits, is behind none. Where the draft shows as many placeholders as there are pastes that fit
    them, apart from each other, and each of those pastes fits the one in its turn, the pastes take them in the order
    they came. Otherwise pastes that fit the same placeholders, which no other paste fits, are told apart only by their
    order, so where the draft shows a different number of them, those placeholders stay, as does one whose paste is not
    known. The first complete frame within 4 seconds, in output order, that reads the input empty, or shows a menu, a
    question or the rule's submission hint, says it, unless text Facade Framework submitted is said first. After those 4
    seconds no frame says it, but another Enter still goes on over it as long as every frame since the Enter has shown a
    draft. A draft after a cursor move does not go on from that line. Before then, frames the rule cannot read leave it
    waiting, and a line that never showed is never said. An Enter that answers a menu or question, makes a line break or
    goes over a message's paste says no line of the person's, also where the CLI draws the line after the Enter; the
    message is said once its delivery is proved (MSG-35). Once a complete frame draws the input again in place of a menu
    or question with text that may be its hint, or the daemon has seen an ordinary frame show the input again after the
    CLI withdrew a question it reported (MSG-30), an Enter goes to that input, also while messages still wait for a
    probe (MSG-31). A menu that gives the input back with the person's draft, and no such frame first, still takes the
    next Enter as its own.
59. **MSG-59** A CLI rule's dialog list contains only patterns for visible text. A match identifies a
    menu, including a command prompt, a separate answer field or a search field that accepts
    text outside the conversation. Check the last six nonblank rows for controls and for
    search and sign-in notices, which can stand above wrapped footers. A specific wait kind from
    the CLI or its rules takes priority. The list cannot authorize typing, choose a response
    or send a key.
60. **MSG-60** Read the person's line in each complete frame that no synchronized update may still
    change, from the box a message stored, else from one learned as MSG-61 says. Find the box as a
    message's (MSG-29). Where that finds none, as
    where the box's first row is off the screen, and the row below the box shows text, read from the
    row under a row like the one above the box, or from the screen's top, down to the cursor's row,
    while the cursor shows and the row under it is like the one below the box; unless the first row
    read starts like the box's first row, the line begins with `…`. Leave out the box's left text
    and edges, text drawn dim and, unless the cursor shows in the box past its left text, text in
    color. A row the terminal wrapped goes on from the next row's first column, with the spaces
    where it wrapped. Below the first row, leave out spaces and the box's edges up to the column
    where the first row's text starts, and nothing where other text comes first. Where the first
    row read does not start like the box's first row, leave out instead the spaces and the box's
    edges that start each row. Join a row whose
    text, dim text left out, reaches the box's right edge, or the screen's last column where the
    box has none, to the next with nothing between them, and other rows with a space. Count
    characters as Unicode code points. Follow the box while its start shows. Where it shows more
    than 256, keep its first 256 and end the line with `…`, which does not count among them. Once
    its start is off the screen, keep what it showed last with its start, at most those 256, and
    end the line with `…`; start over only where the box shows its start with 256 or fewer, or
    empties. A frame that shows no box leaves what the box showed last as it was.
61. **MSG-61** Until a message stores the box, learn it once from the person's typing. Keep the
    complete frame on the screen as the first key of the person's own in a line goes on, and
    compare later frames with it until one shows the box, the line ends or four seconds pass; an
    Enter that answers a question or a menu ends the comparison. Where the later frame shows the
    cursor, the box is the cursor's row once the two frames show it differently, and a frame that
    shows that row alike teaches nothing; where the cursor is hidden, the box is the only row the
    two frames show differently. Either way the row is below the screen's top row. Its left
    text is what both frames show alike at the row's start, up to where the earlier frame's cursor
    stood if it showed on that row; it holds a character other than a space and no letter or digit,
    as a prompt and the box's edges do. In the earlier frame only edges, faint or colored cells
    follow it, and in the later one text does. A stored box takes the learned one's place.

### Ways to send

| Way | Returns when | Delivery deadline | A failure is reported by | Code |
| --- | --- | --- | --- | --- |
| MCP `send_message` | the message is saved | 29.5 s from the save; later while the draft grows (MSG-55) | a 🔔 notice to the sender | `framework/crates/daemon/src/mcp/message_tools.rs` `send_verified()` |
| `facade send` | the message is saved | 29.5 s from the save; later while the draft grows (MSG-55) | nobody | `framework/crates/facade/src/commands.rs` `send()` |
| `facade send -w` | the delivery settles | `-t` budget (1–300 s, default 30) less 0.75 s; later while the draft grows, past the command's return (MSG-55) | the command's output | `framework/crates/daemon/src/delivery.rs` `terminal_send_window()` |
| `facade send -r` | a linked reply arrives or the budget ends | as `-w`; the reply shares it | the command's output | `framework/crates/daemon/src/delivery.rs` `finish_command_send()` |

### Addresses

| Form | Names | Code |
| --- | --- | --- |
| `a3`, `#a3`, a unique name, `@name` | an agent, looked up in reach across machines | `framework/crates/base/src/protocol/address/selector.rs` `parse_agent_address()` |
| `a3@devbox`, `a3@<8 or 32 hex digits>`, `a3@id:<hex>` | an agent on one machine | `framework/crates/base/src/protocol/address/selector.rs` `parse_machine_selector()` |
| `m42`, `#m42`, `m42@devbox` | a message; a bare number means the reader's machine | `framework/crates/daemon/src/delivery.rs` `reply_reference()` |
| `c44`, `#c44`, `c44@devbox` | the Shell request that sent `m44` there and waits with `-r` | `framework/crates/base/src/protocol/address/selector.rs` `format_command_reply_address()` |
| `facade`, `command_line` | notices and the Shell, as `from` in `read_messages` rows | `framework/crates/daemon/src/mcp/inbox_page.rs` `view()` |

### Delivery outcomes

| Outcome (`reason`) | Meaning | Withdrawn | Failure notice ends with | Code |
| --- | --- | --- | --- | --- |
| typed (`typed_into_input`) | the CLI visibly took the message | no | no notice | `framework/crates/daemon/src/messages/outcome.rs` `Outcome::delivery()` |
| read (`read_by_recipient`) | `read_messages` returned it | no | no notice | `framework/crates/daemon/src/messages/outcome.rs` `read_delivery()` |
| `input_draft` | a draft held the input until the deadline | yes, if nothing was typed | "Facade Framework withdrew the message. You can resend it." | `framework/crates/base/src/model/message.rs` `DeliveryFailure` |
| `input_interaction` | a menu, login or question held the input | yes, if nothing was typed | as above | `framework/crates/daemon/src/agent/typist/mod.rs` `unpasted_reason()` |
| `input_unknown` | the input was never recognized as empty | yes, if nothing was typed | "Facade Framework withdrew the message. Check the recipient's terminal before resending." | `framework/crates/daemon/src/agent/typist/mod.rs` `unpasted_reason()` |
| `timeout` | the box was usable, but paste and Enter did not both fit | yes, if nothing was typed | as above | `framework/crates/daemon/src/messages/settle.rs` `settle_by_deadline()` |
| `submission_unconfirmed` | the paste began, the CLI was not seen taking it | no | "Check the recipient's terminal before resending."; with the whole text and its Enter written, unless the reason says what the input showed after Enter, "Facade Framework could not confirm that the message was submitted. Check the recipient's terminal before resending." | `framework/crates/daemon/src/messages/outcome.rs` `Outcome::UNCONFIRMED` |
| `interaction_after_write` | a menu or question opened after the write | no | as above | `framework/crates/daemon/src/agent/typist/mod.rs` `saw_delivery_interaction()` |
| `ended` | the recipient ended first | no | as above | `framework/crates/daemon/src/delivery.rs` `hand_message_typing()` |
| `unsupported` | the CLI has no rule to read its input by | yes | as above | `framework/crates/daemon/src/agent/typist/mod.rs` `advance_delivery()` |

The notice text comes from `framework/crates/base/src/model/message.rs` `send_failure_text()`; a withdrawn message with
a request ID stays as a hidden receipt with its text cleared (`framework/crates/daemon/src/store/messages.rs`
`hide_withdrawal()`).

A composer that remains unreadable can hold later sends until their deadlines. `facade status AGENT` shows what the
input reader found. An unsubmitted paste stays until it is submitted or cleared by hand (MSG-37).

### Notices

| Notice | Sent to | When | Code |
| --- | --- | --- | --- |
| Failed send | the agent or Guest whose MCP send failed | its send settles as a failure | `framework/crates/daemon/src/delivery.rs` `report_send_failure()` |
| Waiting | the creator (agent or Guest) | the agent waited 30 s for permission, an answer or sign-in | `framework/crates/daemon/src/waits.rs` `deliver_wait_notice()` |
| Error | the creator | the agent was in Error for 30 s | `framework/crates/daemon/src/waits.rs` `notice_text()` |
| Ended | the creator, unless it stopped the agent | the exit is saved | `framework/crates/daemon/src/waits.rs` `creator_end_notice()` |
| Start result | the agent or Guest that started the agent | the first prompt fails | `framework/crates/daemon/src/messages/settle.rs` `result_message()` |

### Per CLI

All twelve rules paste with brackets. The settle time before Enter is `enter_ms` plus `line_ms` per line
(MSG-34, `framework/crates/rules/src/input/paste.rs` `settle_time()`). Reader names are the rule's `input.mechanism`
(`framework/crates/rules/src/lib.rs` `InputRule`).

| CLI | Reader | Enter | Confirms by | Special handling | Limits | Code |
| --- | --- | --- | --- | --- | --- | --- |
| claude | `frame` | 0 ms, retry after 1147 ms | empty frame | The upper border can show history on the left or the session name on the right (MSG-29). The reader probes a plain hint under NO_COLOR. "Not logged in" is a sign-in wait. The queued-messages hint keeps the box usable. Older split pastes are recovered. | — | `framework/rules/claude.json` `upper`, `probe_unstyled_hint`, `framework/crates/rules/tests/input.rs` `claude_screens_read_as_recorded`, `claude_plain_hint_and_same_text_draft_need_the_probe` |
| codex | `prompt` | 0 ms, retry after 2526 ms | empty frame | Enter during a turn though the footer offers "tab to queue"; Windows console typing with Shift+Enter line breaks and one Right press after the text to end its paste burst; 0.174.0's rule lines in place of blank rows and its startup dots read as blank (MSG-53); a message folded into `[Pasted Content N chars]` after its typed start is its own draft when each N counts its part (MSG-34) | what Enter does mid-turn is open | `framework/rules/codex.json` `"wrapped_footer_hint"`, `framework/crates/daemon/src/agent/actor.rs` `codex_submits_once_while_working` |
| agy | `frame` | 0 ms, retry after 290 ms | empty frame | messages wait while the start types `/mcp` to ready its tools | state from reports only; menus name no wait kind | `framework/rules/agy.json` `"ready_tools"`, `framework/tests/tests/mcp.rs` `a_start_prompt_to_antigravity_goes_once_its_tools_are_ready` |
| muse | `frame` | 120 ms, retry after 1782 ms | empty frame | recovery nudge lasts until Muse draws; an answered question settles on a redrawn composer; its suggestions for a command, under the draft in its frame, are no part of the draft (MSG-56); the card that `/usage` prints into the conversation, over a live input box, shows Idle while its bottom border stands over the frame (MSG-48) | plain hint-like text holds delivery; on Windows, Muse 1.4.25 can take Enter as a line break (`framework/crates/daemon/src/agent/muse-1.4.25-win32-delivery.log`); Muse's own problem, not worked around: the delivery fails, and its reason says that the input showed a line break after Enter was pressed (MSG-54) | `framework/rules/muse.json` `"answers_ask"`, `framework/crates/daemon/src/agent/actor.rs` `muse_wait_requests_a_redraw_after_a_post_report_frame_crosses_handover` |
| opencode | `box` | 0 ms, retry after 608 ms | empty frame | shell mode, permission and model dialogs are interactions; the sidebar is ignored; on Windows the paste end must show | menus name no wait kind; a message that it takes and then fails to send counts as delivered (MSG-35, open question 39) | `framework/rules/opencode.json` `"interaction_footer"`, `framework/crates/daemon/src/agent/actor.rs` `opencode_shell_mode_holds_delivery_until_chat_returns` |
| pi | `editor` | 0 ms, retry after 514 ms | empty frame | Joined emoji take two columns. Tool downloads read unknown. Pi's own question editor is an interaction. The question fallback skips the package update notice's closing rule when any of the notice's rows down to its package list is visible, and reads no question from a rule on the screen's first row over Pi's whole footer (MSG-29, MSG-53). | state from reports only | `framework/rules/pi.json` `provisioning`, `question`, `framework/crates/rules/tests/input.rs` `pi_reads_its_draft_after_joined_emoji`, `pi_package_update_notice_keeps_the_input_usable` |
| omp | `editor` (band, composer) | 0 ms, one Enter | empty frame | grey prediction left out of the draft (MSG-56) and probed, also after recovery; on Windows the paste goes as key-down records (MSG-33) | one Enter; reports come from Facade Framework's extension | `framework/crates/rules/src/input/mod.rs` `without_prediction()`, `framework/rules/omp.json` `"key_records_on_windows"`, `framework/crates/daemon/src/agent/actor.rs` `omp_probes_its_prediction_after_daemon_recovery_and_delivers` |
| copilot | `editor` (rail) | no settle time; one Enter | empty frame | reads during work by its working footer; an update notice before the mode in its footer, such as `Update: v1.0.125 · next launch or /restart`, leaves the editor readable (MSG-53); a command's argument hint after the cursor, such as `[print]`, is no part of the draft (MSG-56); the run's MCP entry sets `deferTools: never` so later turns keep `send_message` | one Enter, 0 ms settle | `framework/crates/rules/src/wiring/copilot.rs` `tools()`, `framework/crates/daemon/src/agent/actor.rs` `copilot_submits_from_an_empty_editor_while_working`, `framework/crates/rules/tests/input.rs` `msg_53_copilot_reads_its_empty_editor_under_an_update_notice` |
| grok | `frame` (a side on each row, a scrollbar) | 80 ms, retry after 1000 ms | empty frame | the label at the lower rule's right end, cut with `…` where the box is narrow, still closes the box (MSG-53); `Starting session…` above the box: not ready; the trust question and an MCP tool approval card: permission waits; numbered AskQuestion choices together with their submit hint: a question wait; "Choose a sign-in method": a sign-in wait; the `/model` menu leaves the command in the box as a draft, so messages wait; a paste of 4 lines or more shows as `[Pasted: N lines]`, one over 10,000 bytes as `[Pasted: N KB]`; a scrolled paste is read by its scrollbar (MSG-51); Windows console typing uses Alt+Enter for line breaks and waits for the whole message before its first Enter. Retries an unchanged draft even without a redraw (MSG-36). | at most three Enters | `framework/rules/grok.json` `"lower"`, `"waiting_above"`, `"console"`, `"retry_undrawn"`; `framework/crates/daemon/src/agent/typist/mod.rs` `grok_on_a_windows_console_presses_enter_only_over_the_whole_drawn_message`, `grok_presses_enter_again_over_the_draft_a_swallowed_enter_left`; `framework/crates/rules/tests/input.rs` `grok_model_menu_holds_messages`, `msg_53_grok_reads_its_box_whose_label_is_cut_at_any_width` |
| kiro-cli | `prompt_row` | 0 ms, one Enter | submission hint | while busy the working hint is probed and the message goes in; Tab reveals a collapsed paste; "Initializing" waits; a menu, such as the trust-all-tools warning, holds messages by the footer under its selected `❯` row, also where a narrow terminal wraps that footer (MSG-53); a person's own submission is recorded as last said once the submission hint shows | a collapsed paste left at the deadline blocks later messages | `framework/rules/kiro-cli.json` `"submission_hint"`, `"menus"`, `framework/crates/rules/tests/input.rs` `kiro_can_probe_its_working_composer`, `msg_53_kiro_finds_its_trust_warning_wrapped_in_a_narrow_terminal`, `framework/crates/daemon/src/agent/actor/tests/said_hint.rs` `kiro_says_what_the_person_submitted` |
| qoder | `frame` | 80 ms | submission hint after its own Enter | Takes back a late probe echo. Waits while "Resuming session..." shows. A person's own submission is recorded as last said once the submission hint shows. | one Enter over the same draft | `framework/rules/qoder.json` `"waiting_above"`, `framework/crates/rules/tests/input.rs` `qoder_draws_a_late_probe_space_where_its_input_started`, `framework/crates/daemon/src/agent/actor/tests/said_hint.rs` `qoder_says_what_the_person_submitted` |
| devin | `frame` | 0 ms, one Enter | submission hint | fresh hints are probed after menus and after recovery; a person's own submission is recorded as last said once the submission hint shows | one Enter | `framework/rules/devin.json` `"submission_hint"`, `framework/crates/rules/tests/input.rs` `devin_only_accepts_the_colored_working_hint_for_submission`, `framework/crates/daemon/src/agent/actor/tests/said_hint.rs` `devin_says_what_the_person_submitted` |

Grok Build passed 130 quiet and busy Windows sends at 80 ms after shorter waits swallowed Enter or caused
Facade Framework's draft repair to submit the same message twice.

Qoder CLI 1.1.103 submitted each of four controlled macOS sends once after two Enter writes. The replay delayed
Qoder's paste guard. All twelve sends in the ordinary-load run used one Enter each.

Muse Code uses 120 ms because it passed quiet and busy Windows sweeps at that wait after swallowing Enter
at 80 ms.

### States and delivery

| State | Effect on a message | Code |
| --- | --- | --- |
| Starting | the first prompt waits for readiness; messages queue behind it | `framework/crates/daemon/src/delivery.rs` `send_start_prompt()` |
| Working | none by itself: typed when the box reads empty | `framework/crates/daemon/src/agent/actor.rs` `delivery_can_issue()` |
| Waiting for you (reported) | held until the report is withdrawn and an ordinary frame follows | `framework/crates/daemon/src/agent/input_gate.rs` `InputGate::report()` |
| Waiting for you (menu on screen) | held until a complete ordinary frame replaces the menu | `framework/crates/daemon/src/agent/input_gate.rs` `InputGate::frame()` |
| Just finished, Idle, Error, Unknown | none by themselves: the box reading decides | `framework/crates/daemon/src/agent/actor.rs` `delivery_can_issue()` |
| Ended | refused before saving; a hand-off to an ended run fails as `ended` | `framework/crates/daemon/src/records.rs` `OperationTarget::rejection()` |

### After a restart or takeover

| Recipient at restart | Paste begun | Outcome | Code |
| --- | --- | --- | --- |
| ended | no / yes | `ended`, nothing typed / `ended`, text unknown | `framework/crates/daemon/src/messages/restart.rs` `decide()` |
| running | yes | the typist takes up that paste; an expired one gets no Enter | `framework/crates/daemon/src/recovery.rs` `begun_paste()` |
| running | no | typed with the time left, or `timeout` and withdrawn when none is left | `framework/crates/daemon/src/recovery.rs` `take_up()` |
| Guest or unreadable record | no | waits for a read until its deadline | `framework/crates/daemon/src/messages/restart.rs` `TakeUp` |
| CLI whose state came from reports | — | input gate waits for a fresh frame; narrowed one column for 200 ms (Muse: until it draws) | `framework/crates/daemon/src/agent/input_gate.rs` `recover()` |

### Scenarios

- You are an agent and call `send_message` to `a3@devbox`, which is working. Facade Framework saves the message,
  answers `waiting_in_inbox`, and pastes it as soon as a3's input box reads empty, mid-turn too. a3 sees
  `📨 Message m42 from Ada (a2@devbox)`
  and the text (MSG-1, MSG-11, MSG-38).
- You run `facade send Nova "Check the build"` while a draft of yours sits in Nova's input. Facade Framework saves the
  message, never types over the draft, and withdraws the message 29.5 seconds later. You see
  `Saved m7@laptop in Nova (a3@laptop)'s inbox.` and nothing about the failure (MSG-2, MSG-19, MSG-29).
- You run `facade send -w Nova "Check the build"`. Facade Framework waits for the outcome. You see
  `Delivered m7@laptop to Nova (a3@laptop).` or the reason it failed (MSG-2, MSG-35).
- You run `facade send -r -t 120 a5@laptop "Run the tests and reply"`. The agent sees
  `📨 Message m9 from command line (c9@laptop)`, works, and calls `send_message` with `to` set to
  `c9@laptop`, `reply_to` set to `m9`, and its answer as `text`. You see the reply's text,
  or, after 120 seconds, `Error: No reply to m9@laptop was received within 120 seconds. The message was delivered.` (MSG-13,
  MSG-14).
- You are a Guest: you send, then call `read_messages` with `{"timeout_seconds":30}`. The reply comes back as a row;
  a message to you that you do not read in about 30 seconds is withdrawn, and an agent or Guest that sent it gets
  a notice (MSG-15, MSG-19, MSG-23).
- An agent you started stops at a permission prompt. After 30 seconds you get
  `🔔 Facade (cannot reply) · Nova (a3@devbox), which you started, waits for permission.` once (MSG-24).
- If the reader misses a dialog and cannot locate an input, delivery waits. At the deadline the sending
  agent gets a failure notice and `facade send -w` reports the failure for a Shell send (MSG-23). A dialog
  that looks like a usable input can still take text. A false match can show Waiting for you and
  delay startup. At the deadline the sender may hear that a menu held up the message or that a
  question appeared after the paste.
- The recipient's CLI opens a model menu while your message waits. Facade Framework holds the message; if the menu
  is still open at the deadline you get a notice that a menu, login or question held the input and that you can
  resend (MSG-23, MSG-30).
- You upgrade Facade Framework while a message is being pasted. The old daemon settles that paste; the new daemon
  types the messages still waiting; agents whose CLIs report their state briefly see a one-column resize (MSG-42,
  MSG-43).
- An agent on another machine answers you after five minutes over a connection only your machine can open. The
  session is still open and the reply arrives; after more than ten idle minutes the reply fails at the replier unless
  a route back is saved (MSG-47).
- You attach and type while a message is being pasted. Your keys go first; if you edit the pasted text, Facade
  Framework presses no Enter and the sender learns the outcome is unconfirmed (MSG-39).

### Why it works this way

- `send_message` returns at the inbox: a managed agent receives replies as input only after its turn ends, so a
  send that waited would hold the turn that must end (`framework/crates/base/src/texts/instructions.rs` `MANAGED`;
  record FW-25 in `docs/framework/changes/0.0.1.md`).
- A draft is never typed over: it may be the person's work, and Enter would submit both
  (`framework/crates/base/src/model/message.rs` `DeliveryFailure`).
- Only the screen proves delivery: CLIs drop, queue or swallow an Enter, so the typist waits for an empty frame or the
  CLI's own hint (`framework/crates/daemon/src/agent/typist/mod.rs` `confirmed_submission()`). A message is delivered
  once it is in the CLI's conversation or in the CLI's own queue of follow-up inputs: the CLI then gives it to its model
  by itself, and when that happens is up to the CLI (record FW-272 in `docs/framework/changes/0.0.5.md`).
- The trailing space keeps a pasted message from leaving a completion menu open
  (`framework/crates/daemon/src/agent/typist/mod.rs` `needs_paste_space()`).
- Where Enter waits for the end of the paste on Windows, the typist leaves out the whitespace that ends a message
  where it holds a line break: typed last, the line break leaves the caret on an empty row under the text, which the
  reading counts only where a line feed drew it, and the Windows console host draws it by moving the cursor. The end
  of the paste would never show, so no Enter would go (`framework/crates/daemon/src/agent/typist/mod.rs`
  `without_final_breaks()`; record FW-312 in `docs/framework/changes/0.0.5.md`).
- The probe exists because a plain hint and a draft with the same text look alike, for example under NO_COLOR
  (`framework/crates/rules/tests/input.rs` `claude_plain_hint_and_same_text_draft_need_the_probe`).
- Facts go to the store first so that a restart finds at most one begun paste per agent and types nothing twice
  (`framework/crates/daemon/src/messages/mod.rs` module doc).
- An untyped message is withdrawn at its deadline so that it cannot surprise the recipient later and the sender can
  resend safely (`framework/crates/daemon/src/messages/outcome.rs` `Outcome::withdraws()`).
- Notices stay because they report facts about other agents that must remain readable
  (`framework/crates/daemon/src/store/messages.rs` `UNSUBMITTED_NOTICE`).
- The redraw nudge exists because a CLI that prints only changed cells shows nothing new after recovery unless its
  size changes (`framework/crates/daemon/src/agent/actor.rs` `begin()`; record FW-101 in
  `docs/framework/changes/0.0.2.md`).
- Sessions stay open 10 minutes so a reply can come back over a connection only one machine can open
  (`framework/crates/daemon/src/network/activity.rs` `IDLE_DELAY`).

### Not done

- Facade Framework never presses a CLI's queue key (Tab, Ctrl+S); it always presses Enter
  (`framework/crates/daemon/src/agent/typist/mod.rs` `send_submission()`).
- It never types a message into a menu or a native question; `type_text` and `press_keys` exist for that
  (`framework/crates/base/src/texts/tools.json` `"type_text"`).
- It does not retry a failed delivery or deliver a withdrawn message later; the sender decides
  (`framework/crates/base/src/model/message.rs` `send_failure_text()`).
- It pastes no batch of several messages; only recovery rebuilds a batch an older daemon began
  (`framework/crates/daemon/src/agent/typist/mod.rs` `joined()`).
- A managed agent cannot wait in `read_messages` (MSG-17), and a plain Shell send is not told of a failure (MSG-2).
- It holds no route open for ordinary replies or notices; only `-r` holds one (MSG-46, MSG-47).
- A send never installs or upgrades Facade Framework on another machine
  (`framework/crates/daemon/src/machine_service.rs` `ensure_machine_route()`).

## Reference

### Rules

In MSG-36, a redraw of the whole owned literal draft after the first Enter counts as unchanged when its only
change is one new trailing blank row with a real caret at its start. A framed input proves the redraw when its
CLI prints every glyph of the frame again. A prompt input, whose CLI prints only the cells that change, proves
it when its CLI prints a glyph of each row of text again as the input moves up a row.

| ID | Rule (EARS, RFC 2119) | Implementation | Test | Status |
| --- | --- | --- | --- | --- |
| MSG-1 | WHEN an agent or Guest calls `send_message`, THE daemon MUST save the message in the recipient's inbox and return its address with `waiting_in_inbox` without waiting for delivery. | `framework/crates/daemon/src/mcp/message_tools.rs` `send_verified()`, `framework/crates/daemon/src/delivery.rs` `send_to_agent()` | `framework/tests/tests/mcp.rs` `mcp_sends_acknowledge_the_inbox_and_reject_removed_arguments` | implemented |
| MSG-2 | WHEN `facade send` runs, THE Shell MUST wait for the save (no flag), the settlement (`-w`) or one linked reply (`-r`), and MUST print the receipt, the delivery receipt or the reply text. | `framework/crates/facade/src/commands.rs` `send()` | `framework/tests/tests/messages.rs` `shell_send_saves_behind_a_draft_and_waits_for_delivery_when_requested` | implemented |
| MSG-3 | IF message text is blank, over 8,000 characters or 540 lines, or holds a control character other than tab or a line break, THEN THE daemon, THE MCP tool and THE Shell MUST refuse it before it is kept. | `framework/crates/base/src/model/message.rs` `check_message_text()` | `framework/tests/tests/messages.rs` `a_message_too_long_for_any_cli_is_refused_before_it_is_kept` | implemented |
| MSG-4 | WHEN a send carries a request ID its sender used for the same target within the hour, THE daemon MUST answer with the earlier message and MUST NOT keep another. | `framework/crates/daemon/src/messages/mod.rs` `Deliveries::keep()` | `framework/tests/tests/reliability.rs` `a_send_repeated_by_its_request_id_answers_its_message_and_types_it_once`; `framework/crates/daemon/src/messages/tests.rs` `a_repeated_request_gets_the_same_result_and_what_facade_saw` | implemented |
| MSG-5 | WHILE sends arrive on one relay connection, THE daemon MUST admit them and hand them to each typist in line order. | `framework/crates/daemon/src/delivery/order.rs` `SendOrder` | `framework/tests/tests/upgrade.rs` `relay_replays_sends_in_order` | implemented |
| MSG-6 | WHILE the caller's YOLO is off, THE daemon MUST refuse a send to an agent outside the caller's creation tree. | `framework/crates/daemon/src/records.rs` `Reach::reaches()`, `framework/crates/daemon/src/service.rs` `local_target()` | `framework/tests/tests/yolo.rs` `an_agent_whose_run_has_yolo_off_reaches_only_its_creation_tree` | implemented |
| MSG-7 | IF the recipient has ended or its stop was accepted, THEN THE daemon MUST refuse the send with reason `ended` before saving it. | `framework/crates/daemon/src/records.rs` `OperationTarget::rejection()`; `framework/crates/daemon/src/delivery.rs` | `framework/tests/tests/messages.rs` `a_message_is_typed_into_its_recipient_s_input_under_a_header_naming_its_sender` | implemented |
| MSG-8 | IF the sender is a custom program, THEN THE daemon MUST refuse its send; IF the recipient is one, THEN THE daemon MUST refuse an MCP send and MUST save a Shell send and fail it as `unsupported`. | `framework/crates/daemon/src/delivery.rs` `check_message_sender()`, `framework/crates/daemon/src/records.rs` `lookup_matches()` | `framework/tests/tests/messages.rs` `messages_and_what_became_of_them_outlive_their_daemon` | implemented |
| MSG-9 | WHEN a message is saved, THE recipient's daemon MUST number it from its own counter, MUST NOT reuse a number, and MUST delete the message after 30 days. | `framework/crates/daemon/src/store/messages.rs` `take_number()`, `framework/crates/daemon/src/messages/inbox.rs` `expire()` | `framework/crates/daemon/src/messages/tests.rs` `messages_older_than_30_days_are_deleted_and_numbers_go_on` | implemented |
| MSG-10 | THE daemon MUST record a message before it is typed, a paste before it is written and a read before it is answered. | `framework/crates/daemon/src/messages/mod.rs` `post_with_route()`, `framework/crates/daemon/src/store/messages.rs` `begin_paste()` | `framework/crates/daemon/src/messages/tests.rs` `every_change_is_in_the_store_when_its_call_returns` | implemented |
| MSG-11 | WHEN the typist starts a paste, THE daemon MUST use the fixed 0.0.2 heading. A message starts with `📨 Message mN from <sender>` and includes its `· in reply to` reference when present, followed on the next line by the text. A notice starts with `🔔 Facade (cannot reply) ·`. WHEN recovering a begun paste, THE daemon MUST match the heading recorded for that paste. | `framework/crates/daemon/src/delivery.rs` `message_text()` and `render_message_text()`, `framework/crates/daemon/src/recovery.rs` `begun_paste()` | `framework/tests/tests/messages.rs` `a_message_is_typed_into_its_recipient_s_input_under_a_header_naming_its_sender`, `shell_receives_only_the_first_linked_reply_from_the_managed_recipient`, `a_draft_with_the_0_0_3_header_is_submitted_after_a_restart` | implemented |
| MSG-12 | WHEN an agent-to-agent send names `reply_to`, THE daemon MUST require it in the sender's inbox and from the addressed agent, and MUST refuse a plain Shell message or a notice. WHEN the original waits for a Shell reply, MSG-13 applies. | `framework/crates/daemon/src/delivery.rs` `original_reply()` | `framework/tests/tests/messages.rs` `a_message_is_typed_into_its_recipient_s_input_under_a_header_naming_its_sender` | implemented |
| MSG-13 | WHEN an agent sends to a command-reply address, THE daemon MUST accept it only from the original recipient with the original as `reply_to`, MUST hand the first reply to the waiting command and MUST NOT type it. | `framework/crates/daemon/src/delivery.rs` `send_command_reply()`, `framework/crates/daemon/src/command_replies.rs` `accept()` | `framework/tests/tests/messages.rs` `shell_receives_only_the_first_linked_reply_from_the_managed_recipient` | implemented |
| MSG-14 | WHILE a `facade send -r` waits, THE daemon MUST end the reply wait at the delivery deadline's instant. | `framework/crates/daemon/src/delivery.rs` `finish_command_send()` | `framework/tests/tests/messages.rs` `a_guest_can_answer_shell_and_a_late_reply_exceeds_the_same_delivery_and_reply_budget` | implemented |
| MSG-15 | WHERE the recipient is a Guest, THE daemon MUST NOT type the message and MUST keep it until a read takes it or its deadline passes. | `framework/crates/daemon/src/delivery.rs` `send_to_agent()` | `framework/tests/tests/guests.rs` `a_guest_waits_for_the_reply_to_its_message` | implemented |
| MSG-16 | WHEN `read_messages` returns unread messages whose paste has not begun, THE daemon MUST mark them `read_by_recipient`, and THE typist MUST NOT type them. | `framework/crates/daemon/src/messages/inbox.rs` `deliver_read()` | `framework/tests/tests/messages.rs` `a_read_delivers_a_waiting_message_so_it_is_never_typed` | implemented |
| MSG-17 | IF a managed agent whose CLI has a rule calls `read_messages` with `timeout_seconds` above 0, THEN THE daemon MUST refuse it as `unsupported` without reading the inbox. | `framework/crates/daemon/src/mcp/verified_tools.rs` `read()` | `framework/crates/daemon/src/mcp/lines.rs` `a_timed_read_is_refused_only_with_terminal_message_delivery` | implemented |
| MSG-18 | THE daemon MUST set the delivery deadline 29.5 s after the save for an Inbox send, and to the remaining budget, at most 300 s, less three 250 ms graces for a Shell `-w` or `-r` send, and MUST move it only as MSG-55 says. | `framework/crates/daemon/src/delivery.rs` `terminal_send_window()`, `framework/crates/daemon/src/messages/outcome.rs` `Due::now()` | `framework/crates/daemon/src/messages/tests.rs` `a_delivery_s_deadline_is_what_is_left_of_its_send_at_most_29_5_seconds` | implemented |
| MSG-19 | IF the paste has not begun one 250 ms grace after the deadline, THEN THE daemon MUST fail the message as `timeout` with nothing typed and withdraw it. | `framework/crates/daemon/src/messages/settle.rs` `settle_by_deadline()`, `framework/crates/daemon/src/messages/outcome.rs` `Outcome::withdraws()` | `framework/crates/daemon/src/messages/tests.rs` `a_message_nobody_settled_by_its_deadline_fails_as_timeout` | implemented |
| MSG-20 | IF the paste began and no outcome arrives by the deadline, as MSG-55 moved it, THEN THE daemon MUST fail the message as `submission_unconfirmed` after two 250 ms graces. | `framework/crates/daemon/src/messages/settle.rs` `settle_by_deadline()` | `framework/crates/daemon/src/messages/tests.rs` `a_send_whose_typist_never_answers_settles_after_the_deadline_and_two_graces`, `msg_55_a_send_waits_for_the_deadline_its_typist_moved` | implemented |
| MSG-21 | WHEN a send's call is cancelled before its paste begins, THE daemon MUST withdraw the message and keep nothing of it; IF the paste began, THEN THE daemon MUST continue the delivery. | `framework/crates/daemon/src/messages/mod.rs` `Messages::withdraw()` | `framework/tests/tests/reliability.rs` `a_cancelled_send_whose_paste_has_not_begun_is_withdrawn_and_kept_nowhere` | implemented |
| MSG-22 | THE daemon MUST NOT withdraw a notice, and MUST keep an unsubmitted notice readable by `read_messages`. | `framework/crates/daemon/src/messages/settle.rs` `settle_open()`, `framework/crates/daemon/src/store/messages.rs` `UNSUBMITTED_NOTICE` | `framework/tests/tests/notices.rs` `a_notice_that_expires_before_its_paste_can_still_be_read_once` | implemented |
| MSG-23 | WHEN an Inbox send by an agent or Guest settles as a failure, THE daemon MUST send the sender a failed-send notice. | `framework/crates/daemon/src/delivery.rs` `report_send_failure()` | `framework/tests/tests/notices.rs` `an_inbox_send_failure_reaches_the_managed_senders_inbox` | implemented |
| MSG-24 | WHILE an agent started by an agent or Guest stays Waiting for you with a known kind, or with any kind while its start prompt is still to be typed, or in Error, for 30 s, THE daemon MUST send the creator one notice per incident. | `framework/crates/daemon/src/waits.rs` `Trouble::observe()`, `framework/crates/daemon/src/agent/actor.rs` `record_state()` | `framework/tests/tests/states.rs` `a_child_waiting_for_30_seconds_is_reported_once_with_actions`, `framework/tests/tests/notices.rs` `a_child_at_a_menu_of_no_kind_before_its_first_prompt_is_reported_once_and_keeps_the_prompt` | implemented |
| MSG-25 | WHEN an agent started by an agent or Guest ends and its exit is saved, THE daemon MUST send the creator an Ended notice unless the creator stopped it. | `framework/crates/daemon/src/operations.rs` `settle_exit()`, `framework/crates/daemon/src/waits.rs` `creator_end_notice()` | `framework/tests/tests/notices.rs` `a_creator_stop_is_silent_and_another_agents_stop_reports_the_end_once` | implemented |
| MSG-26 | WHEN a start prompt from an agent or Guest fails, THE daemon MUST write a start result for the starter in the same transaction. | `framework/crates/daemon/src/messages/settle.rs` `result_message()` | `framework/tests/tests/prompts.rs` `a_prompt_whose_agent_ends_first_gets_a_result_saying_so` | implemented |
| MSG-27 | IF a notice for another machine cannot be routed, THEN THE daemon MUST log it and MUST NOT retry or keep it. | `framework/crates/daemon/src/waits.rs` `routed_call()`, `framework/crates/daemon/src/waits.rs` `log_notice_error()` | `framework/tests/tests/machines.rs` `a_one_way_notice_without_a_connection_is_dropped_and_logged_once` | implemented |
| MSG-28 | THE typist MUST paste one message per paste, the start prompt before any message and messages in number order. | `framework/crates/daemon/src/agent/typist/mod.rs` `advance_delivery()` | `framework/crates/daemon/src/agent/typist/mod.rs` `messages_go_in_the_order_they_were_sent` | implemented |
| MSG-29 | THE typist MUST begin a paste only while the input reads `Usable` and writes are allowed, and MUST NOT type over a draft that is not the message's own. | `framework/crates/daemon/src/agent/typist/mod.rs` `advance_delivery()` | `framework/tests/tests/messages.rs` `a_message_waits_while_a_draft_holds_the_input_and_never_types_over_it` | implemented |
| MSG-30 | WHILE a menu identified by the CLI rule's menus or keyboard instructions replaces the input, or after a native `blocked` report until it is withdrawn and an ordinary frame follows, THE daemon MUST hold delivery. | `framework/crates/daemon/src/agent/input_gate.rs` `InputGate::frame()`, `framework/crates/daemon/src/agent/input_gate.rs` `InputGate::report()` | `framework/crates/daemon/src/agent/input_gate.rs` `withdrawal_needs_an_ordinary_frame_in_that_order` | implemented |
| MSG-31 | WHEN the input reading is unsure and its row is unprobed, THE typist SHOULD type a space, read, and type a Backspace, and MUST keep the verdict for that row until an external input edit or new run. A synchronized update that the CLI closes after the key MAY establish its effect with one reading of the same input. The typist MUST discard a hint verdict if a complete reading after Space contradicts it. WHEN a complete reading after Backspace draws the same input on another row, THE typist MUST take it as that input. | `framework/crates/daemon/src/agent/typist/mod.rs` `begin_probe()`, `await_paste()`, `framework/crates/daemon/src/agent/typist/probe.rs` `Probe::next`, `recheck_erase()`, `framework/crates/rules/src/input/probe.rs` `verdict_of()` | `framework/crates/rules/tests/input.rs` `claude_plain_hint_and_same_text_draft_need_the_probe`, `framework/crates/daemon/src/agent/typist/probe.rs` `omp_prediction_probe_uses_recorded_synchronized_echoes_at_the_deadline`, `framework/crates/daemon/src/agent/actor.rs` `omp_erase_recheck_keeps_the_draft_revealed_behind_space`, `omp_erase_recheck_retains_draft_evidence_between_frames`, `omp_prediction_after_an_empty_frame_allows_a_probe_before_the_reserved_paste`, `framework/crates/daemon/src/agent/actor/tests/kiro_windows_probe.rs` `kiro_probe_takes_back_its_space_when_a_cursor_move_waits_after_the_echo`, `framework/crates/daemon/src/agent/actor/tests/devin_moved_probe.rs` `devin_probe_follows_its_hint_to_another_row_after_the_backspace` | implemented |
| MSG-32 | IF a probe's space shows after its 2 s echo budget where the input started, THEN THE typist MUST take it back before delivery. IF no other key went in and a complete redraw after a late Backspace passes the same-input checks, THEN THE typist MAY keep the verdict. Ordinary output MUST pass two matching readings. | `framework/crates/daemon/src/agent/typist/probe.rs` `echoed_late()`, `late_restoration()` | `framework/crates/daemon/src/agent/typist/mod.rs` `a_probe_takes_back_a_space_that_shows_after_its_deadline_and_delivers`, `framework/crates/daemon/src/agent/actor.rs` `omp_late_backspace_accepts_an_ordinary_empty_redraw`, `omp_late_backspace_accepts_an_ordinary_redraw_after_withdrawal`, `omp_late_backspace_keeps_a_frame_that_timed_out_while_active` | implemented |
| MSG-33 | THE typist MUST write the message as one bracketed paste with `\r` line breaks (console key records WHERE a Windows console rule applies), adding one space after an ordinary message that ends in a non-whitespace character. WHERE Enter waits for the end of the paste on Windows (a console rule applies, or the rule sets `paste.check_paste_end_on_windows`) and the whitespace that ends the message holds a line break, THE typist MUST leave that whitespace out before it adds the space. WHERE the console rule sets `burst_end_key`, THE typist MUST press that key once after the text. WHERE a Windows rule sets `paste.key_records_on_windows`, THE typist MUST write the whole paste as key-down records. | `framework/crates/daemon/src/agent/typist/mod.rs` `write_delivery_paste()`, `framework/crates/daemon/src/agent/typist/mod.rs` `needs_paste_space()`, `framework/crates/daemon/src/agent/typist/mod.rs` `without_final_breaks()`, `framework/crates/daemon/src/agent/typist/mod.rs` `write_paste()`, `framework/crates/rules/src/lib.rs` `key_records_typing_on()` | `framework/crates/daemon/src/agent/typist/mod.rs` `native_delivery_frames_each_first_and_regular_multiline_paste`, `the_burst_end_key_follows_the_text_as_one_press`, `msg_33_omp_gets_its_message_as_key_records_on_windows`, `msg_33_on_windows_only_omp_pastes_key_records`, `msg_33_a_message_goes_without_its_final_line_breaks_where_the_paste_end_must_show`, `msg_33_grok_on_a_windows_console_submits_a_message_that_ends_in_line_breaks`, `msg_33_opencode_on_windows_submits_two_lines_that_end_in_line_breaks_in_a_synthesized_box`, `msg_33_opencode_on_windows_submits_its_recorded_placeholder_of_lines_that_end_in_a_break`, `framework/crates/daemon/src/agent/actor.rs` `msg_33_a_message_that_ends_in_line_breaks_is_submitted_on_windows` | implemented |
| MSG-34 | WHEN the message's own draft has shown unchanged for `enter_ms` plus `line_ms` per line and passes MSG-39, THE typist MUST press Enter. WHERE the rule's input sets `wrap_margin`, THE typist MUST also take as the end of the paste a caret on the blank row under a draft that shows the message to its end, as typed text or with placeholders that count out the characters of the rest of it, with no rows hidden below, only where the spaces that end the message take at least the room left on the last row and the caret is no further along the blank row than they went past it. WHERE the paste rule sets `amid_text`, THE typist MUST take as the message's own draft its text with parts shown as placeholders whose numbers count exactly those parts' characters, in order, and MUST NOT take one whose numbers or shown text differ; THE typist MUST NOT require the one U+FE0F right after a placeholder's counted characters to show. WHERE the typist waits for the end of its paste to be drawn, THE typist MUST NOT require paint or a line feed of a blank row of the draft that has text under it. WHERE rows of such a draft are hidden above and none below, THE typist MUST take it as the message's end only where the shown text and placeholders, read backwards, are the text up to its end and up to no earlier point of it. WHILE Facade Framework runs on Windows, WHERE that draft shows N blank rows above a placeholder and an earlier point would draw the same without them, THE typist MUST count neither the end nor an earlier point unless at least N+1 line breaks stand before the part that placeholder holds. WHERE a full editor keeps its cursor on a last character that ends in the screen's last column, THE typist MUST take the shown rows through that character as the message's end only where no earlier part of the message ends the same way. | `framework/crates/daemon/src/agent/typist/mod.rs` `check_draft()`, `framework/crates/rules/src/input/paste.rs` `settle_time()`, `draws_amid_text()`, `shows_folded_end()`, `is_only_paste_end()`, `framework/crates/rules/src/input/mod.rs` `shows_literal_paste()`, `shows_counted_placeholder()`, `shows_full_row_end()`; `framework/rules/codex.json`, `framework/rules/grok.json` `wrap_margin` | `framework/crates/daemon/src/agent/typist/mod.rs` `a_message_gets_its_enter_once_its_draft_showed_for_the_settle_time`, `framework/crates/rules/src/input/paste.rs` `a_placeholder_among_typed_text_stands_for_the_run_it_counts`, `framework/crates/rules/tests/input.rs` `codex_on_windows_folds_a_message_typed_key_by_key_after_its_first_character`, `msg_34_codex_finds_the_end_of_a_scrolled_paste_whose_end_it_folded`, `msg_34_omp_shows_the_end_of_a_full_editor_whose_last_row_fills_the_width`, `msg_34_omp_shows_the_end_of_a_full_editor_that_ends_in_a_wide_character`, `msg_34_a_scrolled_box_ends_a_paste_only_where_all_it_shows_ends_the_message`, `msg_34_a_console_redraw_can_skip_unchanged_cells_of_a_printed_row`, `msg_34_a_blank_row_the_console_never_redraws_does_not_hide_the_paste_end`, `msg_34_a_recorded_paste_with_blank_lines_shows_its_end`, `term_45_codex_s_recorded_pastes_with_emoji_show_their_ends`, `msg_34_a_recorded_paste_folded_under_a_blank_line_shows_its_end`, `framework/crates/rules/src/input/paste.rs` `msg_34_a_blank_row_above_a_placeholder_tells_the_end_from_an_earlier_point`, `framework/crates/rules/tests/input.rs` `framework/crates/daemon/src/agent/typist/mod.rs` `msg_34_codex_on_windows_submits_its_recorded_pastes`, `framework/crates/rules/tests/input.rs` `msg_34_a_literal_paste_can_show_rows_its_cli_wrapped`, `framework/crates/daemon/src/agent/actor.rs` `msg_34_codex_console_gets_its_enter_after_its_placeholder_counts_the_final_space`, `msg_34_codex_console_gets_its_enter_over_its_placeholder_without_paint`, `framework/crates/daemon/src/agent/actor/tests/codex_m307.rs` `msg_34_codex_m307_gets_its_enter_over_letters_conpty_left_unprinted`, `framework/crates/daemon/src/agent/actor/tests/codex_w264_a1.rs` `msg_34_codex_gets_its_enter_over_a_wrapped_draft_without_paint`, `msg_34_codex_gets_its_enter_over_a_chinese_draft_wrapped_between_two_characters`, `msg_34_codex_gets_no_enter_over_a_literal_draft_after_a_person_s_keys`, `msg_34_codex_gets_no_enter_over_a_draft_a_person_edited`, `framework/crates/daemon/src/agent/actor.rs` `msg_34_a_message_that_fills_its_last_row_is_submitted_on_windows`, `framework/crates/rules/tests/input.rs` `codex_s_caret_under_a_full_row_ends_the_paste_that_filled_it`, `grok_s_caret_under_a_full_row_ends_the_paste_that_filled_it`, `msg_34_grok_s_kilobytes_under_the_caret_do_not_end_a_paste`, `msg_34_codex_ends_a_paste_whose_last_placeholder_fills_its_row`, `msg_34_codex_s_recorded_pastes_with_a_split_selector_show_their_ends`, `framework/crates/rules/src/input/paste.rs` `msg_34_a_selector_a_fold_split_from_its_emoji_need_not_show`, `msg_34_a_selector_split_off_at_the_very_end_still_ends_the_paste` | implemented |
| MSG-35 | THE daemon MUST settle a message as typed only on a complete empty frame after the write and before any edit, the rule's `submission_hint` after its own Enter, or the person's Enter over the whole paste. | `framework/crates/daemon/src/agent/typist/mod.rs` `confirmed_submission()` | `framework/tests/tests/messages.rs` `a_send_fails_when_its_cli_keeps_the_draft_after_enter`; `framework/crates/daemon/src/agent/typist/mod.rs` `an_unproved_blank_row_after_enter_fails_the_delivery_and_never_delivers_it`; [Codex actor replay](../../../framework/crates/daemon/src/agent/actor.rs) `codex_on_windows_line_break_is_never_recorded_as_delivered` | implemented |
| MSG-36 | WHERE the rule sets `retry_submit_ms`, IF the typist can still write to its unchanged, unedited draft that long after an Enter, THEN THE typist MUST press Enter again, at most three Enters per live delivery. WHERE that rule also sets `retry_undrawn` and MSG-39 permits the existing frame, the same draft can qualify without a redraw. Qoder presses Enter once over an unchanged draft. | `framework/crates/daemon/src/agent/typist/mod.rs` `check_submitted()` | `framework/tests/tests/messages.rs` `a_send_repeats_enter_when_its_cli_keeps_the_same_draft`; `framework/crates/daemon/src/agent/typist/mod.rs` `grok_presses_enter_again_over_the_draft_a_swallowed_enter_left`, `grok_never_retries_or_clears_a_draft_the_person_changed`, `qoder_msg_36_submits_once_and_msg_37_leaves_the_draft`, `a_rule_without_a_retry_time_presses_enter_once_and_says_the_draft_stayed`, `an_unproved_blank_row_after_enter_fails_the_delivery_and_never_delivers_it`; [Muse and Codex actor replays](../../../framework/crates/daemon/src/agent/actor.rs) `muse_retries_once_and_leaves_both_added_blank_rows`, `codex_on_windows_line_break_is_never_recorded_as_delivered` | implemented |
| MSG-37 | WHEN the deadline passes, THE typist MUST report the delivery and MUST NOT erase what it typed. WHILE what it typed may still be in the input, THE typist MUST NOT paste another message. | `framework/crates/daemon/src/agent/typist/mod.rs` `check_draft()`, `check_submitted()`, `keep_input()` | `framework/crates/daemon/src/agent/typist/mod.rs` `a_failed_delivery_keeps_the_input_until_its_text_left`, `codex_leaves_an_expired_combining_draft_and_the_next_message_waits`, `a_deadline_in_the_middle_of_a_frame_leaves_the_text_in_the_input`, `a_composer_with_text_does_not_release_a_failed_delivery`, `an_empty_composer_releases_a_failed_delivery_for_the_next_message`; [Muse and Codex actor replays](../../../framework/crates/daemon/src/agent/actor.rs) `muse_retries_once_and_leaves_both_added_blank_rows`, `codex_on_windows_line_break_is_never_recorded_as_delivered` | implemented |
| MSG-38 | WHILE the agent is Working, THE daemon MUST decide delivery from the input reading alone. | `framework/crates/daemon/src/agent/actor.rs` `delivery_can_issue()` | `framework/tests/tests/notices.rs` `codex_uses_enter_for_delivery_while_working` | implemented |
| MSG-39 | WHILE an earlier Attach or structured edit lacks a complete redraw after its write, THE daemon MUST NOT begin delivery. WHEN a complete frame shows the input empty and 2.5 seconds have passed since keys that leave no text reached the terminal, or since a key that can bring earlier text back reached the terminal while a complete frame showed the input empty and the input has read empty since, or since the complete frames drawn after keys a menu could take, or after text written while a complete frame could not read the input, began to show the input empty, THE daemon MUST stop waiting for those keys' redraw and MUST treat each message then waiting, and when the keys wrote text or could bring earlier text back each message that comes within the next 2.5 seconds, as a delivery that overlaps their edit; other text, including text written while a frame was still being drawn, and a clear to the line start that may leave text unshown MUST still wait for it. WHEN a delivery overlaps an edit, THE actor MUST check a complete, unobstructed frame drawn after the last composer or delivery byte before an automatic Enter or retry. THE draft MUST show the original text or exactly one placeholder for the paste with no other visible text. THE actor MUST match any exact size against the paste and MUST accept a placeholder with no exact size only while the paste is the last composer write. WHEN the actor checks the first automatic Enter for a paste that the current daemon began and the paste is still the last composer write, THE actor MAY compare the whole visible text of the draft with the paste after normalizing both to NFC and removing all whitespace from both. The results MUST be identical. IF the draft is unconfirmed, THEN THE typist MUST leave it in the composer. | `framework/crates/daemon/src/agent/actor.rs` `delivery_waits_for_person()`, `write_external_input()`, `end_unshown_composer_edit()`, `can_issue_original_draft()`, `framework/crates/daemon/src/agent/typist/mod.rs` `permits_submission()` | `framework/crates/daemon/src/agent/actor.rs` `keys_a_prompt_of_the_cli_took_stop_holding_delivery_once_the_input_stays_empty`, `keys_that_change_nothing_stop_holding_delivery_after_the_slowest_draw`, `an_escape_muse_ignored_stops_holding_delivery_after_the_slowest_draw`, `keys_a_menu_took_stop_holding_delivery_once_the_input_stays_empty`, `a_key_a_menu_shows_ends_its_edit_with_the_menu_s_frame`, `an_enter_that_answers_a_menu_ends_its_edit_with_the_empty_input`, `text_typed_after_a_menu_closed_ends_the_edit_with_its_draft`, `text_typed_into_a_readable_input_holds_delivery_until_its_draft_shows`, `text_typed_while_the_input_could_not_be_read_ends_its_edit_when_it_shows`, `text_shown_after_the_input_stayed_empty_is_never_submitted_or_erased`, `recall_keys_on_an_empty_input_stop_holding_delivery_once_it_stays_empty`, `text_a_recall_key_brings_back_ends_its_edit_as_a_draft`, `text_a_recall_key_brings_back_late_is_never_submitted_or_erased`, `an_unshown_raw_draft_before_paste_stays_separate`, `an_unshown_typed_draft_before_paste_stays_separate`, `an_unshown_raw_draft_after_paste_stays_separate`, `an_unshown_typed_draft_after_paste_stays_separate`, `a_guarded_paste_leaves_mixed_text_without_enter_or_cleanup`, `a_guarded_submit_rechecks_output_after_the_first_prefix`, `a_guarded_retry_requires_the_whole_draft_after_the_first_enter`, `an_unmeasured_marker_requires_no_person_input_after_the_paste`, `focus_and_cpr_keep_an_unmeasured_marker_eligible` | implemented |
| MSG-40 | WHERE the rule sets `tab_to_expand` and bracketed paste is live, WHEN the paste collapses, THE typist MUST press Tab once and MUST press Enter only over the whole revealed draft. | `framework/crates/daemon/src/agent/typist/mod.rs` `check_draft()` | `framework/crates/daemon/src/agent/typist/mod.rs` `kiro_reveals_a_fully_written_paste_once_then_requires_the_whole_draft` | implemented |
| MSG-41 | WHEN the daemon starts, THE daemon MUST settle, type, finish or keep waiting each pending message by its recipient and remaining time, and MUST NOT lengthen its deadline. | `framework/crates/daemon/src/messages/restart.rs` `decide()`, `framework/crates/daemon/src/recovery.rs` `take_up()` | `framework/crates/daemon/src/messages/tests.rs` `a_pending_message_is_taken_up_by_what_is_left_of_its_deadline_and_where_its_recipient_is` | implemented |
| MSG-42 | WHEN a newer daemon takes over, THE daemon MUST settle a begun paste first, MUST NOT begin another, and MUST leave queued messages to the next daemon. | `framework/crates/daemon/src/lifecycle/takeover.rs` `hand_over()`, `framework/crates/daemon/src/agent/typist/mod.rs` `hold_pastes()` | `framework/tests/tests/upgrade.rs` `a_message_waiting_as_the_daemon_before_drains_is_typed_by_the_next_daemon_alone` | implemented |
| MSG-43 | WHEN a run whose state came from OSC 7501 reports is recovered, THE daemon MUST hold delivery until a fresh ordinary frame (Muse: a redrawn composer) and SHOULD narrow the terminal one column until the CLI draws, for at most 200 ms except for Muse. | `framework/crates/daemon/src/agent/input_gate.rs` `recover()`, `framework/crates/daemon/src/agent/actor.rs` `begin()` | `framework/tests/tests/recovery.rs` `the_redraw_nudge_shows_the_cli_a_narrower_terminal_and_then_its_own` | implemented |
| MSG-44 | WHEN the recipient is on another machine, THE sender's daemon MUST open the route without installing or upgrading and forward one `agent.send` naming the exact recipient, and THE recipient's daemon MUST save it in its own store. | `framework/crates/daemon/src/delivery.rs` `admit_send()`, `framework/crates/daemon/src/machine_service.rs` `ensure_machine_route()` | `framework/tests/tests/machines.rs` `two_machines_start_message_attach_and_stop_the_same_agent` | implemented |
| MSG-45 | IF a forward with a request ID ends with an unknown outcome, THEN THE sender's daemon MUST reopen the route and forward once more with the same request ID. | `framework/crates/daemon/src/delivery.rs` `admit_send()` | `framework/tests/tests/machines.rs` `a_cross_machine_send_replays_its_original_settlement_after_reconnect` | implemented |
| MSG-46 | WHILE a `facade send -r` to another machine waits, THE origin MUST hold its route, and THE recipient's machine MUST keep its end for up to 300 s after delivery. | `framework/crates/daemon/src/network/mod.rs` `hold_route()`, `framework/crates/daemon/src/result_waits.rs` `ResultWaits::keep()` | `framework/tests/tests/machines.rs` `a_one_way_send_waiting_for_a_late_reply_keeps_its_session` | implemented |
| MSG-47 | WHEN a machine session's last work ends, THE daemon MUST keep the session open for 10 minutes on each end before closing it. | `framework/crates/daemon/src/network/activity.rs` `IDLE_DELAY` | `framework/crates/daemon/src/network/activity.rs` `a_session_stays_open_ten_minutes_after_its_last_work` | implemented |
| MSG-48 | THE daemon MUST decide the state in this order: Ended; blocked or error evidence; a question or menu; unavailable tools; Just finished; Working, held 2 s; Starting; Idle; Error (`not_ready`); Unknown. Tools that did not connect before their deadline to a CLI with a rule that has shown no state its rule recognizes MUST NOT count as unavailable tools in this order (START-46). WHEN a shell prompt marker (`OSC 133 ; A`) appears in the output of a custom program, THE daemon MUST clear any working or blocked state. WHEN the marker appears in the output of a CLI that Facade Framework started using that CLI's rule, THE daemon MUST leave the state unchanged. WHILE a CLI's state is read around its message input, THE reader MUST take a working line only from the input's edge or above it, a sign-in or approval cue only where no input shows, and each from any distance. WHEN the published state is Idle or Just finished and the decided state becomes Unknown, THE daemon MUST keep publishing the earlier state until the decided state changes or 2 s pass, and MUST NOT let that change any of its own decisions. After a person's keys from an attached terminal, until Facade next types into the CLI or a new run starts, the state last sent to clients also counts as the published state here, so a state decided after those keys and not yet sent, such as Working reported for an exit command, does not end the hold. | `framework/crates/daemon/src/agent/state.rs` `StateTracker::read()`, `take_event()`, `UnknownHold`; `framework/crates/daemon/src/agent/actor.rs` `record_state()`, `take_keys()`, `type_next()`; `framework/crates/daemon/src/agent/mod.rs` `Record::publish()`; `framework/crates/rules/src/state.rs` `composer_state()`, `input_edge()` | `framework/crates/daemon/src/agent/state.rs` `each_state_comes_before_the_ones_after_it`, `start_46_tools_that_miss_the_bound_of_a_cli_still_starting_leave_it_not_ready`, `msg_48_idle_or_just_done_outlasts_an_unknown_reading_by_two_seconds`, `msg_48_an_unknown_reading_after_any_other_state_is_published_at_once`, `msg_48_a_starting_cli_publishes_each_reading_as_it_is`, `msg_48_after_a_persons_keys_the_state_last_sent_counts_too`, `msg_48_a_shell_prompt_mark_ends_only_a_custom_programs_work`; `framework/crates/daemon/src/agent/actor/tests/claude_exit.rs` `msg_48_claude_keeps_its_card_through_a_persons_exit`, `msg_48_claude_exiting_from_facade_typing_is_published_as_before`, `msg_48_facade_typing_after_a_persons_keys_compares_the_recorded_state_again`, `msg_48_a_typist_step_that_writes_nothing_is_not_facade_typing`, `msg_48_claude_working_on_a_persons_prompt_is_published`, `msg_48_an_idle_not_yet_sent_still_holds_after_a_persons_keys`; `framework/tests/tests/states.rs` `msg_48_a_cli_that_clears_its_screen_to_exit_shows_no_unknown`, `msg_48_a_screen_unreadable_for_over_two_seconds_is_unknown`; `framework/crates/rules/src/state.rs` `msg_48_a_framed_input_shows_the_state_at_any_distance`, `msg_48_an_unframed_input_is_the_line_the_cursor_is_on` | implemented |
| MSG-49 | WHEN a turn ends while no viewer is attached and the run was asked something, THE daemon MUST show Just finished until a viewer attaches. | `framework/crates/daemon/src/agent/state.rs` `TurnProgress::advance()`, `framework/crates/daemon/src/agent/actor.rs` `add_viewer()` | `framework/tests/tests/states.rs` `a_turn_is_working_then_just_done_until_a_terminal_shows_the_agent` | implemented |
| MSG-50 | WHEN the state becomes Waiting for you or Error, THE daemon MUST publish it at once, and SHOULD coalesce other changes for 200 ms. | `framework/crates/daemon/src/agent/actor.rs` `publish_state()` | `framework/tests/tests/states.rs` `a_wait_for_the_person_is_published_at_once` | implemented |
| MSG-51 | WHILE Grok Build shows `Starting session…` above its box (not ready) or its `/model` menu (a draft), or its trust question or a tool approval card (permission waits), or its AskQuestion form with a numbered radio-option row and a submit hint (a question wait), THE typist MUST NOT paste. A quoted form above an ordinary composer MUST NOT make it a question. THE typist MUST take `[Pasted: N lines]` (N lines without a final line break, for 4 lines or more) and `[Pasted: N KB]` (N whole thousands of UTF-8 bytes, over 10,000 bytes) as the message's own paste, press one Enter once the draft has settled (MSG-34), and confirm by a complete frame with the box empty. | `framework/rules/grok.json` `waiting_above`, `placeholders`, `enter_ms`; `framework/crates/rules/src/input/paste.rs` `shows_paste_placeholder`, `settle_time` | `framework/crates/rules/tests/input.rs` `grok_takes_no_message_while_it_starts_its_session`, `grok_model_menu_holds_messages`, `grok_trust_and_tool_approval_wait_for_permission`, `grok_question_form_waits_for_an_answer`, `grok_paste_placeholders_count_lines_and_kilobytes`; `framework/crates/daemon/src/agent/actor.rs` `grok_delivery_confirms_the_empty_box_after_a_complete_frame`; `framework/tests/tests/providers.rs` `messages_of_every_size_reach_grok` | implemented |
| MSG-53 | THE input readers MUST count a row of only rules, blocks, background color or scattered dim or colored dots as blank where they expect a blank row, and MUST NOT read such dots after the cursor on its row as text. WHERE a box misses one of its rules or borders, THE readers MUST read it only where the cursor places it, MUST read the CLI's menus and questions first, and MUST NOT read a draft whose end they cannot see as empty. A reading MUST NOT change with a rule line more or fewer, a background band in place of a blank row, an animation's dots, a notice above the box, also one whose first rows have scrolled out of view, a notice before the mode the CLI's footer names, or another width, except that a placeholder that lost its dim attribute MUST read as a draft unless the CLI's rule probes it (MSG-31). | `framework/crates/rules/src/input/mod.rs` `decoration()`, `without_animation_dots()`, `in_frame()`, `open_editor()`, `footer_only()`, `in_editor_rail()`, `prompt_rows_end()`, `question_row()`; `framework/rules/pi.json` `transcript_notice`; `framework/rules/kiro-cli.json` `menus`; `framework/rules/codex.json` `model_line`, `wrapped_model_line`; `framework/rules/copilot.json` `footer` | `framework/crates/rules/tests/input_variants.rs` `recorded_screens_read_the_same_under_each_variation`, `a_draft_with_an_empty_second_line_never_reads_empty_without_its_lower_rule`; `framework/crates/rules/tests/input.rs` `pi_package_update_notice_keeps_the_input_usable`, `msg_53_grok_reads_its_box_whose_label_is_cut_at_any_width`, `msg_53_kiro_finds_its_trust_warning_wrapped_in_a_narrow_terminal`, `codex_finds_its_model_line_wherever_its_footer_wraps_after_the_dot`, `msg_53_codex_finds_its_model_line_where_its_footer_is_cut_after_the_drive`, `msg_53_copilot_reads_its_empty_editor_under_an_update_notice` | implemented |
| MSG-54 | WHEN a delivery fails, THE daemon MUST give it a `seen` naming what it saw of the recipient's input where it knows that: why the input read unknown, or, after an unconfirmed Enter, whether the input showed the message with an added blank row or as it was; and THE sender's reason MUST add its words. THE daemon MUST log one warning per failed message with its sender, number, recipient and reason; WHERE the typist failed it, the warning MUST also give the input's evidence, `seen` after an unconfirmed Enter, the CLI and the record in the recipient's screen log. | `framework/crates/base/src/model/message.rs` `Delivery::failure_reason()`, `DeliverySeen::words()`, `framework/crates/daemon/src/agent/typist/mod.rs` `unpasted_reason()`, `Batch::seen_after_enter()`, `FailureNote::line()`, `framework/crates/daemon/src/agent/actor.rs` `log_failed_deliveries()`, `framework/crates/daemon/src/messages/settle.rs` `Deliveries::settle_open()` | `framework/crates/base/src/model/message.rs` `a_failed_delivery_adds_what_facade_saw_to_its_reason`; `framework/crates/daemon/src/agent/typist/mod.rs` `a_message_behind_a_kept_paste_says_what_facade_saw`; `framework/crates/facade/src/tests/output.rs` `a_failed_receipt_says_what_facade_saw_of_the_input`; `framework/tests/tests/messages.rs` `an_unrecognized_composer_reports_why_it_holds_delivery`; `framework/crates/daemon/src/messages/tests.rs` `a_repeated_request_gets_the_same_result_and_what_facade_saw`; [Codex actor replay](../../../framework/crates/daemon/src/agent/actor.rs) `codex_on_windows_line_break_is_never_recorded_as_delivered` | implemented |
| MSG-55 | WHILE a paste is in the input, WHEN the first reading shows part of the paste typed, THE daemon MUST only record how much it shows, and WHEN a later reading shows more of the paste typed, in order, than every earlier reading, counting a draft that scrolled or folded parts of the paste from its end, THE daemon MUST move the paste's deadline to 29.5 s after that reading, never earlier and at most 300 s after the paste began; THE daemon MUST NOT move it for any other reading, and MUST NOT lengthen the wait of a send's `-t` budget or of a forwarded send's deadline, which bound only how long the sender waits. | `framework/crates/rules/src/input/mod.rs` `BoxReading::typed_paste_len()`, `framework/crates/daemon/src/agent/typist/mod.rs` `Batch::note_progress()`, `framework/crates/daemon/src/messages/settle.rs` `settle_by_deadline()` | `framework/crates/rules/tests/input.rs` `msg_55_a_reading_counts_the_typed_part_of_a_paste`; `framework/crates/rules/src/input/paste.rs` `msg_55_a_cut_marker_hides_no_progress_where_the_read_tail_starts_inside_it`; `framework/crates/daemon/src/agent/typist/mod.rs` `msg_55_a_draft_that_keeps_growing_past_its_deadline_gets_its_enter`, `msg_55_a_draft_that_never_grows_fails_at_its_deadline`, `msg_55_a_draft_that_stops_growing_fails_a_delivery_s_time_after_it_last_grew`, `msg_55_a_growing_draft_moves_its_deadline_no_later_than_a_longest_send`, `msg_55_a_draft_that_grows_early_keeps_a_later_deadline`, `msg_55_a_folded_draft_that_keeps_growing_moves_its_deadline`; `framework/crates/daemon/src/messages/tests.rs` `msg_55_a_send_waits_for_the_deadline_its_typist_moved`; `framework/crates/daemon/src/agent/actor/tests/codex_w264_a1.rs` `msg_55_codex_gets_its_enter_over_a_draft_that_grew_past_its_deadline`, `msg_55_a_waiting_send_is_delivered_after_its_draft_grew_past_its_deadline` | implemented |
| MSG-56 | THE input readers MUST leave out of a draft the text drawn after the cursor on the cursor's row in another color than the text before it, or dim after text that is not, in an editor's band and rail, AND WHERE a rail rule describes an `argument_hint`, MUST leave out of the draft the rest of the draft's first row from the cursor on, whatever its color, WHILE the text before the cursor matches the `command` pattern and that rest matches the `hint` pattern, AND WHERE a frame rule describes a `suggestion` row, MUST end the draft above the rows under the cursor's row that each match it down to the lower rule, and MUST NOT take a row for a suggestion by its color. | `framework/crates/rules/src/input/mod.rs` `without_prediction()`, `in_editor_rail()`, `in_frame()`; `framework/rules/muse.json` `suggestion`, `framework/rules/copilot.json` `argument_hint` | `framework/crates/rules/tests/input.rs` `msg_56_copilot_leaves_its_argument_hint_out_of_the_draft`, `msg_56_copilot_leaves_an_argument_hint_in_the_typed_style_out_of_the_draft`, `msg_56_copilot_keeps_brackets_that_are_no_argument_hint`, `msg_56_muse_leaves_its_command_suggestions_out_of_the_draft`, `msg_56_muse_keeps_a_command_the_person_typed_in_color`, `msg_56_copilot_reads_its_box_with_the_cursor_where_the_lower_rule_is_missing`, `msg_56_muse_ends_the_draft_at_its_suggestions_by_either_lower_bound` | implemented |
| MSG-57 | IF the draft after Enter differs from the one Enter was pressed on, THEN THE typist MUST NOT erase it or paste the message again. | `framework/crates/daemon/src/agent/typist/mod.rs` `check_submitted()` | `framework/crates/daemon/src/agent/typist/mod.rs` `msg_57_a_draft_that_changed_after_enter_stays_as_it_is`, `msg_57_a_changed_placeholder_stays_as_it_is`; `framework/crates/daemon/src/agent/actor/tests/claude_queued_m373.rs` `no_read_that_ends_inside_a_frame_pastes_the_message_again` | implemented |
| MSG-58 | WHEN a person's Enter goes on, THE actor MUST take the draft a complete frame then shows as their line, unless the CLI drew it before the person's Ctrl+C, and WHERE that frame may not show their last keys, a draft the CLI draws after the Enter and before the input is edited again instead. WHEN a key other than text or a cursor move follows the Enter, from the person or an agent, THE actor MUST end the line. WHILE the person's Escape may still be a key of its own, THE actor MUST NOT record the line. WHEN the person's Ctrl+C goes in before an Enter, THE actor MUST NOT give back what they pasted before it in that Enter's line. WHEN another Enter goes on before the CLI takes the line, also after 4 seconds as long as every frame since the Enter showed a draft, with no edit since, THE actor MUST keep the line and what was pasted into it. WHEN the input was edited since, THE actor MUST keep the earlier line's text where the new draft goes on from it and give back only what was pasted since for the placeholders after it. WHERE a paste is only whitespace, or the draft shows it as itself outside every placeholder a paste fits, THE actor MUST give that paste no placeholder. WHERE the draft shows as many placeholders as there are pastes that fit them, apart from each other, and each of those pastes fits the one in its turn, THE actor MUST give each paste the placeholder in its turn. OTHERWISE THE actor MUST give pastes that fit the same placeholders, which no other paste fits, those placeholders in order where they are as many, and MUST leave every other placeholder as it is. WHEN a complete frame within 4 seconds after the Enter reads the input empty or shows a menu, a question or the rule's submission hint, THE actor MUST record the line as said by the person. WHEN a complete frame draws the input again in place of a menu or question with text that may be its hint, or an ordinary frame shows the input again after the CLI withdrew a question it reported, THE actor MUST take a later Enter as one into that input, also while messages wait for a probe. IF the Enter answers a menu or question, makes a line break or goes over a message's paste, no draft showed, or text Facade Framework submitted is said first, THEN THE actor MUST NOT record a line of the person's. | `framework/crates/daemon/src/agent/actor.rs` `follow_held_enter()`, `follow_typed_line()`, `keys_follow_enter()`; `framework/crates/daemon/src/agent/person.rs` `TypedLine::entered_again()`, `TypedLine::text()`, `PersonKeys::follow_key()`, `PersonKeys::cleared_after()`; `framework/crates/daemon/src/agent/input_gate.rs` `InputGate::has_post_wait_composer()`; `framework/crates/rules/src/input/paste.rs` `with_paste_text()` | `framework/crates/daemon/src/agent/actor/tests/typed_line.rs` `devin_on_macos_says_a_line_entered_before_it_drew_it`, `devin_on_macos_says_a_line_typed_after_its_theme_question`, `codex_on_linux_says_a_line_entered_while_it_draws_a_frame`, `codex_on_linux_says_a_line_entered_after_a_terminal_report`, `a_line_drawn_just_before_an_update_that_clears_it_is_said`, `an_escape_after_the_enter_ends_the_line_no_frame_showed`, `a_key_other_than_text_after_the_enter_ends_the_line`, `a_cursor_move_after_the_enter_keeps_the_line`, `a_line_drawn_while_a_report_comes_in_two_parts_is_said`, `an_update_that_ends_at_its_deadline_before_an_escape_is_known_says_nothing`, `a_line_pasted_into_again_is_said_after_a_report_before_its_enter`, `an_enter_again_long_after_one_the_cli_did_not_take_says_its_paste`, `a_line_taken_after_4_seconds_is_not_said_nor_kept_for_the_next_line`, `a_line_hidden_after_4_seconds_is_not_kept_for_the_next_line`, `a_line_hidden_before_4_seconds_pass_is_not_kept_for_the_next_line`, `a_paste_long_after_a_second_ignored_enter_does_not_take_the_first_paste_s_place`, `a_paste_after_a_cursor_move_is_not_read_as_after_the_line`, `a_line_cleared_and_pasted_into_before_the_cli_drew_it_is_said_as_drawn_after_it`; `framework/crates/daemon/src/agent/person.rs` `a_line_entered_again_gives_each_paste_back_where_it_went`; `framework/crates/rules/src/input/paste.rs` `pastes_of_a_size_take_its_placeholders_in_order_where_as_many_show`; `framework/tests/tests/states.rs` `an_enter_whose_keys_are_drawn_late_says_the_line_drawn_after_it`, `a_pasted_text_is_said_as_itself_not_as_its_placeholder`, `a_line_pasted_into_again_is_said_with_each_paste_where_it_went`, `a_line_the_person_clears_is_not_said_nor_its_paste`, `what_an_agent_types_or_sends_is_said_by_that_agent`, `a_line_the_cli_did_not_take_is_not_said_after_what_an_agent_typed` | implemented |
| MSG-59 | WHEN the reader finds neither an input nor a native menu and a full row matches the CLI rule's dialog controls, THE reader MUST report a menu without a specific wait kind. A miss MUST NOT authorize a write. | `framework/crates/rules/src/dialogs.rs` `Dialogs::anchor()`, `framework/crates/rules/src/input/mod.rs` `read_box_in_frame()` | `framework/crates/rules/tests/dialogs.rs` `msg_59_replay_dialogs_and_ordinary_screens` | implemented |

### Invariants

- A message is typed at most once: a typist and a read never both take it
  (`framework/crates/daemon/src/messages/tests.rs` `a_typist_and_a_read_never_both_take_a_message`).
- A machine never gives a message number twice (`framework/tests/tests/messages.rs`
  `message_numbers_are_never_given_twice_across_daemons`).
- Every delivery fact is in the store before it is acted on (`framework/crates/daemon/src/messages/mod.rs` module doc).
- A restart never lengthens a deadline (`framework/crates/daemon/src/messages/restart.rs` `time_left()`).
- Nothing is typed over text that is not the message's own (`framework/crates/base/src/model/message.rs`
  `DeliveryFailure`).
- At most one paste per agent is begun and unsettled; a restart that finds more fails them all as unconfirmed
  (`framework/crates/daemon/src/recovery.rs` `begun_paste()`).
- Notices are never withdrawn (`framework/crates/daemon/src/messages/settle.rs` `settle_open()`).

### Change guide

- Sending and storing: `framework/crates/daemon/src/delivery.rs`, `framework/crates/daemon/src/messages/`,
  `framework/crates/daemon/src/store/messages.rs`, `framework/crates/daemon/src/command_replies.rs`. MCP tools:
  `framework/crates/daemon/src/mcp/message_tools.rs`, `framework/crates/daemon/src/mcp/verified_tools.rs`; their
  descriptions in `framework/crates/base/src/texts/tools.json` and `framework/crates/base/src/texts/instructions.rs`.
  Shell: `framework/crates/facade/src/cli.rs`, `framework/crates/facade/src/commands.rs`,
  `framework/crates/facade/src/help.rs`, `framework/crates/facade/src/errors.rs`.
- Typing: `framework/crates/daemon/src/agent/typist/mod.rs`, `framework/crates/daemon/src/agent/typist/probe.rs`,
  `framework/crates/daemon/src/agent/actor.rs`, `framework/crates/daemon/src/agent/input_gate.rs`,
  `framework/crates/daemon/src/agent/person.rs`; readers in `framework/crates/rules/src/input/mod.rs`; per-CLI values
  in `framework/rules/` (one JSON file per CLI).
- States and notices: `framework/crates/daemon/src/agent/state.rs`, `framework/crates/rules/src/state.rs`,
  `framework/crates/daemon/src/waits.rs`, `framework/crates/base/src/model/message.rs`.
- Across machines: `framework/crates/daemon/src/network_operations.rs`, `framework/crates/daemon/src/machine_service.rs`,
  `framework/crates/daemon/src/network/activity.rs`, `framework/crates/daemon/src/result_waits.rs`.
- Tests, from `framework/`: `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`,
  `scripts/test-all.sh` (`docs/framework/quality/testing.md`). Focused suites: `framework/crates/rules/tests/input.rs` (screen
  recordings, `replay_screen_log`), `framework/tests/tests/messages.rs`, `framework/tests/tests/notices.rs`,
  `framework/tests/tests/guests.rs`, `framework/tests/tests/reliability.rs`, `framework/tests/tests/prompts.rs`,
  `framework/tests/tests/states.rs`, `framework/tests/tests/upgrade.rs`, `framework/tests/tests/machines.rs`. A
  per-CLI rule change comes with a recorded screen log replayed in `framework/crates/rules/tests/input.rs`.
- Documents: `docs/framework/spec/interfaces/shell.md` and `docs/framework/spec/interfaces/mcp.md` (messages and tools), `docs/framework/islands/daemon.md`,
  `docs/framework/islands/rules.md`, `docs/framework/spec/interfaces/daemon-api.md` (`agent.send`), `docs/framework/glossary.md`,
  the version's record in `docs/framework/changes/`, and this file.

### Pitfalls

Records in `docs/framework/changes/0.0.1.md` and `0.0.2.md`, with their commits:

- FW-101, Muse Code after a daemon restart or takeover (`be1f47d1c`): the 200 ms nudge ended before Muse redrew, so idle
  Muse agents took no messages; the composer nudge now waits for output.
- FW-103, Oh My Pi after a daemon restart or takeover (`28479902e`): the grey prediction named no row, so the gate never
  allowed the probe after recovery.
- FW-98, Pi and joined emoji (`6086d4c8a`, `bf1558674`): after one message with joined emoji, every later delivery
  failed.
- FW-89 and FW-97, Kiro's plain hints (`aaaec3256`, `b213f160b`, `e0b958694`, `d0ff6a99c`): messages failed as drafts
  when Kiro drew hints without color, and after turn output moved the input.
- FW-78 and FW-91, Qoder (`4217c8608`, `157ab7dbb`, `dc54fbee9`, `144988b21`): after a slow start every message failed
  as not empty, and a taken message could read unconfirmed.
- FW-81, model menus of Pi, Devin, Copilot, Oh My Pi, OpenCode and Qoder (`d8f0f2a3a`, `d520b5c35`, `8a21d5ba3`,
  `a5ab289a1`): an open model menu read as idle or unknown, so a message went into the menu. Grok Build's `/model` menu
  reads as a draft from the start (`framework/crates/rules/tests/input.rs` `grok_model_menu_holds_messages`).
- FW-76, Claude Code not logged in (`0954dc47e`, `b213f160b`): the agent showed Idle and got a typed message.
- FW-104, Claude Code's first run (`eac4a3b4d`): menus without a wait kind gave the starter no notice.
- FW-25, MCP sending (`e4b8c65d0`, `98c36bc4c`): a managed sender could wait for a reply already routed to its terminal.
- FW-24, Codex and withdrawal (`46fc58375`, `b74b323ed`, `9c64705e1`): a clipped long paste stayed in the box and
  blocked the next messages.
- FW-100, replies after a reconnect (`08ed1ec22`): every reply from one machine timed out for about nine minutes.
- FW-111, an agent on a newer machine (`4c8e24136`): `facade send` to an agent on a newer build said only "No active
  agent or guest matches".
- Copilot tool search: deferred tools made later turns lose `send_message`
  (`framework/crates/rules/src/wiring/copilot.rs` `tools()` doc comment).

### Inconsistencies and open questions

| # | Current behavior (code) | Effect for a person | Options |
| --- | --- | --- | --- |
| 1 | A plain Shell send gets no failure report: only an agent caller's Inbox send is marked for a notice (`framework/crates/daemon/src/delivery.rs` `send_to_agent()`); the Shell prints `Saved …` and exits (`framework/crates/facade/src/commands.rs` `send()`). | A message that later fails is never reported. | Keep; hint at `-w`; show failures elsewhere; wait for delivery by default. |
| 2 | `-t` differs by mode: a plain send's deadline is 29.5 s from the save (`framework/crates/daemon/src/delivery.rs` `send_to_agent()`); `-w` and `-r` use the budget (`framework/crates/daemon/src/delivery.rs` `terminal_send_window()`). | A message can fail plain and succeed with `-w -t 120`. | Keep; let `-t` set a plain send's deadline; document it. |
| 3 | `-r` ends its reply wait at the delivery deadline; `-t` defaults to 30 (`framework/crates/daemon/src/delivery.rs` `finish_command_send()`, `framework/crates/facade/src/cli.rs` `SendOperands`). | By default the agent must take and answer the message in about 29 s. | Keep (help says "Total time to wait"); a larger `-r` default; separate budgets. |
| 4 | A custom program: MCP sends are refused, a Shell send is saved and then fails as `unsupported` (`framework/crates/daemon/src/records.rs` `lookup_matches()`, `framework/crates/daemon/src/agent/typist/mod.rs` `advance_delivery()`). No test covers the Shell path. | The plain Shell receipt suggests a delivery that cannot happen. | Keep; refuse it in the Shell too; keep the receipt for `-w` only; add a test. |
| 5 | A remote Inbox send gets a fresh 29.5 s at the recipient after waking it (`framework/crates/daemon/src/delivery.rs` `admit_send()`, `send_to_agent()`); the tool says "Delivery has a 30-second deadline" (`framework/crates/base/src/texts/tools.json` `"send_message"`). | Up to about a minute from the call to a failure notice. | Keep; carry the original deadline; reword the tool text. |
| 6 | A managed agent's snapshot read takes pending messages so they are never typed (`framework/crates/daemon/src/store/messages.rs` `record_unstarted_reads()`), while the instructions present the tool as recovery (`framework/crates/base/src/texts/instructions.rs` `MANAGED`). | A message can reach the agent only as a tool result. | Keep; let managed reads return only failed or unsubmitted messages. |
| 7 | Waits of unknown kind notify nobody once the child's start prompt is typed (`framework/crates/daemon/src/waits.rs` `Trouble::observe()`, `framework/crates/base/src/model/agent.rs` `waiting_for()`); no menu of agy, kiro-cli, muse, omp, opencode, pi or qoder names a `wait_kind` (`framework/rules/`). FIXES row "Claude Code first run" records the owner's decision to type only Claude's two screens. | A child stuck in such a menu with no start prompt still to be typed shows Waiting for you, and its creator is not told. While its start prompt is still to be typed, its creator is told after 30 s, and the prompt stays queued rather than failing early. | Keep; give kinds to more recorded menus; notify unknown waits too. |
| 8 | Open: a child that exits before its first prompt is delivered may produce both a start result and an Ended notice (`framework/crates/daemon/src/messages/settle.rs` `record_exit()`, `framework/crates/daemon/src/operations.rs` `settle_exit()`). Not traced to a test. | Possibly two notices for one failure. | Confirm with a test; then keep or merge. |
| 9 | Ordinary replies and notices hold no route; sessions close 10 idle minutes after their last work (`framework/crates/daemon/src/network/activity.rs` `IDLE_DELAY`). Scenario tests run with a 30 s idle (`framework/tests/src/home.rs` `FACADE_TEST_SESSION_IDLE_MS`); only the constant's unit test covers 10 minutes. | Over a one-way connection, a reply after 10 idle minutes fails at the replier and a late notice is lost (`framework/crates/daemon/src/waits.rs` `log_notice_error()`). | Keep; hold the route while a reply is expected; require `--bidirectional`; add a scenario test. |
| 10 | A bare ID or name queries every machine's records, even when a local agent matches (`framework/crates/daemon/src/network_operations.rs` `addressed_agent()`, `probe_machine_queries()`). | Extra latency and SSH traffic; a name can become ambiguous. | Keep; prefer a unique local match; query others only on a miss. |
| 11 | A send never upgrades the other machine (`framework/crates/daemon/src/machine_service.rs` `ensure_machine_route()`; test `framework/tests/tests/machines.rs` `operations_on_an_older_machine_s_agent_do_not_upgrade_it`); a build that predates `wait_for` refuses the send (`framework/crates/facade/src/errors.rs` `send_failed()`). | Sends to a much older machine fail until something upgrades it. | Keep; say what upgrades it; upgrade on send. |
| 12 | Open: no reply exemption from reach was found (`framework/crates/daemon/src/records.rs` `Reach::reaches()`, `framework/crates/daemon/src/service.rs` `local_target()`). A YOLO-off agent asked by a YOLO-on agent outside its tree probably cannot answer. No test. | The instructions tell it to reply. | Confirm; exempt replies; tell the agent. |
| 13 | `read_messages` rows carry no agent name (`framework/crates/daemon/src/mcp/inbox_page.rs` `view()`); the typed header does (`framework/crates/daemon/src/delivery.rs` `render_message_text()`). | A Guest sees `a3@devbox` where a managed agent sees `Nova (a3@devbox)`. | Keep; add the name. |
| 14 | Open: messages to the person keep store and window code (`framework/crates/daemon/src/messages/mod.rs` `Deliveries::earlier()`), but the resolver that names the person is test-only (`framework/crates/daemon/src/records.rs` `resolve()`). | Unclear whether any path sends to the person. | Remove the code; restore a path. |
| 17 | An inconclusive probe is cached for the row for the whole run (`framework/crates/daemon/src/agent/typist/mod.rs` `recall()`, `unprobed()`). | That row reads unknown and messages fail until the run restarts. | Keep; probe again later; cache only hint and draft verdicts. |
| 18 | A draft left at the deadline is not erased (MSG-37). | Later messages wait, and fail as `input_draft` at their deadlines, until someone submits or clears the input. | Keep: the text can be read and submitted by hand. |
| 19 | Open: the `InputRow` nudge ends after 200 ms (`framework/crates/daemon/src/agent/actor.rs` `REDRAW_NUDGE_TIMEOUT`); Muse needed about 280 ms (FIXES row "Muse Code after a daemon restart or takeover"). | Other reporting CLIs might miss it the same way. | Measure; wait for output for all. |
| 20 | Delivery brackets by the rule; typed calls by the terminal's live mode (`framework/crates/daemon/src/agent/typist/mod.rs` `write_delivery_paste()`, `Stroke`). | None today: all twelve rules bracket. | Keep; check the live mode too. |
| 21 | Open: Kiro offers "Type to steer · Ctrl+S to queue", Codex "tab to queue message", Devin "Guide Devin while it works"; Facade Framework always presses Enter (`framework/crates/daemon/src/agent/typist/mod.rs` `send_submission()`). | Codex steers. In a run on 2026-12-07 with Codex 0.174.0, Codex cut a model request short 29 times, each within half a second after a message reached it, and each turn went on to its end with that message in it. No message was lost. For the other CLIs this is not recorded. | Record each CLI's behavior. |
| 22 | `claude`, `codex`, `agy`, `muse`, `opencode`, `pi` and `grok` configure Enter retries (MSG-36). Grok Build's `submit_clear_ms` is based on macOS evidence. | The Windows time from Enter to clear under load is still unmeasured for Grok Build. | Measure Grok Build's Windows clear time under load. |
| 23 | Copilot has no `enter_ms`, so it settles in 0 ms (`framework/rules/copilot.json` `"paste"`, `framework/crates/rules/src/input/paste.rs` `settle_time()`). | Enter can follow the paste at once. | Keep; record a value. |
| 24 | Hint probes exist for claude, qoder, devin, kiro-cli and plain prompt-row placeholders; Muse's plain hint-like text holds delivery (`framework/crates/rules/tests/input.rs` `a_dim_claude_startup_hint_is_usable_and_a_plain_muse_draft_is_held`). Only kiro-cli, qoder and devin have a submission hint. | A plain hint can hold delivery. | Keep; extend from recordings. |
| 25 | `legacy_split_prefixes` serves pastes of a previous build (`framework/crates/rules/src/lib.rs` `PasteRule`). | Possibly dead. | Keep; remove after a migration window. |
| 27 | agy, copilot, pi and omp read no state from the screen; with no OSC 7501 reports a run shows Error `not_ready` after 30 s (`framework/crates/daemon/src/agent/state.rs` `StateTracker::read()`). Whether agy and copilot report is not recorded in code. | Wrong states if a build stops reporting. | Keep; add status rules; confirm with recordings. |
| 28 | Composer screen patterns stop at the first report (`framework/crates/daemon/src/agent/state.rs` `reads_screen()`). | A later sign-in screen is not read as Waiting for you. | Keep; keep reading blocking patterns. |
| 29 | Just finished is cleared only by a new viewer, not by `read_screen` (`framework/crates/daemon/src/agent/actor.rs` `add_viewer()`). | An agent whose result was read still shows Just finished. | Keep; clear on `read_screen` or a new message. |
| 30 | Unavailable tools show Error even mid-turn, and the creator is notified after 30 s (`framework/crates/daemon/src/agent/state.rs` `StateTracker::read()`). | A working agent can look broken. | Keep; Working with a tools warning. |
| 35 | `typed_text()` renders `🔔 first line · #id`, unlike the daemon's header, and only tests call it (`framework/crates/base/src/model/message.rs` `typed_text()`). | Dead or misleading code. | Remove it or match the header. |
| 37 | The MCP interface (`docs/framework/spec/interfaces/mcp.md` MCP-11) and the tool text say 30 seconds; the deadline is 29.5 s from the save (`framework/crates/daemon/src/lib.rs` `DELIVERY_TIME`). | Small mismatch. | Keep; say 29.5 s. |
| 38 | Partly covered rules: MSG-8 (no test of the Shell path), MSG-12 (only a command-line original is tested), MSG-47 (only the constant is tested). | Regressions could pass the suite. | Add tests. |
| 39 | A message counts as typed once the box reads empty after its Enter (MSG-35), and the box is not read for it again (`framework/crates/daemon/src/agent/typist/mod.rs` `confirmed_submission()`). | When a CLI takes a message, fails to send it and puts the text back in its box, as OpenCode did after "Failed to send prompt", the sender is told that the message was delivered, and the text left in the box holds later messages as a draft until someone clears it (MSG-29). | Decided: keep. The CLI took the message, so it is delivered (MSG-35); its failure to send it is the CLI's own, and Facade Framework does not work around it. |
| 40 | Oh My Pi draws a long paste only once it has read all of it, so its draft shows nothing that grows (MSG-55). | On a machine so loaded that Oh My Pi needs more than the delivery's time to read a long message, the message fails as `submission_unconfirmed` while Oh My Pi is still reading it. | Keep: nothing on the screen shows how far Oh My Pi has read. A deadline that grows with a message's length would be new behavior. |
