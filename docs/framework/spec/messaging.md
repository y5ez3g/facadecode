# Messaging

## Guide

Messaging is how agents, Guests and the person's Shell send text to each other through Facade Framework. A message
is saved in its recipient's inbox on the recipient's machine, then typed into a managed agent's input box by that
agent's typist, or read by a Guest with `read_messages`. This document covers the two ways to send (MCP
`send_message` and Shell `facade send` with `-w` and `-r`), storing, the delivery deadline and withdrawal, replies and
addresses, 🔔 notices, how the typist finds the message box and submits a message, how agent states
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
    I -->|"managed agent"| T["Typist reads the box, types the symbol and then the rest, and confirms submission"]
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
    before its typist pastes it, and then it is never typed. Once a paste begins, the pending message is
    absent even from `last`. A successful terminal receipt makes it available in history.
17. **MSG-17** Only a Guest may wait in `read_messages`; a managed agent with a CLI rule is refused and told to end
    its turn.
18. **MSG-18** An MCP or plain Shell message has 29.5 seconds from its save to be delivered; a `-w` or `-r` message
    has the command's remaining budget (at most 300 seconds) less 0.75 seconds. MSG-55 can extend the deadline once when the paste begins.
19. **MSG-19** A message whose paste never began by its deadline fails with nothing typed and is withdrawn, so it
    can safely be sent again.
20. **MSG-20** A message whose paste began without confirmation fails as `submission_unconfirmed`
    no later than half a second after its adjusted deadline (MSG-35, MSG-55).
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
28. **MSG-28** The typist sends the start prompt first and then one message at a time in number order.
    No message goes in while the CLI is starting: until it has shown or reported a state, at most until its
    start window ends (START-44). Whether Facade Framework's tools have connected does not count for that;
    the start prompt still waits for them.
    If the screen shows that startup is still in progress, as when Pi downloads fd or ripgrep, the typist
    holds each message until that indication clears or the message expires, even if the CLI has reported a
    state or its start window has ended.
29. **MSG-29** Give the person's input priority. Never type a message into text in the message box and never
    erase that text. Only the screen tells what the box holds (MSG-33). The person's keys only tell that
    someone is typing, whatever they are. A message begins only once the person's last key went on to the
    CLI 2.5 seconds before (MSG-39). While the box shows text the message waits, and at its deadline it
    fails as `input_draft` with nothing typed. Keys never move a message's deadline. The typist erases only
    its own symbol (MSG-33).
30. **MSG-30** A reported wait, a specific question, a dialog of the CLI's rule, or a sign-in, trust or permission
    screen that the rule's status patterns read as blocked (MSG-48) holds delivery. Such a screen is a
    dialog wherever these rules speak of one, also once the CLI has sent reports. Check again before each
    write. A complete ordinary frame after the wait may release delivery. When a native wait ends, a complete
    ordinary frame already on screen returns the next key to the person immediately. Automatic writes still
    wait up to 200 ms for another frame. A visible dialog still holds delivery.
    A question that opens while the typist holds the person's keys for a paste (MSG-39) takes them at once.
    Forward new answers in order while delivery waits for the question.
    If a question opens after the typist writes the symbol but before it starts the body, the typist stops
    and reports `interaction_after_write` (MSG-37). If the question interrupts a write between chunks of the
    body, the typist stops and reports `submission_unconfirmed`. A question after the rest went holds Enter.
    Enter goes only once the question has closed and MSG-34 allows it. A question still open at the deadline
    leaves the message `submission_unconfirmed`. A question after Enter makes it `interaction_after_write`.
    Never repeat the paste or Enter (MSG-36).
    A dialog match without a specific kind affects Waiting for you (MSG-48), the startup clock (START-45)
    and the reason reported at expiry.
31. **MSG-31** Retired. Delivery never inserts a space to test a possible hint.
32. **MSG-32** Retired. The only Backspaces in automatic delivery retract visible symbols under MSG-33.
33. **MSG-33** A message goes into the message box: its symbol first, the rest once the symbol showed alone
    in an empty box, and one Enter after that (MSG-34). The same steps serve every CLI.
    A message begins once the CLI is alive and not starting (MSG-28), no dialog or native wait shows
    (MSG-30), the person's last key came 2.5 seconds before (MSG-29), and the watched rows were still for
    200 ms. The watched rows are the stored box's rows, or the cursor's row where no box shows or none is
    stored. After the symbol they are its row and the box. After the rest of the message they are the box
    the symbol showed in, or every row down to the cursor where the message pushed the box's top off the
    screen. The rows right above and below a box are not watched, as a CLI can animate them. The typist
    measures stillness from the last key it wrote. It checks the watched rows only at the end of each read
    of the CLI's output. A read can end midway through a redraw, making the input box briefly disappear.
    When the watched rows return to their previous contents, the typist counts them as unchanged if they
    differed for less than 100 ms in total during the last 200 ms and no dialog or native wait intervened.
    A complete frame is required, an open synchronized update holds every write, and once bracketed paste
    was requested and then turned off, delivery waits for it to return.
    The box of the last message delivered is stored (MSG-35): the text left of the symbol in its row, and
    the rows right above and below that row. The reader searches upward for a row that starts with the
    stored prefix and has a matching row above it. The nearest matching row below it marks the end of the
    box. This lower row must be no more than five rows above the last row with text. The box can contain a
    multiline draft and excludes the footer. To compare two rows, the reader removes whitespace. The rows
    match if twice the length of their longest common subsequence is at least half the sum of their lengths.
    In OpenCode, every row of the box starts with the same prefix, so a blank line in the text looks like an
    edge. If both candidate edges start with the stored prefix and it contains a nonblank character, the
    reader checks the consecutive rows with that prefix. The first row must match the stored upper edge. The
    last row that matches the stored lower edge marks the bottom of the box.
    The box reads as text when the cursor shows in it past the end of the left text, even after spaces only.
    Otherwise it reads empty when it shows no text, and as what may be a hint when it shows text: the cursor
    stands right after the left text with text after it, is hidden or stands outside the box. A hidden
    cursor cannot tell spaces typed.
    Some CLIs, such as OpenCode, draw the box's left border on every row. An empty line in a draft can
    then look like an empty box. If no box is stored or the typist cannot find the stored box, it checks
    the other rows for text. Before writing the symbol, the typist checks the box at the cursor if the
    cursor is visible. Once the symbol appears, the typist checks the box at the symbol, even if the
    cursor is hidden.
    Starting at the row with the cursor or the symbol, the typist follows the left border up and down.
    The typist stops in each direction when the first visible character is no longer the same box-drawing
    or block character in the same column. On the starting row, the typist scans right from just inside
    the left border. The first change in background color marks the right edge for all these rows, so
    text in a sidebar does not count. Of the rows below the starting row, the last one without text marks
    the lower edge. The CLI may display its status below that edge.
    The box reads as text if any row of the box above the starting row contains text. Text below the
    starting row counts only if it lies above the lower edge. The typist ignores these lower rows if
    there is text at or after the cursor, or after the symbol, on the starting row. A hint can wrap onto
    a second row.
    If a stored box reads empty, the typist writes the symbol. If the box reads as text, the message
    waits. If the stored box shows a possible hint, if the stored box is not visible or if no box has
    been stored, the typist may write the symbol as a probe once per message, regardless of which keys
    the person pressed. The typist may probe again only if the previous probe for that message landed
    beside text and the same box now reads empty. The symbol is the first character of the message's
    heading. The typist writes it according to the terminal's bracketed paste mode.
    The daemon records the start of the paste before offering the symbol to the terminal. Until the
    terminal accepts the symbol, the typist rechecks the input on each new frame and after each keystroke
    that reaches the CLI. If the input now blocks delivery, the daemon clears the record that the paste
    has started. The typist then returns the message to the queue. The message keeps its original
    deadline. Offering the symbol does not count as a probe unless the terminal accepts it.
    To find the new symbol, the typist compares the screen with the frame just before the write. A CLI can
    draw a frame in two parts, with the input box in the second. On a busy computer, the typist may count
    the watched rows as still and write the symbol before the box appears. The typist looks for an earlier
    frame only if the cursor's row and every row below it are blank just before the write. It uses the
    most recent frame, if any, that showed text on or below the cursor's row in the 200 ms before the
    watched rows last changed. For this search, the typist keeps only the last frame from each period
    during which the watched rows remain unchanged. Because output can scroll, the typist skips any row
    whose text appeared anywhere in the frame it uses for comparison. Among the remaining rows, it first
    looks for a symbol immediately before the visible cursor. This match counts only if the visible cursor
    did not already follow a symbol at that row and column in that frame. Otherwise, the typist searches
    from bottom to top and from right to left for a symbol that cannot be an old one. A symbol in the same
    row and column may be the old one unless a letter or digit appeared to its right before and none does
    now. At different positions, the typist treats two symbols as a possible match if the text to their
    right contains a letter or digit in each frame and passes the same comparison used for rows. If the
    typist finds no new symbol, it sends no Backspace.
    Once the symbol shows and the watched rows were still for 200 ms, the screen tells where it landed.
    In the stored box, the symbol must stand right after the box's left text, where the cursor of an empty
    box stands, and nothing after it in the box may have a letter or digit.
    When no stored box is visible, the typist checks whether the symbol landed in an empty box. The
    symbol's row must contain no letters or digits. The symbol must be at the start of the row or
    immediately after a blank. The check for draft text on other rows must find none. The rows
    immediately above and below the symbol must each match the corresponding row above or below the
    cursor before the write, using the same comparison as for the stored box. For this check, the reader
    also ignores braille characters. A CLI can draw moving dots around an empty box and clear them on
    the first keystroke. A box that output pushed down keeps the rows beside it.
    A wrapped hint changes which rows can match below the symbol. In a narrow terminal, the box can shrink
    when the symbol replaces the hint. The typist looks at the cursor's row before the write. If the text at
    or to the right of the cursor contains a letter or digit, the typist counts consecutive rows immediately
    below the cursor's row as part of the hint. Each row must contain text. The row immediately below the
    symbol must match one of the counted rows or the first row after them. A status line can look like
    part of the hint but stay on the screen.
    Before comparing these rows, the typist checks whether the symbol pushed draft text onto the next row.
    If the text from the cursor to the end of its row contained a letter or digit and now appears by itself
    on the row immediately below the symbol, the typist treats the symbol as beside a draft. This check
    ignores spaces and border characters.
    The first box may appear high on the screen, for example when the CLI starts. If the typist has stored a
    box but cannot find it, one additional check applies. The row immediately below the symbol must be no
    more than five rows above the last row with text. The prompt need not match the one in the stored box.
    For example, Codex shows `»` instead of `›` when the effort level is Ultra.
    If the symbol lands in an empty box, the typist writes the rest of the message and uses that box for
    the rest of the delivery.
    If the symbol appears beside text or outside a box, the typist retracts it with one Backspace. The
    typist normally waits for the symbol's row to show its previous contents. If the symbol landed beside
    a draft and the person sends or clears the draft during the retraction, the typist can instead check
    that the same box reads empty. In either case, the retraction is complete only when no new symbol is
    visible anywhere on the screen and the watched rows have been still for 200 ms. Until then, the write
    counts as partial. If the deadline passes first, the typist reports a partial write (MSG-37).
    Once the retraction is complete, the typist treats the message as unwritten and keeps its original
    deadline. Before writing the symbol again, the typist checks that the box reads empty and the watched
    rows have changed. If the draft disappears during the retraction, that counts as the required change.
    Otherwise, the watched rows must change after the retraction is complete.
    Before another probe, the typist checks whether the same box reads empty at the cursor. On
    the cursor's row, only spaces and marks such as a prompt or the edge of the box may appear to
    the left of the cursor. The cursor must be at the start of the row or immediately after a blank.
    At or to the right of the cursor, any text other than those marks must be a faint or colored hint. To
    find the next row to check, the typist starts just below the cursor's row and skips any rows that
    continue the hint. If there are no marks to the left of the cursor, this next row and the row
    immediately above the cursor's row must be horizontal borders of equal length. Otherwise, the typist
    checks the next row if it starts with the leftmost mark on the cursor's row or is indented at least as
    far as the cursor. It also checks consecutive rows immediately above the cursor's row that start with
    that same mark. Each row it checks in this case may contain only spaces and marks that appear to the
    left of the cursor.
    The typist compares the current screen with the screen just before the previous probe. The box
    must start with the same marks on both screens, and it must have failed the check for an empty
    box on the earlier screen. This prevents another probe on an empty line within a draft or in the
    search field of a menu that has replaced the box.
    A symbol that does not show is never written again: the message waits for it, and at its deadline it
    is `submission_unconfirmed`.
    The rest of the message goes as one paste. Hand off a large paste in order, in chunks of a few KiB.
    Keep one pair of paste markers around the entire body. Each further chunk waits for a receipt and a
    fresh check (MSG-38).
    Use carriage returns for line breaks (on Windows, CLIs with a console rule get key presses instead),
    plus one trailing space when it ends in a visible character.
    The rules for Codex, Grok Build, Muse Code and OpenCode set `typing.windows.drop_final_breaks` to
    `true`. On Windows, if a message to one of these CLIs ends in whitespace that includes a line break, the
    typist removes all that whitespace before adding the usual space after the last visible character. A
    console rule can add one press of a key that types nothing after the body. The initial symbol goes
    without this key. The key is for a CLI that takes an Enter during fast typing as a line break. On
    Windows, Oh My Pi's rule asks for key records: its whole paste, brackets and line breaks too, goes as
    key-down records, and the Enter after it and other keys go as before. Oh My Pi turns on win32-input-mode
    itself and keeps a paste's content as it arrives, and the console host makes each carriage return of a
    plain paste an Enter record, which would stay in the message as text.
34. **MSG-34** Press Enter once the rows of the box changed after the paste and were then still for 200 ms,
    no dialog or native wait shows, a CLI that reads console input records had the transfer estimate for
    the text (MSG-55), and the box the symbol showed in has not lost the message (MSG-36). Except when
    MSG-39 requires a check of the entire message, Enter does not wait for the message's content or for
    any mark on the screen. Enter goes to the cursor, and a question that no list knows can take it.
35. **MSG-35** After Enter, the typist confirms delivery in either of two ways. The CLI, which was not
    reporting work when the typist sent Enter, starts reporting work, or a frame read after Enter shows that
    the message has left the box where its first symbol appeared. A work report already in the PTY when the
    typist sent Enter belongs to the previous turn, even if the typist reads it later.

    The box must be visible and read as empty or as a possible hint. If the box text exactly matches what
    the box displayed before the first symbol, including any hint, the typist treats the box as clear.
    Otherwise the box must contain neither the symbol nor any sequence of eight consecutive visible
    characters from the message. For this second check, ignore whitespace and the text and emoji variation
    selectors in both strings.

    On confirmation, the daemon saves the box for the next message. If the deadline passes without
    confirmation, the delivery fails with `submission_unconfirmed`.
    A new run in the same terminal starts with no stored box.
36. **MSG-36** The typist sends Enter at most once per delivery and never repeats the body of the message.
    When Enter is due, the typist first checks whether the message has already left the box (MSG-35). If it
    has, the typist skips Enter for the rest of this delivery, even if the text reappears. A question may
    have taken the message, and the person may now be editing the input.
37. **MSG-37** Report the actual writes, including a partial write if only the symbol or part of the body went
    through. Do not resume a partial write after a wait, takeover or expiry. Finish a partially written
    UTF-8 character immediately before the closing paste marker. Close an open bracketed paste when safe
    to do so, before releasing queued keys. Report an outstanding write with no receipt as unknown. A
    tool call can type an answer while a pasted message waits for Enter. The answer has its own write
    receipt. Settling the message does not settle the call. The call fails if the terminal does not
    accept the answer. Only the symbol in MSG-33 may be removed. What a failed delivery wrote stays in
    the box, where the next message reads it as text and waits (MSG-29). After a completed Enter, release
    the next message even if submission was not confirmed.
38. **MSG-38** Working does not hold delivery. Starting holds it (MSG-28), and a native wait or a recognized
    dialog does (MSG-30). A known authentication, permission or question prompt holds delivery even
    without a native report, and also while the CLI's reports say something else. Before each write, the
    daemon reads all the output that was available when it first attempted that write. It then checks the
    input box again. If the box can still accept the write, the daemon proceeds without waiting for later
    output. If the output ends partway through a frame, the daemon still waits for the frame to finish.
39. **MSG-39** Use the same keys for attached input, `type_text` and `press_keys`. Ignore terminal reports.
    Every other key counts for MSG-29 when it goes on to the CLI, whatever it is, an answer to a dialog or
    native wait too. Tell an Escape from the start of a longer key 50 ms after it was sent, and before the
    next key, whether or not a message waits. The start of a longer key whose rest is missing after 2.5
    seconds is a key of its own, not an Escape.
    After an automatic paste begins, buffer attached keys in order for at most the transfer estimate plus
    2.7 seconds, bounded by the delivery deadline. A question takes them at once (MSG-30). A key of the
    person's that goes on to the CLI while a message is in the box, other than an answer to a question,
    stops its automatic submission. Leave any text in the terminal and report the outcome.
    To decide whether a key answered a question, the daemon checks all CLI output available when it wrote
    the key, including output it had yet to read. The key counts as an answer only if the question was
    still open at that point. A key that reaches the CLI after the question closes stops automatic
    submission. Answering a question, even with Enter, neither confirms delivery nor replaces the
    typist's Enter (MSG-34, MSG-35). If the CLI displays or reports the question again after a key, the
    daemon treats that key as an answer. When the question closes, the daemon checks how many keys it has
    sent since the CLI last displayed or reported it. If it sent two or more, the first key may have
    closed the question and a later key may have changed the message. In that case, the typist presses
    Enter only if the box shows the entire message and nothing else. The comparison ignores whitespace
    and the text and emoji variation selectors.
40. **MSG-40** Retired. A collapsed paste stays folded (MSG-34).
41. **MSG-41** After a restart, resume only messages whose paste has not begun, using their remaining time.
    For a running recipient, settle a recorded paste without an outcome as `submission_unconfirmed`. Its
    write progress and Enter are unknown. Send no keys for it, even if the entire message is visible. The
    replay contains no input history, so Enter might submit someone's unfinished text. The box the
    replaced daemon stored for the run is the next message's stored box (MSG-33). A missing or damaged box
    counts as none.
42. **MSG-42** During a takeover, a paste in progress is settled first and no new paste starts; waiting messages are
    typed by the next daemon.
    The outgoing daemon immediately sends the closing marker for a partially written paste before
    forwarding the person's keys, even if a question is open. Neither daemon sends the rest of the
    message (MSG-37).
43. **MSG-43** A recovered run goes by the screen its log replays, also where the log is not whole: what
    Facade Framework types next makes the CLI draw that part again. If the log ends partway through a frame and
    the terminal has no unread output, the daemon closes the frame at the end of the log. The CLI does not resend
    output that the previous daemon read but did not log. A recovered run whose state is not known yet is not
    starting.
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
51. **MSG-51** Retired. Working uses the same delivery checks as idle, and starting holds
    delivery (MSG-38). A visible symbol can precede a CLI's ability to take Enter. A message
    gets a single Enter however the CLI shows it (MSG-36).
53. **MSG-53** Retired. Delivery has no input box layouts of its own for a CLI: it learns each
    box from the screen (MSG-33). Only visible dialog controls
    count toward a rule's dialog list (MSG-59). An altered instruction or one moved beyond the
    search window may no longer match. Native waits still apply (MSG-30).
54. **MSG-54** A message that never went in fails by what the box showed last (MSG-33): text gives
    `input_draft`, a dialog `input_interaction`, a box not recognized `input_unknown`, and an empty box
    `timeout`. The daemon omits `seen` on new deliveries and preserves any value stored by an earlier
    daemon. The daemon logs the sender, message number, recipient and reason for each failure. For a
    failure reported by the typist, it also logs the input reading, the CLI and, when available, the
    position in the recipient's screen log. If the full text and submission key were written but
    submission remains unconfirmed and the message was not withdrawn, the failure notice states those
    two facts, says that submission could not be confirmed and asks the sender to check before
    resending. It gives no deadline. Shell reports that it could not confirm delivery and gives the
    `facade attach` and `facade screen` commands. It includes a specific observation after Enter only if
    an earlier daemon saved one.
55. **MSG-55** When the paste begins, allow at least the estimated transfer time plus 29.5
    seconds from that point, subject to a ceiling of 300 seconds from the start of the paste.
    Retain a later existing deadline up to that ceiling. Redraws do not extend it.
    A send's `-t` budget controls how long the command waits. If it ends first, the command reports that it timed out waiting for the
    delivery, and the delivery goes on. The deadline a send forwarded from another machine carries (DAPI-26) works
    the same way: the paste's deadline may move past it, the waiting sender sees the same timeout as a local `-t`
    wait, and the cancel its machine then sends withdraws the message only if its paste has not begun. A restart
    takes the message up with the deadline saved for it.
56. **MSG-56** The text of a person's line is what the message box shows of it, read as MSG-60
    says, never what their keys hold: the keys tell only when a line starts and ends. Text outside
    the box, such as a dialog's controls, is not part of the line.
57. **MSG-57** A draft that changed after Enter stays as it is: the typist neither erases it nor pastes the message
    again, whether the CLI or a person changed it, and a delivery without proof fails as unconfirmed (MSG-35, MSG-37).
58. **MSG-58** A line a person types and submits can appear on their agent card. Only a key of the
    person's own that answers no question starts a line: text a tool or Facade writes into the
    input starts none. At the person's Enter, in any of its encodings, take the line the box shows
    in the last complete frame (MSG-56). Take none where no key of theirs went on since their last Enter
    outside a dialog or menu, where in that frame the box shows what it showed before the line's first
    key, reads empty or is not found, or where a recognized dialog or menu shows. The card ignores Enter
    when the person answers a question or submits a message that an automatic paste left in the box. A
    message's paste, a tool's or a start's write into the input, the end of the person's input and a new
    run end the line so far unsaid. Terminal reports, including focus changes and key releases, do not
    count as keystrokes. If the CLI has not drawn a complete frame since the person's last keystroke,
    use only the text it draws in the input box after Enter. If it draws none, record no text. The first
    frame after the Enter that shows the box empty ends the line and says what the box showed of it; a
    question gives the line no text, and a frame that shows no box, or still shows the line, as where
    only another row changed, does not end it. Any key after the Enter, the person's or a tool's, ends
    that Enter's line, said only where a frame before the key showed the box empty; a key of the
    person's starts another. With no intervening key, another Enter retries a line the CLI has not
    taken. A display timeout does not end a synchronized update for this check. Keep the existing bound
    on how long the person's Enter can wait for a frame. Allow up to four seconds to attribute the
    submitted line. Omit uncertain text. Use MSG-29 independently for delivery. A change of hint after
    submission cannot change the recorded text. A message from another agent appears only on delivery
    (MSG-35).
59. **MSG-59** A CLI rule's dialog list contains only patterns for visible text. A match identifies a menu,
    a command prompt, a running shell command that receives keyboard input, a separate answer field or a
    search field that accepts text outside the conversation. Look anywhere on the screen for complete
    multi-key instructions for a list that accepts a query. Results can push these instructions far up the
    screen. Also check every row for patterns in `lists` that identify a running shell command.
    If a list's keyboard instructions wrap across rows, they count only if they end in one of the
    last six nonblank rows.
    Check the last six nonblank rows for ordinary controls and for search and sign-in hints. A CLI
    rule can also specify a fixed sign-in notice. If no message input is visible, the notice counts
    anywhere on the screen. If the input is visible, the notice counts only in the block of nonblank
    rows immediately above the input or in the area below the input's frame. A row that shows only a
    scroll bar counts as blank. Quoting the notice in the conversation or in a draft does not count.
    A control can span consecutive rows. Extend a match above those six rows only if the first word on
    the next row would not fit on the preceding row. Do not join rows across a visible input cursor.
    When matching sign-in and approval cues, menu lines and notices, also try joining consecutive rows.
    Join each additional row only if its first word, preceded by a space, would not fit at the end of
    the previous row. For both checks, assume that the previous row has a right margin as wide as its
    left indent. A specific wait kind from the CLI or its rules takes priority. The list cannot
    authorize typing, choose a response or send a key.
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
    When a new run starts in the same terminal, the actor discards the box it learned from the person's
    typing in the previous run.

### Ways to send

| Way | Returns when | Delivery deadline | A failure is reported by | Code |
| --- | --- | --- | --- | --- |
| MCP `send_message` | the message is saved | 29.5 s from the save; adjusted once when the paste begins (MSG-55) | a 🔔 notice to the sender | `framework/crates/daemon/src/access/mcp/message_tools.rs` `send_verified()` |
| `facade send` | the message is saved | 29.5 s from the save; adjusted once when the paste begins (MSG-55) | nobody | `framework/crates/facade/src/commands.rs` `send()` |
| `facade send -w` | the delivery settles | `-t` budget (1–300 s, default 30) less 0.75 s; adjusted once when the paste begins, past the command's return (MSG-55) | the command's output | `framework/crates/daemon/src/bus/delivery/mod.rs` `terminal_send_window()` |
| `facade send -r` | a linked reply arrives or the budget ends | as `-w`; the reply shares it | the command's output | `framework/crates/daemon/src/bus/delivery/mod.rs` `finish_command_send()` |

### Addresses

| Form | Names | Code |
| --- | --- | --- |
| `a3`, `#a3`, a unique name, `@name` | an agent, looked up in reach across machines | `framework/crates/base/src/protocol/address/selector.rs` `parse_agent_address()` |
| `a3@devbox`, `a3@<8 or 32 hex digits>`, `a3@id:<hex>` | an agent on one machine | `framework/crates/base/src/protocol/address/selector.rs` `parse_machine_selector()` |
| `m42`, `#m42`, `m42@devbox` | a message; a bare number means the reader's machine | `framework/crates/daemon/src/bus/delivery/mod.rs` `reply_reference()` |
| `c44`, `#c44`, `c44@devbox` | the Shell request that sent `m44` there and waits with `-r` | `framework/crates/base/src/protocol/address/selector.rs` `format_command_reply_address()` |
| `facade`, `command_line` | notices and the Shell, as `from` in `read_messages` rows | `framework/crates/daemon/src/access/mcp/inbox_page.rs` `view()` |

### Delivery outcomes

| Outcome (`reason`) | Meaning | Withdrawn | Failure notice ends with | Code |
| --- | --- | --- | --- | --- |
| typed (`typed_into_input`) | the CLI visibly took the message | no | no notice | `framework/crates/daemon/src/bus/messages/settle.rs` `delivery_of()` |
| read (`read_by_recipient`) | `read_messages` returned it | no | no notice | `framework/crates/daemon/src/bus/messages/outcome.rs` `read_delivery()` |
| `input_draft` | the box showed text until the deadline | yes, if nothing was typed | "Facade Framework withdrew the message. You can resend it." | `framework/crates/base/src/model/message.rs` `DeliveryFailure` |
| `input_interaction` | a menu, login or question held the input | yes, if nothing was typed | as above | `framework/crates/kernel/src/runtime/agent/typist/posting.rs` `Seen::reason()` |
| `input_unknown` | no box was recognized, or the screen or terminal was not ready for a write | yes, if nothing was typed | "Facade Framework withdrew the message. Check the recipient's terminal before resending." | `framework/crates/kernel/src/runtime/agent/typist/posting.rs` `Seen::reason()` |
| `timeout` | the attempt ran out of time before a write | yes, if nothing was typed | as above | `framework/crates/daemon/src/bus/messages/settle.rs` `settle_by_deadline()` |
| `submission_unconfirmed` | the paste began, the CLI was not seen taking it | no | "Check the recipient's terminal before resending."; with the whole text and its Enter written, unless the reason says what the input showed after Enter, "Facade Framework could not confirm that the message was submitted. Check the recipient's terminal before resending." | `framework/crates/kernel/src/runtime/ledger.rs` `Outcome::UNCONFIRMED` |
| `interaction_after_write` | a menu or question opened after the write | no | as above | `framework/crates/kernel/src/runtime/agent/typist/mod.rs` `saw_delivery_interaction()` |
| `ended` | the recipient ended first | no | as above | `framework/crates/daemon/src/bus/delivery/mod.rs` `hand_to_typist()` |
| `unsupported` | the CLI has no rule for automatic delivery | yes | as above | `framework/crates/kernel/src/runtime/agent/typist/mod.rs` `advance_delivery()` |

The notice text comes from `framework/crates/daemon/src/bus/notices.rs` `send_failure_text()`; a withdrawn message with
a request ID stays as a hidden receipt with its text cleared (`framework/crates/daemon/src/records/store/messages.rs`
`hide_withdrawal()`).

When a frame is missing or incomplete, `facade status AGENT` shows the reason. A terminal that suspends
bracketed paste can hold delivery even with a complete frame. Text an unconfirmed delivery left in the box
holds later messages like any draft (MSG-29, MSG-37).

### Notices

| Notice | Sent to | When | Code |
| --- | --- | --- | --- |
| Failed send | the agent or Guest whose MCP send failed | its send settles as a failure | `framework/crates/daemon/src/bus/mod.rs` `report_send_failure()` |
| Waiting | the creator (agent or Guest) | the agent waited 30 s for permission, an answer or sign-in | `framework/crates/daemon/src/bus/notices.rs` `deliver_notice()` |
| Error | the creator | the agent was in Error for 30 s | `framework/crates/daemon/src/bus/notices.rs` `notice_text()` |
| Ended | the creator, unless it stopped the agent | the exit is saved | `framework/crates/daemon/src/bus/notices.rs` `creator_end_notice()` |
| Start result | the agent or Guest that started the agent | the first prompt fails | `framework/crates/daemon/src/bus/messages/settle.rs` `result_message()` |

### Terminal input

Every managed CLI uses the same [dialog and box checks](../islands/terminal-input.md).
The first symbol follows the terminal's current bracketed paste mode. A terminal can
disable that mode while handing control to another program. Once the mode has been seen,
delivery waits for it to return (MSG-33).

The CLI rule still describes terminal encoding and direct typing. For example, a Windows
console can require an ending key after the body. Per-character transfer time delays Enter
and contributes to the deadline. The delays for a direct `type_text` call never authorize
an automatic Enter. See [Terminals](terminals.md) for the platform differences.

### States and delivery

| State | Effect on a message | Code |
| --- | --- | --- |
| Starting | the first prompt waits for readiness; messages queue behind it, and none begins until the CLI has shown or reported a state or its start window ended (MSG-28) | `framework/crates/daemon/src/bus/delivery/mod.rs` `send_start_prompt()`; `framework/crates/kernel/src/runtime/agent/state.rs` `StateTracker::cli_starting()` |
| Working | delivery can proceed while the CLI works | `framework/crates/kernel/src/runtime/agent/actor/delivery.rs` `delivery_can_issue()` |
| Waiting for you (reported) | requires withdrawal and an ordinary frame, with a 200 ms wait if the last frame came first | `framework/crates/kernel/src/runtime/agent/typist/input_gate.rs` `InputGate::report()` |
| Waiting for you (menu on screen) | held until a complete ordinary frame replaces the menu | `framework/crates/kernel/src/runtime/agent/typist/input_gate.rs` `InputGate::frame()` |
| Just finished, Idle, Error, Unknown | delivery still needs the normal write checks | `framework/crates/kernel/src/runtime/agent/actor/delivery.rs` `delivery_can_issue()` |
| Ended | refused before saving; a hand-off to an ended run fails as `ended` | `framework/crates/daemon/src/network/lookup.rs` `OperationTarget::rejection()` |

### After a restart or takeover

| Recipient at restart | Paste begun | Outcome | Code |
| --- | --- | --- | --- |
| ended | no / yes | `ended`, nothing typed / `ended`, text unknown | `framework/crates/daemon/src/bus/messages/restart.rs` `decide()` |
| running | yes | `submission_unconfirmed` without any terminal write | `framework/crates/daemon/src/bus/messages/restart.rs` `decide()` |
| running | no | typed with the time left, or `timeout` and withdrawn when none is left | `framework/crates/daemon/src/bus/delivery/mod.rs` `take_up()` |
| Guest or unreadable record | no | waits for a read until its deadline | `framework/crates/daemon/src/bus/messages/restart.rs` `TakeUp` |
| any CLI | — | the screen the log replays counts; the next message's symbol makes the CLI draw again (MSG-43) | `framework/crates/kernel/src/runtime/agent/actor/mod.rs` `begin()` |

### Scenarios

- You are an agent and call `send_message` to `a3@devbox`, which is working. Facade Framework saves the message,
  answers `waiting_in_inbox`, and pastes it when the terminal is ready, even mid-turn. a3 sees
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
- An unrecognized dialog may ignore the initial symbol. Facade Framework does not write it again, sends no body or
  Enter, and the sender learns that only part of the message was written. A symbol that shows beside text or outside
  a box is taken back. A false dialog match can delay startup and hold delivery (MSG-23, MSG-30, MSG-33, MSG-59).
- The CLI shows a hint in its empty box, such as a suggested prompt. The cursor stands before the hint, so the box
  may hold a hint or a draft. The message's symbol probes: typed into a hint, it stands alone and the message
  follows; beside your text, it is taken back and the message waits (MSG-29, MSG-33).
- A message comes to an agent that never had one: no box is stored yet. Once the screen is quiet, its symbol probes
  where the cursor stands. Alone in an empty row between the rows that stood around the cursor before, it lets the
  message follow, and once the CLI takes the message, its box is stored for the next one (MSG-33, MSG-35).
- Output pushes the box down, or a timer changes the row above it. The reader can still locate the stored box if its
  surrounding rows match and the lower row stays within five rows of the last row with text. Only the rows inside the
  box need to remain still (MSG-33).
- You read the transcript, a help page or a model menu in an attached terminal when a message arrives. The box does
  not show, so the message probes once; a symbol outside a box is taken back. The message goes in once you are back
  at the input and the box reads empty. If you are not back at the deadline, the sender learns that the input was not
  recognized (MSG-33, MSG-54).
- You type in the box and stop. 2.5 seconds after your last key the message reads the box: your text holds it until
  you send or clear the text. At the deadline the sender learns that a draft held the input (MSG-29).
- When the typist delivers the message that starts an OpenCode session, the input box moves. The typist can no longer
  find the box it stored on the start screen. If your draft ends with an empty line, the next message still waits
  because the typist sees your text above that line (MSG-29, MSG-33).
- If a question opens after the paste, the typist waits for it to close and for the conditions in MSG-34 to hold. If
  the input box has already cleared when Enter is due, the typist skips Enter and reports `submission_unconfirmed`
  (MSG-30, MSG-36).
- You attach to the agent and press Enter to answer the question. The message is still in the box when the question
  closes. Once the box has been still for 200 ms, the typist presses Enter to submit the message (MSG-34, MSG-39).
- One `press_keys` call answers a question and holds one key too many, such as `1` and `Enter` for a menu
  that closes at `1`, while a message stands in the input. That `Enter` submits the message. Facade
  Framework presses no other, and the sender learns the outcome is unconfirmed. Another key, such as
  Space, joins the message (MSG-36, MSG-39).
- The recipient's CLI opens a model menu while your message waits. Facade Framework holds the message; if the menu
  is still open at the deadline you get a notice that a menu, login or question held the input and that you can
  resend (MSG-23, MSG-30).
- You upgrade Facade Framework while a message is being pasted. The old daemon settles that paste; the new daemon
  types the messages still waiting, reading each screen as the log replays it and using the box the old daemon
  stored (MSG-41, MSG-42, MSG-43).
- An agent on another machine answers you after five minutes over a connection only your machine can open. The
  session is still open and the reply arrives; after more than ten idle minutes the reply fails at the replier unless
  a route back is saved (MSG-47).
- You attach and type while a message is being pasted. Your keys wait until the CLI took the message, at most the
  transfer estimate plus 2.7 seconds. If a question opens meanwhile, it takes them at once. If you edit the pasted
  text, Facade Framework presses no Enter and the sender learns the outcome is unconfirmed (MSG-30, MSG-39).

### Why it works this way

- `send_message` returns at the inbox: a managed agent receives replies as input only after its turn ends, so a
  send that waited would hold the turn that must end (`framework/crates/base/src/texts/instructions.rs` `MANAGED`;
  record FW-25 in `docs/framework/changes/0.0.1.md`).
- Only the screen shows what the message box holds. CLIs draw their boxes in too many ways to describe each, so
  the box is learned where a message's symbol showed alone, stored once the CLI took the message, and found again
  by its own rows. The cursor tells a CLI's hint from a draft. Where the screen cannot tell, one symbol probes the
  box and is taken back if text is beside it. The person's keys only delay a message, as they cannot tell what the
  box shows after a completion, a recalled line or a menu (MSG-29, MSG-33).
- A CLI can take up to 2.5 seconds to draw a key. If it delays the person's text longer, the first symbol can
  precede that text (MSG-29, MSG-33).
- A CLI can drop Enter, add a newline or put a message in its own queue. The daemon checks for
  a fresh report of work or the box shown again without the message. A stable redraw or a
  complete paste by itself cannot confirm acceptance (MSG-35). The CLI decides when it will
  give a queued message to its model (record FW-272 in `docs/framework/changes/0.0.5.md`).
- The trailing space keeps a pasted message from leaving a completion menu open
  (`framework/crates/kernel/src/runtime/agent/typist/mod.rs` `needs_paste_space()`).
- On Windows, the typist removes all trailing whitespace from messages to Codex, Grok Build, Muse Code and OpenCode if
  that whitespace includes a line break. A final line break can leave the caret on an empty row below the text. The
  Windows console host moves the cursor to that row without sending a line feed. Before FW-312, the typist relied on
  that line feed to recognize the end of the paste. Without it, the typist never pressed Enter (see
  `without_final_breaks()` in `framework/crates/kernel/src/runtime/agent/typist/mod.rs` and FW-312 in
  `docs/framework/changes/0.0.5.md`).
- Facts go to the store first so that a restart finds at most one begun paste per agent and types nothing twice
  (`framework/crates/daemon/src/bus/messages/mod.rs` module doc).
- An untyped message is withdrawn at its deadline so that it cannot surprise the recipient later and the sender can
  resend safely (`framework/crates/daemon/src/bus/messages/settle.rs` `withdraws()`).
- Notices stay because they report facts about other agents that must remain readable
  (`framework/crates/daemon/src/records/store/messages.rs` `UNSUBMITTED_NOTICE`).
- A recovered run goes by the screen its log replays: a CLI that prints only changed cells shows nothing new after
  recovery until something changes, and the next message's symbol is such a change
  (`framework/crates/kernel/src/runtime/agent/actor/mod.rs` `begin()`; MSG-43).
- Sessions stay open 10 minutes so a reply can come back over a connection only one machine can open
  (`framework/crates/daemon/src/network/activity.rs` `IDLE_DELAY`).

### Not done

- Facade Framework never presses a CLI's queue key (Tab, Ctrl+S); it always presses Enter
  (`framework/crates/kernel/src/runtime/agent/typist/mod.rs` `send_submission()`).
- It holds delivery for recognized menus and native questions. Use `type_text` or `press_keys` for a response
  (`framework/crates/base/src/texts/tools.json` `"type_text"`).
- It does not retry a failed delivery or deliver a withdrawn message later; the sender decides
  (`framework/crates/daemon/src/bus/notices.rs` `send_failure_text()`).
- The daemon pastes one message at a time. On restart it leaves unfinished pastes untouched (MSG-41).
- A managed agent cannot wait in `read_messages` (MSG-17), and a plain Shell send is not told of a failure (MSG-2).
- It holds no route open for ordinary replies or notices; only `-r` holds one (MSG-46, MSG-47).
- A send never installs or upgrades Facade Framework on another machine
  (`framework/crates/daemon/src/network/machines.rs` `Network::open_route()`).

Known limits of reading the message box (MSG-29, MSG-30, MSG-33 to MSG-37, MSG-39, MSG-42, MSG-54):

- When a CLI such as Kiro, Pi or Qoder hides its cursor, a box that contains only spaces can look empty. Without a
  stored box, the typist sends the spaces along with the message. With a stored box, the typist takes the symbol back.
  If the box then stays unchanged until the deadline, Facade Framework reports that a draft blocked delivery.
- Where a CLI folds the message, symbol and all, into one paste label such as `[Pasted ~2 lines]`, and when Enter is due
  the box the symbol showed in still shows, with neither the symbol nor eight consecutive visible characters from the
  message in it, and with the cursor hidden, outside the box or right after its left text, the message gets no Enter: it
  stays in the box and fails as `submission_unconfirmed` at its deadline.
- A question can open while a pasted message waits for Enter. If the person presses two or more keys to answer it and
  the CLI neither redraws nor reports the question between keystrokes, the first key may close the question and a later
  key may change the message. The typist then presses Enter only if the box shows exactly the same sequence of visible
  characters as the full message. If the box still shows only a paste label or part of the message at the deadline, the
  message stays in the box and delivery fails with `submission_unconfirmed` (MSG-39).
- If the CLI is already reporting work when the typist presses Enter, only a later frame can confirm delivery. The CLI
  may accept the message and then display a different hint that shares eight consecutive visible characters with it. The
  typist may mistake that hint for part of the message. If no frame shows the box clear by the deadline, the daemon
  reports `submission_unconfirmed` (MSG-35).
- Without a stored box, or where the stored one does not show, a draft of marks and a space, such as `? `, can read as
  the box's left part.
- A draft of marks or emoji alone, such as `!!!` or `🙂`, with the cursor before it, next to it or with spaces between,
  takes the message before it, and Enter sends both.
- Where the box is not recognized, a searchable menu that no list knows, whose rows above and below stay the same
  while its search field takes text, can take the symbol and the message, and Enter chooses for the person.
  The same can happen if the reader mistakes the list immediately below the search field for part of a wrapped hint and
  the list shrinks when the symbol appears.
- A box on the screen's first row, with no row above it, is not recognized: a message's symbol is taken back, and the
  message fails as `input_unknown` at its deadline.
- If no box is stored or the stored box is not visible, delivery can fail in two more cases. In one, a menu below the
  input closes, leaving the input on the last row of text, and the next frame stays partly drawn for 200 ms. In the
  other, the CLI leaves its empty input row completely blank, with nothing below it, and the person types and submits a
  line while the message waits. In both cases, the typist retracts the symbol. The message fails with `input_unknown` at
  its deadline and is neither delivered nor reported as delivered. No recording shows either case.
- With no box stored, a draft the person left on an empty new line, as after Alt+Enter, takes the message after it, and
  Enter sends both. If the CLI draws the box's left border on every row, as OpenCode and Grok Build do, the message
  waits while the draft is visible above the empty line. A message that would normally follow the draft still does so if
  the typist writes the symbol while the frame is only partly drawn.
- With the cursor on an empty first line and the person's draft below it, the message goes in on that line, and Enter
  sends both: with no box stored, or where blank rows border the box, as in Kiro and some Codex versions, and a blank
  line comes between them. In OpenCode, the message waits instead.
- Kiro: a menu that no list knows, whose selected row is an empty `› ` search field, takes the message. Not seen.
- Facade Framework relies on each CLI's dialog rules to recognize shell mode (MSG-59). The rules now recognize it in all
  twelve built-in CLIs. If the rules fail to recognize shell mode, the typist may mistake the shell prompt for an empty
  message box. The CLI may then run the message as a command, and Facade Framework may still report the message as
  delivered.
- When a person starts a command in shell mode, Kiro CLI and Oh My Pi send keyboard input to the command while it runs.
  In Oh My Pi, messages wait until the command ends. In Kiro CLI, messages wait while `• Running...` is visible. The
  indicator disappears as soon as the command produces output or receives a keystroke. After that, the command can
  receive the message's first symbol (📨). If text appears beside the symbol or on the row immediately above or below it,
  the typist sends one Backspace. If the symbol appears alone between two blank rows, the typist can mistake that part
  of the command's output for Kiro CLI's empty message box. The command can then receive the entire message followed by
  Enter.
- The rules for Codex's history search, Oh My Pi's first-time setup, OpenCode's provider list, Pi's session list and
  Pi's sign-in pages each require a full line of instructions. If the CLI cuts off that line in a narrow terminal, the
  reader may miss the dialog (MSG-59). The agent may then show Idle, and the typist may write the message's first symbol
  (📨) while the dialog is open. We have no recordings of these screens in narrow terminals. We have not observed this
  failure and do not know whether the typist would go on to press Enter.
- A question that no list knows, drawn above the box with status rows below it, stands more than six nonblank rows
  from the bottom and does not hold Enter (MSG-59). Seen only on made-up screens.
- A message whose last rows hold a row of a CLI's key hints, such as `Enter to confirm · Esc to cancel`, reads as a
  dialog once it is in the box: it gets no Enter, stays in the box and fails as `submission_unconfirmed` at its
  deadline.
- A question the CLI does not report, drawn above a box that holds a message of several rows, can stand more than six
  nonblank rows from the bottom and not hold Enter.
- Where a question took the message and, once it closes, other text, such as a status word, takes the place of the box's
  top edge for 250 ms or more before the edge returns, Enter goes into the emptied box and the delivery is reported as
  done.
- Keys held for a paste go to a question that opens meanwhile, and a question that no list knows can open while a
  message is typed.
- When a question opens between the parts of a message written in parts, as one of over 4 KiB is, the message stops with
  what went, but as `submission_unconfirmed` rather than `interaction_after_write`.
- On Windows, a message to Oh My Pi, Codex, Grok or Muse goes in parts where it takes over 4 KiB to write or the
  terminal takes a write only in part. Where it then stops before the rest goes, as when a question opens, the person's
  keys held meanwhile go on or its deadline passes, the key records of a character cut where the writing stopped are not
  finished: the closing paste marker follows them, and the CLI may drop or misread that character. Codex, Grok and Muse
  write only line breaks and characters beyond U+FFFF, such as most emoji, as key records. Where a write to Codex stops
  right after the closing marker, before the Right arrow press that follows it, the marker goes a second time and the
  Right arrow press does not go.
- A CLI that neither reports its state nor shows one its rule recognizes counts as starting until its start window
  ends (START-44): a message that comes meanwhile waits that long and can miss its deadline. In recorded runs,
  each supported CLI reported its state within 1.2 seconds of starting.
- If a probe finds the person's draft, the message waits. After the person sends or clears the draft, delivery can
  resume only if the screen shows that the same box is empty. If the stored box reads empty, the cursor can be outside
  it. Otherwise, the cursor must be at the start of the input, with at most a faint or colored hint after it. The typist
  may lose track of the box if the start of a long draft has scrolled off the screen or the prompt has changed. If the
  message expires before the typist can tell that the draft is gone, Facade Framework reports that a draft blocked
  delivery. A later message that expires before its own probe gets the same result. Once the draft is gone, the next
  message can go through as usual.
- When `NO_COLOR` is set, the hint in an empty box can look just like text the person typed. Facade Framework then
  cannot tell that the box is empty. If a probe finds a draft in Kiro CLI or Qoder, for example, the typist may be
  unable to probe again even after the person sends or clears the draft. If the message expires, Facade Framework
  reports that a draft blocked delivery. The next message can go through as usual (MSG-33). In Devin, the agent's card
  still shows the previous line after the person presses Enter (MSG-58).
- Where Enter goes while the CLI reports work, no later report of work confirms the message, even after a report of
  idle: it fails as `submission_unconfirmed` at its deadline unless its box shows without it.
- Where our Enter does not send the message, the delivery is reported as done if, before its deadline, the box shows
  without the message, as after the person removes it, or the CLI, which reported no work at our Enter, reports work, as
  for a line the person sends instead.
- A person who stopped in an external editor gets one probe when a message comes: its symbol may go in and be erased,
  and Vim's normal mode does not show it.
- A message whose symbol was taken back gets one more probe when a newer daemon takes over before its deadline: its
  symbol may go in beside the draft again and be erased.
- A terminal that asks for a password before the person types takes the symbol unseen, and the password the person
  types then is wrong.
- Where blank rows border the box, as in Kiro and some Codex versions, a message with a blank line followed by more than
  five rows hides the box once pasted: Enter then waits for the whole screen above the cursor to stand still for 200 ms,
  so steady output holds the message until its deadline.
- Pi: in a window too short for a question to show its keys row, the answer field looks like the box, and a message can
  go in as the answer. Only a question whose top border follows another rule is recognized.

Known limits of reading the person's line from the box (MSG-56, MSG-58, MSG-60, MSG-61):

- Until a message stores the box, the card learns it from the person's typing; where it cannot, as with Pi and Qoder,
  the card keeps its last line until a message stores the box.
- If the first keystroke of a line reaches the CLI after the terminal changes size but before the CLI redraws the
  screen, the card may fail to learn the box from that line. This can happen when the person attaches from a terminal of
  a different size and starts typing immediately. The card then keeps showing the previous line and can learn the box
  from a later line.
- The line leaves out text drawn dim, and text in color where the cursor is hidden, outside the box or right after its
  left text, such as Codex's dim `Ask Codex to do anything`, the hints in Devin's and Kiro CLI's empty boxes and Kiro
  CLI's `61 lines ▸ Press Tab to expand`: the person's own words drawn that way are left out too, and where nothing is
  left, the card keeps its last line.
- When the beginning of a line scrolls out of view, the card can mistake the top visible row for the first row of the
  box if both have the same prefix. This can happen when every row starts with the same prompt. The card then omits the
  leading `…`. If it reads more than 256 Unicode code points from the visible rows, it shows the first 256 followed by
  `…`. A passage from the middle of the line can look like the beginning.
- If a long line replaces a draft and the box shows only the end of the new line, the card can still show the beginning
  of the original draft followed by `…`. For example, while editing a draft, the person may press Up to recall an
  earlier line.
- If the CLI wraps a line at a space while the beginning of the line is out of view, the card can run two words
  together. The same can happen if the person inserts a line break at the right edge of the box, for example with
  Shift+Enter. If the CLI splits a word across rows before reaching the right edge, the card can insert a space in the
  middle of the word.
- If Enter reaches the CLI before a complete frame shows the person's last keystrokes, the card uses only the text the
  box shows after Enter. The card waits up to four seconds for a complete frame that shows the box empty. At the first
  such frame, the card records the last text it read for that line, even if the CLI displayed only part of the line. If
  the card saw none of the line or the box never read empty within those four seconds, the card keeps showing the
  previous line. A missing box does not count as empty. If a delivery stored the box or the card learned it from an
  earlier line, a frame that still shows the box empty counts even before the CLI displays any of the new line. This can
  happen if the CLI first changes only the title or a row outside the box, draws elsewhere before displaying the line in
  a synchronized update, or pauses just after starting the update. The card can miss the line even if the CLI later
  displays and accepts it.
- The card cannot learn a box whose first row is at the top of the screen. If a delivery has already stored the box or
  the card has learned it, the card can sometimes read it even when its first row is at the top of the screen or has
  scrolled out of view. The cursor must be visible, and the row immediately below it must match the nonblank row that
  normally appears below the box. If the row below the box is blank or missing, as in recordings of Codex, Kiro CLI and
  Oh My Pi, the card keeps showing the previous line.
- If the row above the box changes enough to prevent a match, the card can still use the visible cursor and the matching
  row below it to read the box. The card searches above the cursor for the nearest row that matches the original row
  above the box. It reads from just below that match through the cursor's row. If it finds no match, it starts at the
  top of the screen. The card can therefore include conversation history or another agent's reply in the person's line.
- Everything else the box shows goes into the line as it shows, such as a mask like `****`, a hint in the default
  color, a hint or completion in color while the cursor shows in the box past its left text, text the CLI adds and a
  paste's placeholder like `[Pasted text #1 +20 lines]`; input the CLI does not show is not recorded.
- If another key reaches the CLI after the person presses Enter but before a frame shows the box empty, the card skips
  the submitted line and keeps showing the previous one. This can happen when the person keeps typing or selects an item
  from a menu that a slash command opens in place of the box. If the box still shows the same draft and no other key
  intervenes, pressing Enter again retries that draft. The card also skips a pending line if another agent or Facade
  Framework writes to the input after the person's last keystroke. If the key after Enter starts a new line, the card
  can miss that line too. It skips the new line if the box shows the same content at the next Enter as it did just
  before the first key of that line. If Enter arrives before a complete frame shows the last keystrokes, the card uses
  the frames after Enter for this comparison.

## Reference

### Rules

| ID | Rule (EARS, RFC 2119) | Implementation | Test | Status |
| --- | --- | --- | --- | --- |
| MSG-1 | WHEN an agent or Guest calls `send_message`, THE daemon MUST save the message in the recipient's inbox and return its address with `waiting_in_inbox` without waiting for delivery. | `framework/crates/daemon/src/access/mcp/message_tools.rs` `send_verified()`, `framework/crates/daemon/src/bus/delivery/mod.rs` `send_to_agent()` | `framework/tests/tests/mcp.rs` `mcp_5_11_msg_1_mcp_sends_acknowledge_the_inbox_and_reject_removed_arguments` | implemented |
| MSG-2 | WHEN `facade send` runs, THE Shell MUST wait for the save (no flag), the settlement (`-w`) or one linked reply (`-r`), and MUST print the receipt, the delivery receipt or the reply text. | `framework/crates/facade/src/commands.rs` `send()` | `framework/tests/tests/messages.rs` `dapi_23_msg_2_shell_17_shell_send_saves_behind_a_draft_and_waits_for_delivery_when_requested` | implemented |
| MSG-3 | IF message text is blank, over 8,000 characters or 540 lines, or holds a control character other than tab or a line break, THEN THE daemon, THE MCP tool and THE Shell MUST refuse it before it is kept. | `framework/crates/base/src/model/message.rs` `check_message_text()` | `framework/tests/tests/messages.rs` `msg_3_a_message_too_long_for_any_cli_is_refused_before_it_is_kept` | implemented |
| MSG-4 | WHEN a send carries a request ID its sender used for the same target within the hour, THE daemon MUST answer with the earlier message and MUST NOT keep another. | `framework/crates/daemon/src/bus/messages/mod.rs` `Deliveries::keep()` | `framework/tests/tests/reliability.rs` `a_send_repeated_by_its_request_id_answers_its_message_and_types_it_once`; `framework/crates/daemon/src/bus/messages/mod.rs` `a_repeated_request_gets_the_same_result_and_what_facade_saw` | implemented |
| MSG-5 | WHILE sends arrive on one relay connection, THE daemon MUST admit them and hand them to each typist in line order. | `framework/crates/daemon/src/bus/delivery/order.rs` `SendOrder` | `framework/tests/tests/takeover_messages.rs` `msg_5_relay_replays_sends_in_order` | implemented |
| MSG-6 | WHILE the caller's YOLO is off, THE daemon MUST refuse a send to an agent outside the caller's creation tree. | `framework/crates/daemon/src/network/lookup.rs` `Reach::reaches()`, `framework/crates/daemon/src/network/directory.rs` `local_target()` | `framework/tests/tests/yolo.rs` `an_agent_whose_run_has_yolo_off_reaches_only_its_creation_tree` | implemented |
| MSG-7 | IF the recipient has ended or its stop was accepted, THEN THE daemon MUST refuse the send with reason `ended` before saving it. | `framework/crates/daemon/src/network/lookup.rs` `OperationTarget::rejection()`; `framework/crates/daemon/src/bus/delivery/mod.rs` | `framework/tests/tests/messages.rs` `msg_7_11_12_a_message_is_typed_into_its_recipient_s_input_under_a_header_naming_its_sender` | implemented |
| MSG-8 | IF the sender is a custom program, THEN THE daemon MUST refuse its send; IF the recipient is one, THEN THE daemon MUST refuse an MCP send and MUST save a Shell send and fail it as `unsupported`. | `framework/crates/daemon/src/bus/delivery/mod.rs` `check_message_sender()`, `framework/crates/daemon/src/network/lookup.rs` `lookup_matches()` | `framework/tests/tests/messages_restart.rs` `msg_8_messages_and_what_became_of_them_outlive_their_daemon` | implemented |
| MSG-9 | WHEN a message is saved, THE recipient's daemon MUST number it from its own counter, MUST NOT reuse a number, and MUST delete the message after 30 days. | `framework/crates/daemon/src/records/store/messages.rs` `take_number()`, `framework/crates/daemon/src/bus/messages/inbox.rs` `expire()` | `framework/crates/daemon/src/bus/messages/mod.rs` `messages_older_than_30_days_are_deleted_and_numbers_go_on` | implemented |
| MSG-10 | THE daemon MUST record a message before it is typed, a paste before it is written and a read before it is answered. | `framework/crates/daemon/src/bus/messages/mod.rs` `post()`, `framework/crates/daemon/src/records/store/messages.rs` `begin_paste()` | `framework/crates/daemon/src/bus/messages/mod.rs` `every_change_is_in_the_store_when_its_call_returns` | implemented |
| MSG-11 | WHEN the typist starts a paste, THE daemon MUST use the fixed 0.0.2 heading. A message starts with `📨 Message mN from <sender>` and includes its `· in reply to` reference when present, followed on the next line by the text. A notice starts with `🔔 Facade (cannot reply) ·`. | `framework/crates/daemon/src/bus/delivery/mod.rs` `message_text()` | `framework/tests/tests/messages.rs` `msg_7_11_12_a_message_is_typed_into_its_recipient_s_input_under_a_header_naming_its_sender`, `msg_11_13_shell_receives_only_the_first_linked_reply_from_the_managed_recipient`, `framework/tests/tests/messages_restart.rs` `msg_11_41_recovery_leaves_a_draft_with_the_0_0_3_header_alone` | implemented |
| MSG-12 | WHEN an agent-to-agent send names `reply_to`, THE daemon MUST require it in the sender's inbox and from the addressed agent, and MUST refuse a plain Shell message or a notice. WHEN the original waits for a Shell reply, MSG-13 applies. | `framework/crates/daemon/src/bus/delivery/mod.rs` `original_reply()` | `framework/tests/tests/messages.rs` `msg_7_11_12_a_message_is_typed_into_its_recipient_s_input_under_a_header_naming_its_sender` | implemented |
| MSG-13 | WHEN an agent sends to a command-reply address, THE daemon MUST accept it only from the original recipient with the original as `reply_to`, MUST hand the first reply to the waiting command and MUST NOT type it. | `framework/crates/daemon/src/bus/delivery/mod.rs` `send_command_reply()`, `framework/crates/daemon/src/bus/command_replies.rs` `accept()` | `framework/tests/tests/messages.rs` `msg_11_13_shell_receives_only_the_first_linked_reply_from_the_managed_recipient` | implemented |
| MSG-14 | WHILE a `facade send -r` waits, THE daemon MUST end the reply wait at the delivery deadline's instant. | `framework/crates/daemon/src/bus/delivery/mod.rs` `finish_command_send()` | `framework/tests/tests/messages.rs` `msg_14_a_guest_can_answer_shell_and_a_late_reply_exceeds_the_same_delivery_and_reply_budget` | implemented |
| MSG-15 | WHERE the recipient is a Guest, THE daemon MUST NOT type the message and MUST keep it until a read takes it or its deadline passes. | `framework/crates/daemon/src/bus/delivery/mod.rs` `send_to_agent()` | `framework/tests/tests/guests.rs` `a_guest_waits_for_the_reply_to_its_message` | implemented |
| MSG-16 | WHEN `read_messages` returns unread messages whose paste has not begun, THE daemon MUST mark them `read_by_recipient`, and THE typist MUST NOT type them. WHILE a paste is pending THE daemon MUST exclude it from reads, including `last`. WHEN delivery succeeds it MUST include the message in history. | `framework/crates/daemon/src/bus/messages/inbox.rs` `deliver_read()` | `framework/tests/tests/messages.rs` `msg_16_a_read_delivers_a_waiting_message_so_it_is_never_typed`, `msg_16_last_excludes_a_paste_until_terminal_delivery` | implemented |
| MSG-17 | IF a managed agent whose CLI has a rule calls `read_messages` with `timeout_seconds` above 0, THEN THE daemon MUST refuse it as `unsupported` without reading the inbox. | `framework/crates/daemon/src/access/mcp/verified_tools.rs` `read()` | `framework/crates/daemon/src/access/mcp/lines.rs` `a_timed_read_is_refused_only_with_terminal_message_delivery` | implemented |
| MSG-18 | THE daemon MUST set the delivery deadline 29.5 s after the save for an Inbox send, and to the remaining budget, at most 300 s, less three 250 ms graces for a Shell `-w` or `-r` send, and MUST move it only as MSG-55 says. | `framework/crates/daemon/src/bus/delivery/mod.rs` `terminal_send_window()`, `framework/crates/daemon/src/bus/messages/outcome.rs` `Due::now()` | `framework/crates/daemon/src/bus/messages/mod.rs` `a_delivery_s_deadline_is_what_is_left_of_its_send_at_most_29_5_seconds` | implemented |
| MSG-19 | IF the paste has not begun one 250 ms grace after the deadline, THEN THE daemon MUST fail the message as `timeout` with nothing typed and withdraw it. | `framework/crates/daemon/src/bus/messages/settle.rs` `settle_by_deadline()`, `withdraws()` | `framework/crates/daemon/src/bus/messages/mod.rs` `a_message_nobody_settled_by_its_deadline_fails_as_timeout` | implemented |
| MSG-20 | IF the paste began and no outcome arrives by the deadline, as MSG-55 moved it, THEN THE daemon MUST fail the message as `submission_unconfirmed` after two 250 ms graces. | `framework/crates/daemon/src/bus/messages/settle.rs` `settle_by_deadline()` | `framework/crates/daemon/src/bus/messages/mod.rs` `a_send_whose_typist_never_answers_settles_after_the_deadline_and_two_graces`, `msg_55_a_send_waits_for_the_deadline_its_typist_moved` | implemented |
| MSG-21 | WHEN a send's call is cancelled before its paste begins, THE daemon MUST withdraw the message and keep nothing of it; IF the paste began, THEN THE daemon MUST continue the delivery. | `framework/crates/daemon/src/bus/messages/mod.rs` `Messages::withdraw()` | `framework/tests/tests/reliability.rs` `a_cancelled_send_whose_paste_has_not_begun_is_withdrawn_and_kept_nowhere` | implemented |
| MSG-22 | THE daemon MUST NOT withdraw a notice, and MUST keep an unsubmitted notice readable by `read_messages`. | `framework/crates/daemon/src/bus/messages/settle.rs` `settle_open()`, `framework/crates/daemon/src/records/store/messages.rs` `UNSUBMITTED_NOTICE` | `framework/tests/tests/notices.rs` `a_notice_that_expires_before_its_paste_can_still_be_read_once` | implemented |
| MSG-23 | WHEN an Inbox send by an agent or Guest settles as a failure, THE daemon MUST send the sender a failed-send notice. | `framework/crates/daemon/src/bus/mod.rs` `report_send_failure()` | `framework/tests/tests/notices.rs` `an_inbox_send_failure_reaches_the_managed_senders_inbox` | implemented |
| MSG-24 | WHILE an agent started by an agent or Guest stays Waiting for you with a known kind, or with any kind while its start prompt is still to be typed, or in Error, for 30 s, THE daemon MUST send the creator one notice per incident. | `framework/crates/daemon/src/bus/notices.rs` `watch_incidents()`, `report_incident()`, `framework/crates/kernel/src/runtime/agent/actor/report.rs` `record_state()` | `framework/tests/tests/states.rs` `a_child_waiting_for_30_seconds_is_reported_once_with_actions`, `framework/tests/tests/notices.rs` `a_child_at_a_menu_of_no_kind_before_its_first_prompt_is_reported_once_and_keeps_the_prompt` | implemented |
| MSG-25 | WHEN an agent started by an agent or Guest ends and its exit is saved, THE daemon MUST send the creator an Ended notice unless the creator stopped it. | `framework/crates/daemon/src/control/runs.rs` `save_exit()`, `framework/crates/daemon/src/bus/notices.rs` `creator_end_notice()` | `framework/tests/tests/notices.rs` `a_creator_stop_is_silent_and_another_agents_stop_reports_the_end_once`; `framework/crates/daemon/src/control/runs.rs` `a_run_is_held_until_the_store_takes_its_exit`, `msg_25_life_31_an_exit_after_the_actor_stopped_by_itself_reaches_the_creator` | implemented |
| MSG-26 | WHEN a start prompt from an agent or Guest fails, THE daemon MUST write a start result for the starter in the same transaction. | `framework/crates/daemon/src/bus/messages/settle.rs` `result_message()` | `framework/tests/tests/prompts.rs` `a_prompt_whose_agent_ends_first_gets_a_result_saying_so` | implemented |
| MSG-27 | IF a notice for another machine cannot be routed, THEN THE daemon MUST log it and MUST NOT retry or keep it. | `framework/crates/daemon/src/bus/notices.rs` `log_notice_error()`; `framework/crates/daemon/src/bus/delivery/mod.rs` `routed_call()` | `framework/tests/tests/machines_sessions.rs` `msg_27_net_32_a_one_way_notice_without_a_connection_is_dropped_and_logged_once` | implemented |
| MSG-28 | THE typist MUST send the start prompt first and then one message at a time in number order, and MUST NOT begin a message while the CLI has shown or reported no state within its start window. | `framework/crates/kernel/src/runtime/agent/typist/mod.rs` `advance_delivery()`; `framework/crates/kernel/src/runtime/agent/actor/start.rs` `starting()`; `framework/crates/kernel/src/runtime/agent/state.rs` `StateTracker::cli_starting()` | `framework/tests/tests/messages.rs` `msg_28_messages_and_a_person_s_lines_go_in_one_at_a_time`; `framework/crates/kernel/src/runtime/agent/state.rs` `msg_28_a_cli_is_starting_until_it_shows_a_state_whatever_its_tools` | implemented |
| MSG-29 | THE daemon MUST NOT type into or erase text that the message box shows, and MUST fail a message held by it as `input_draft` with nothing typed. It MUST NOT begin a message until 2.5 seconds after the person's last key went on to the CLI. | `framework/crates/kernel/src/runtime/agent/typist/posting.rs` `begin()`, `post()`, `land()`, `framework/crates/kernel/src/interface/input_box.rs` `Shape::content()`, `text_on_other_rows()` | `framework/crates/kernel/src/runtime/agent/typist/mod.rs` `msg_29_a_stored_box_with_text_holds_the_message`, `msg_29_a_symbol_beside_text_is_taken_back_and_the_message_waits`, `msg_29_text_on_another_row_of_a_bordered_box_holds_the_message`, `framework/crates/kernel/src/runtime/agent/actor/keys.rs` `msg_29_keys_that_reach_the_box_before_the_first_character_hold_the_message`, `msg_29_opencode_takes_no_message_on_an_empty_line_of_a_draft`, `framework/crates/kernel/src/interface/input_box.rs` `msg_29_text_on_another_row_of_a_box_with_a_left_border_is_a_draft`, `framework/crates/kernel/src/interface/input_box.rs` `msg_29_the_cursor_tells_a_hint_from_text`, `msg_29_with_the_cursor_hidden_a_box_shows_only_whether_it_holds_text` | implemented |
| MSG-30 | WHILE a native wait, a recognized dialog or a screen that the rule's status patterns read as blocked is present, THE daemon MUST NOT deliver. After withdrawal it MUST require a complete ordinary frame. WHEN a native wait ends with a complete ordinary frame already on screen, THE daemon MUST release the person's keys immediately and MUST wait up to 200 ms for a fresh frame before resuming automatic input. WHEN a question opens, THE daemon MUST immediately forward the keys held for the paste. IF the question appears between the symbol and the first write of the body, even briefly within one read, THEN THE typist MUST report `interaction_after_write`. IF it interrupts the body between writes, THEN THE typist MUST report `submission_unconfirmed`. WHILE a question remains open after the paste, THE typist MUST withhold Enter. IF a question appears after Enter and before confirmation, THEN THE typist MUST report `interaction_after_write`. | `framework/crates/kernel/src/interface/reading.rs` `read_wait()`, `framework/crates/kernel/src/runtime/agent/typist/input_gate.rs` `InputGate::frame()`, `framework/crates/kernel/src/runtime/agent/actor/keys.rs` `paste_holds_keys()`, `framework/crates/kernel/src/runtime/agent/typist/posting.rs` `land()`, `submit()` | `framework/crates/kernel/src/runtime/agent/typist/input_gate.rs` `withdrawal_needs_an_ordinary_frame_in_that_order`, `a_complete_menu_blocks_even_without_native_reports`, `framework/crates/kernel/src/runtime/agent/actor/keys.rs` `msg_30_a_question_after_the_paste_holds_enter_and_gives_the_keys_back`, `framework/crates/kernel/src/runtime/agent/typist/mod.rs` `msg_30_a_dialog_after_a_write_holds_the_rest_of_the_message`, `framework/crates/kernel/src/runtime/agent/actor/output.rs` `msg_30_after_a_question_before_enter_the_box_rows_must_be_still`, `msg_30_controls_in_the_message_being_typed_read_as_a_dialog`, `msg_30_a_question_drawn_like_the_box_holds_enter`, `msg_30_a_menu_with_the_box_s_lower_edge_holds_enter`, `msg_30_a_blocked_screen_holds_delivery_until_the_composer_returns`, `msg_30_a_blocked_screen_revokes_an_offered_write_at_once`, `msg_30_a_wait_gone_within_one_read_still_ends_the_delivery`, `msg_30_a_blocked_screen_stops_the_rest_of_a_paste`, `msg_30_a_blocked_screen_is_read_anew_around_reports`, `msg_30_no_message_goes_into_a_cli_in_its_shell_mode`, `msg_30_no_message_goes_to_a_shell_command`, `msg_30_a_message_goes_once_the_person_s_command_has_ended`, `framework/crates/drivers/tests/reading.rs` `msg_30_a_shell_command_in_the_conversation_does_not_hold_delivery`, `framework/crates/drivers/src/devin/mod.rs` `msg_30_a_screen_its_status_patterns_read_as_blocked_is_a_wait`, `framework/crates/drivers/src/kiro-cli/mod.rs` `msg_30_a_screen_its_status_patterns_read_as_blocked_is_a_wait`, `framework/crates/drivers/src/muse/mod.rs` `msg_30_a_screen_its_status_patterns_read_as_blocked_is_a_wait`, `framework/crates/drivers/src/qoder/mod.rs` `msg_30_a_screen_its_status_patterns_read_as_blocked_is_a_wait` | implemented |
| MSG-33 | THE typist MUST begin a message only while the CLI is not starting, no dialog shows, 2.5 seconds have passed since the person's last key and the watched rows were still for 200 ms. It MUST write the symbol into a stored box that reads empty. It MAY write the symbol as a probe once per message if the stored box shows a possible hint, if the stored box is not visible or if no box has been stored. IF no stored box is visible and the cursor is visible in a box with a left border on every row, THEN THE typist MUST NOT probe if it detects draft text on another row of that box. It MAY probe again only if the previous probe for that message landed beside text and the same box now reads empty. WHEN the symbol appears beside text or outside a box, THE typist MUST retract it with one Backspace and MUST NOT write it again until the watched rows have changed since the retraction and the box reads empty. It MUST NOT write again a symbol that did not show, and MUST write the rest of the message once, after the symbol showed alone in an empty box. WHERE the CLI runs on Windows and its rule sets `typing.windows.drop_final_breaks` to `true`, THE typist MUST remove all trailing whitespace from a message if that whitespace includes a line break. | `framework/crates/kernel/src/runtime/agent/typist/posting.rs` `whole_view()`, `begin()`, `post()`, `land()`, `take_back()`, `framework/crates/kernel/src/runtime/agent/typist/mod.rs` `pasted_text()`, `framework/crates/kernel/src/runtime/agent/typist/plain_box.rs` `emptied()`, `framework/crates/kernel/src/interface/input_box.rs` `new_symbol()`, `Shape::find()`, `Shape::landing()`, `plain_landing()`, `hint_rows()`, `text_on_other_rows()` | `framework/crates/kernel/src/runtime/agent/typist/mod.rs` `msg_33_a_message_waits_for_the_person_s_last_key_and_a_still_input`, `msg_33_a_first_message_goes_where_its_symbol_shows_alone_between_steady_rows`, `msg_33_a_symbol_still_to_go_stays_out_of_a_draft_and_a_dialog`, `msg_33_a_symbol_that_never_left_uses_up_no_probe`, `msg_33_a_reservation_that_cannot_be_released_writes_nothing`, `msg_33_an_older_symbol_allows_no_backspace`, `msg_33_a_message_goes_into_a_box_whose_prompt_changed`, `msg_33_a_symbol_that_never_shows_is_not_typed_again`, `msg_33_a_message_goes_without_its_final_line_breaks_where_its_rule_says_so`, `msg_33_a_symbol_beside_a_draft_goes_again_once_its_box_is_empty`, `msg_33_a_hint_without_color_after_a_draft_keeps_the_message_out`, `msg_33_a_draft_with_a_colored_first_line_takes_only_the_symbol_again`, `msg_33_a_draft_that_goes_while_its_symbol_is_taken_back_lets_the_message_in`, `msg_33_a_symbol_sent_with_its_draft_is_a_partial_write`, `msg_33_a_symbol_beside_a_draft_stays_out_of_its_empty_lines_and_other_boxes`, `msg_33_a_symbol_outside_a_box_takes_no_other_probe`, `msg_33_a_symbol_typed_over_half_a_frame_lands_by_the_last_whole_one`, `msg_33_an_input_on_the_last_row_is_compared_as_it_shows`, `msg_33_a_symbol_beside_a_draft_that_half_a_frame_hid_is_taken_back`, `framework/crates/kernel/src/runtime/agent/actor/keys.rs` `msg_33_a_draft_or_a_menu_drawn_first_keeps_the_first_character_out`, `msg_33_a_message_goes_into_a_box_whose_hint_wraps`, `framework/crates/kernel/src/interface/input_box.rs` `msg_33_an_old_symbol_is_not_new_because_the_text_around_it_changed`, `msg_33_a_new_symbol_is_found_beside_old_ones_with_the_cursor_hidden`, `msg_33_a_symbol_lands_in_a_known_empty_box_right_after_its_left_text`, `msg_33_a_symbol_with_no_box_to_compare_needs_a_bare_row_a_blank_before_it_and_steady_neighbors`, `msg_33_a_hint_that_wraps_goes_from_all_its_rows`, `msg_33_the_box_is_found_after_output_moves_it_down`, `msg_33_a_footer_under_the_blank_row_below_a_box_is_not_in_it`, `msg_33_empty_lines_do_not_end_a_box_with_a_border_on_every_row`, `msg_33_a_ticking_timer_and_a_narrower_window_keep_the_box`, `framework/crates/kernel/src/interface/input_box.rs` `msg_33_words_beside_a_box_with_a_left_border_are_not_its_text`, `msg_33_a_symbol_on_an_empty_line_of_a_draft_landed_beside_text`, `framework/crates/drivers/src/opencode/mod.rs` `msg_33_a_symbol_under_a_recorded_draft_lands_beside_text`, `framework/crates/kernel/src/runtime/agent/actor/delivery.rs` `msg_33_claude_s_hint_takes_a_probe_and_then_the_message`, `msg_33_a_symbol_typed_between_the_pieces_of_a_frame_gets_its_message`, `msg_33_a_cli_slow_to_draw_after_each_key_gets_its_message` | implemented |
| MSG-34 | THE typist MUST press Enter only once the box's rows changed after the paste and stayed still for 200 ms, no dialog shows, a CLI that reads console input records had the transfer estimate, and the box has not lost the message (MSG-36). | `framework/crates/kernel/src/runtime/agent/typist/posting.rs` `submit()` | `framework/crates/kernel/src/runtime/agent/typist/mod.rs` `msg_36_enter_waits_for_the_paste_to_show_and_the_box_to_stand_still`, `framework/crates/kernel/src/runtime/agent/actor/delivery.rs` `msg_34_codex_gets_its_enter_over_a_wrapped_draft_without_paint`, `msg_34_codex_gets_no_enter_over_a_draft_a_person_edited`, `framework/crates/drivers/tests/input_box.rs` `msg_34_recorded_boxes_across_wraps_folds_and_scrolling` | implemented |
| MSG-35 | THE typist MUST confirm delivery only if the CLI, which was not reporting work at Enter, starts reporting work after it or a frame read after Enter shows the original box without the message. THE typist MUST treat the box as clear only when it is visible, reads as empty or as a possible hint, and either matches its contents before the first symbol exactly or contains neither the symbol nor any sequence of eight consecutive visible characters from the message. WHEN the typist confirms delivery, THE daemon MUST store the box. WHEN a new run starts, THE daemon MUST discard the stored box from the previous run. A display timeout MUST NOT confirm delivery. | `framework/crates/kernel/src/runtime/agent/typist/posting.rs` `confirm()`, `framework/crates/kernel/src/interface/input_box.rs` `Shape::cleared()`, `framework/crates/kernel/src/runtime/agent/actor/end.rs` `restart_screen()` | `framework/crates/kernel/src/runtime/agent/typist/mod.rs` `msg_35_only_work_reported_after_enter_or_the_box_shown_empty_after_it_confirms`, `framework/crates/kernel/src/interface/input_box.rs` `msg_35_a_tall_message_is_cleared_only_once_the_box_shows_without_it`, `msg_35_the_hint_the_box_showed_before_the_message_is_not_the_message`, `framework/crates/kernel/src/runtime/agent/actor/output.rs` `msg_35_the_hint_shown_before_a_message_confirms_it_while_the_cli_works`, `msg_35_a_new_run_forgets_the_box_of_the_run_before`, `framework/crates/kernel/src/runtime/agent/actor/delivery.rs` `msg_35_a_display_timeout_cannot_confirm_an_open_update`, `msg_35_a_persons_enter_does_not_supply_an_automatic_receipt` | implemented |
| MSG-36 | THE typist MUST send Enter at most once per automatic delivery and MUST NOT repeat the message body. IF the box is already clear under MSG-35 when Enter is due, THEN THE typist MUST NOT send Enter for that delivery, even if the message reappears. | `framework/crates/kernel/src/runtime/agent/typist/posting.rs` `submit()`, `without_message()` | `framework/crates/kernel/src/runtime/agent/typist/mod.rs` `msg_36_a_box_read_empty_before_enter_takes_no_enter`, `framework/crates/kernel/src/runtime/agent/actor/output.rs` `msg_36_a_box_read_empty_after_the_paste_takes_no_enter`, `msg_36_a_box_showing_only_a_hint_after_a_question_takes_no_enter`, `msg_36_a_message_folded_after_its_symbol_with_the_cursor_hidden_takes_its_enter`, `msg_36_opencode_takes_a_message_that_ends_in_line_breaks`, `framework/crates/kernel/src/runtime/agent/actor/delivery.rs` `msg_36_codex_console_enters_only_after_a_frame_shows_the_paste` | implemented |
| MSG-37 | THE typist MUST report the actual writes and MUST preserve failed pastes except for the symbol in MSG-33. WHEN settling a message, THE typist MUST NOT settle a tool call whose write is still pending. After a completed Enter it MUST release the next delivery. | `framework/crates/kernel/src/runtime/agent/typist/posting.rs` `fail_batch()`, `framework/crates/kernel/src/runtime/agent/typist/mod.rs` `Typist::stalled()`, `Typist::paste_closer()`, `framework/crates/kernel/src/runtime/agent/terminal.rs` | `framework/crates/kernel/src/runtime/agent/terminal.rs` `msg_37_a_short_write_finishes_the_character_before_the_marker_and_keys`, `msg_37_omp_s_paste_cut_inside_a_record_closes_with_key_records`, `framework/crates/kernel/src/runtime/agent/actor/delivery.rs` `msg_37_an_omp_message_expiring_inside_a_record_closes_its_paste_with_key_records`, `framework/crates/kernel/src/runtime/agent/actor/output.rs` `msg_37_a_step_for_a_message_leaves_an_answer_on_its_way_to_its_call`, `msg_37_a_deadline_before_an_answer_s_write_leaves_the_answer_to_its_call`, `framework/crates/kernel/src/runtime/agent/typist/mod.rs` `msg_33_a_symbol_that_stays_after_its_backspace_is_a_partial_write` | implemented |
| MSG-38 | THE daemon MUST deliver while the agent is working and MUST hold delivery while the CLI is starting (MSG-28). WHEN an automatic write is pending, THE daemon MUST read all the output available on its first attempt at that write and MUST then check the input box again. IF the box can still accept the write, THEN THE daemon MUST NOT wait for later output. | `framework/crates/kernel/src/runtime/agent/actor/delivery.rs` `delivery_can_issue()`, `framework/crates/kernel/src/runtime/agent/actor/start.rs` `starting()`, `framework/crates/kernel/src/runtime/agent/terminal.rs` `ready_checked_input()`, `ready()` | `framework/tests/tests/providers.rs` `messages_of_every_size_reach_grok`, `framework/tests/tests/notices.rs` `codex_uses_enter_for_delivery_while_working`, `framework/crates/kernel/src/runtime/agent/actor/delivery.rs` `continuous_complete_composer_output_leaves_a_write_turn`, `msg_38_after_a_split_frame_the_symbol_does_not_wait_for_later_output`, `msg_38_after_a_split_frame_the_body_does_not_wait_for_later_output`, `msg_38_after_a_split_frame_enter_does_not_wait_for_later_output`, `framework/crates/kernel/src/runtime/agent/actor/output.rs` `msg_38_a_cli_that_keeps_drawing_does_not_hold_the_rest_of_a_message`, `framework/crates/kernel/src/runtime/agent/terminal.rs` `msg_38_each_part_of_a_message_waits_only_for_the_output_ready_at_first` | implemented |
| MSG-39 | THE daemon MUST treat attached and structured keys alike and MUST count every key but a terminal report for MSG-29 once it goes on to the CLI. It MUST hold attached keys during an automatic paste for at most the transfer estimate plus 2.7 seconds. A key of the person's that goes on to the CLI while a message is in the box, other than an answer to a question, MUST stop its automatic submission. THE daemon MUST check all CLI output available when it wrote the key and MUST count the key as an answer only if the question was still open at that point. An answer MUST NOT confirm delivery or replace the typist's Enter. IF the daemon sends two or more keys after the CLI last displays or reports the question but before the daemon sees it close, THEN THE typist MUST NOT press Enter unless the visible characters in the box match those of the entire message in order. | `framework/crates/kernel/src/runtime/agent/actor/keys.rs` `write_external_input()`, `paste_holds_keys()`, `framework/crates/kernel/src/runtime/agent/person.rs` `last_key()`, `framework/crates/kernel/src/runtime/agent/terminal.rs` `settle_draft_edits()`; `framework/crates/kernel/src/interface/input_box.rs` `Shape::holds_only()` | `framework/crates/kernel/src/runtime/agent/actor/keys.rs` `msg_39_a_key_in_the_same_packet_as_a_report_is_the_person_s_last_key`, `msg_39_an_edit_before_a_person_s_enter_ends_automatic_delivery`, `framework/crates/kernel/src/runtime/agent/actor/output.rs` `msg_39_an_enter_that_answers_a_question_leaves_the_message_its_own`, `msg_39_a_key_that_went_after_the_question_closed_stops_the_submission`, `msg_39_after_two_keys_for_one_question_the_box_tells`, `framework/tests/tests/messages.rs` `msg_39_a_key_during_a_waiting_send_goes_only_to_the_persons_draft` | implemented |
| MSG-41 | THE daemon MUST leave unfinished pastes unconfirmed on recovery and MUST use the box that the replaced daemon stored for the run. | `framework/crates/daemon/src/bus/messages/restart.rs`, `framework/crates/kernel/src/runtime/agent/typist/mod.rs` | `framework/tests/tests/messages_restart.rs` `msg_41_a_restart_leaves_the_entire_visible_message_alone`, `msg_41_a_draft_kept_across_a_crash_holds_the_next_message`, `framework/crates/kernel/src/runtime/agent/actor/keys.rs` `msg_41_a_damaged_or_missing_box_counts_as_none`, `msg_41_a_stored_box_counts_for_its_run_alone` | implemented |
| MSG-42 | WHEN a newer daemon takes over, THE daemon MUST settle a begun paste first, MUST NOT begin another, and MUST leave queued messages to the next daemon. THE outgoing daemon MUST immediately close a partially written paste before forwarding the person's keys, even if a question is open. | `framework/crates/daemon/src/records/lifecycle/takeover.rs` `hand_over()`, `framework/crates/kernel/src/runtime/agent/typist/mod.rs` `hold_pastes()`, `framework/crates/kernel/src/runtime/agent/terminal.rs` `close_paste()` | `framework/tests/tests/takeover_messages.rs` `msg_42_a_message_waiting_as_the_daemon_before_drains_is_typed_by_the_next_daemon_alone`, `framework/crates/kernel/src/runtime/agent/actor/output.rs` `msg_37_a_handover_closes_a_partly_written_paste_before_the_person_s_keys` | implemented |
| MSG-43 | WHEN a run is recovered, THE daemon MUST read its input from the screen its log replays, MUST close any incomplete frame at the end of the log if the terminal has no unread output, and MUST NOT count a run whose state is not known yet as starting. | `framework/crates/kernel/src/runtime/agent/actor/mod.rs` `begin()`, `framework/crates/kernel/src/runtime/agent/actor/start.rs` `starting()` | `framework/crates/kernel/src/runtime/agent/actor/end.rs` `msg_43_a_recovered_agent_s_input_reads_the_screen_it_recovers`, `msg_43_a_frame_whose_end_a_crash_lost_ends_with_the_log` | implemented |
| MSG-44 | WHEN the recipient is on another machine, THE sender's daemon MUST open the route without installing or upgrading and forward one `agent.send` naming the exact recipient, and THE recipient's daemon MUST save it in its own store. | `framework/crates/daemon/src/bus/delivery/mod.rs` `admit_send()`, `framework/crates/daemon/src/network/machines.rs` `Network::open_route()` | `framework/tests/tests/machines_agents.rs` `life_5_msg_44_two_machines_start_message_attach_and_stop_the_same_agent` | implemented |
| MSG-45 | IF a forward with a request ID ends with an unknown outcome, THEN THE sender's daemon MUST reopen the route and forward once more with the same request ID. | `framework/crates/daemon/src/bus/delivery/mod.rs` `admit_send()` | `framework/tests/tests/machines_messages.rs` `msg_45_net_21_a_cross_machine_send_replays_its_original_settlement_after_reconnect` | implemented |
| MSG-46 | WHILE a `facade send -r` to another machine waits, THE origin MUST hold its route, and THE recipient's machine MUST keep its end for up to 300 s after delivery. | `framework/crates/daemon/src/network/connections/mod.rs` `hold_route()`, `framework/crates/daemon/src/bus/result_waits.rs` `ResultWaits::keep()` | `framework/tests/tests/machines_sessions.rs` `msg_46_net_17_a_one_way_send_waiting_for_a_late_reply_keeps_its_session` | implemented |
| MSG-47 | WHEN a machine session's last work ends, THE daemon MUST keep the session open for 10 minutes on each end before closing it. | `framework/crates/daemon/src/network/activity.rs` `IDLE_DELAY` | `framework/crates/daemon/src/network/activity.rs` `a_session_stays_open_ten_minutes_after_its_last_work` | implemented |
| MSG-48 | THE daemon MUST decide the state in this order: Ended; blocked or error evidence; a question or menu; unavailable tools; Just finished; Working, held 2 s; Starting; Idle; Error (`not_ready`); Unknown. Tools that did not connect before their deadline to a CLI with a rule that has shown no state its rule recognizes MUST NOT count as unavailable tools in this order (START-46). WHEN a shell prompt marker (`OSC 133 ; A`) appears in the output of a custom program, THE daemon MUST clear any working or blocked state. WHEN the marker appears in the output of a CLI that Facade Framework started using that CLI's rule, THE daemon MUST leave the state unchanged. WHILE a CLI's state is read around its message input, THE reader MUST take a working line only from the input's edge or above it, a sign-in or approval cue only where no input shows, and each from any distance. WHEN the published state is Idle or Just finished and the decided state becomes Unknown, THE daemon MUST keep publishing the earlier state until the decided state changes or 2 s pass, and MUST NOT let that change any of its own decisions. After a person's keys from an attached terminal, until Facade next types into the CLI or a new run starts, the state last sent to clients also counts as the published state here, so a state decided after those keys and not yet sent, such as Working reported for an exit command, does not end the hold. | `framework/crates/kernel/src/runtime/agent/state.rs` `StateTracker::read()`, `take_event()`, `UnknownHold`; `framework/crates/kernel/src/runtime/agent/actor/report.rs` `record_state()`; `framework/crates/kernel/src/runtime/agent/actor/keys.rs` `take_keys()`; `framework/crates/kernel/src/runtime/agent/actor/delivery.rs` `type_next()`; `framework/crates/kernel/src/runtime/agent/mod.rs` `Shared::show()`; `framework/crates/kernel/src/interface/reading.rs` `composer_state()`, `input_edge()` | `framework/crates/kernel/src/runtime/agent/state.rs` `each_state_comes_before_the_ones_after_it`, `start_46_tools_that_miss_the_bound_of_a_cli_still_starting_leave_it_not_ready`, `msg_48_idle_or_just_done_outlasts_an_unknown_reading_by_two_seconds`, `msg_48_an_unknown_reading_after_any_other_state_is_published_at_once`, `msg_48_a_starting_cli_publishes_each_reading_as_it_is`, `msg_48_after_a_persons_keys_the_state_last_sent_counts_too`, `msg_48_a_shell_prompt_mark_ends_only_a_custom_programs_work`; `framework/crates/kernel/src/runtime/agent/actor/end.rs` `msg_48_claude_keeps_its_card_through_a_persons_exit`, `msg_48_claude_exiting_from_facade_typing_is_published_as_before`, `msg_48_facade_typing_after_a_persons_keys_compares_the_recorded_state_again`, `msg_48_a_typist_step_that_writes_nothing_is_not_facade_typing`, `msg_48_claude_working_on_a_persons_prompt_is_published`, `msg_48_an_idle_not_yet_sent_still_holds_after_a_persons_keys`; `framework/tests/tests/states.rs` `msg_48_a_cli_that_clears_its_screen_to_exit_shows_no_unknown`, `msg_48_a_screen_unreadable_for_over_two_seconds_is_unknown`; `framework/crates/kernel/src/interface/reading.rs` `msg_48_a_framed_input_shows_the_state_at_any_distance`, `msg_48_an_unframed_input_is_the_line_the_cursor_is_on` | implemented |
| MSG-49 | WHEN a turn ends while no viewer is attached and the run was asked something, THE daemon MUST show Just finished until a viewer attaches. | `framework/crates/kernel/src/runtime/agent/state.rs` `TurnProgress::advance()`, `framework/crates/kernel/src/runtime/agent/actor/viewers.rs` `add_viewer()` | `framework/tests/tests/states.rs` `a_turn_is_working_then_just_done_until_a_terminal_shows_the_agent` | implemented |
| MSG-50 | WHEN the state becomes Waiting for you or Error, THE daemon MUST publish it at once, and SHOULD coalesce other changes for 200 ms. | `framework/crates/kernel/src/runtime/agent/actor/report.rs` `publish_state()` | `framework/tests/tests/states.rs` `a_wait_for_the_person_is_published_at_once` | implemented |
| MSG-54 | WHEN a message that never went in fails, THE daemon MUST name the reason by what the box showed last: `input_draft` for text, `input_interaction` for a dialog, `input_unknown` for no box recognized and `timeout` for an empty box. WHEN the daemon settles a delivery, it MUST omit `seen`. WHEN it returns a delivery settled by an earlier daemon, it MUST preserve any stored `seen` value. THE daemon MUST log one warning per failed message with its sender, number, recipient and reason. WHERE the typist reports the failure, THE warning MUST also include the input reading and the CLI and, if available, the position in the recipient's screen log. | `framework/crates/kernel/src/runtime/agent/typist/posting.rs` `Seen::reason()`, `framework/crates/kernel/src/runtime/agent/typist/mod.rs` `FailureNote::line()`, `framework/crates/kernel/src/runtime/agent/actor/delivery.rs` `log_failed_deliveries()`, `framework/crates/daemon/src/bus/messages/settle.rs` `Deliveries::settle_open()` | `framework/crates/kernel/src/runtime/agent/typist/mod.rs` `msg_54_a_dialog_being_answered_at_the_deadline_is_reported`, `framework/crates/kernel/src/runtime/agent/actor/delivery.rs` `msg_54_no_screen_and_an_open_update_report_an_unknown_input`, `codex_on_windows_line_break_is_never_recorded_as_delivered`, `framework/tests/tests/messages.rs` `msg_54_a_suspended_paste_reports_why_it_holds_delivery` | implemented |
| MSG-55 | WHEN a paste begins, THE typist MUST allow the transfer estimate plus 29.5 seconds, capped at 300 seconds. It MUST NOT extend the deadline on redraws. | `framework/crates/daemon/src/bus/messages/handle.rs` `begin_paste()`, `framework/crates/kernel/src/runtime/agent/typist/mod.rs` `Batch::new()` | `framework/crates/kernel/src/runtime/agent/typist/mod.rs` `msg_55_transfer_estimate_moves_the_deadline_once_and_never_past_the_ceiling` | implemented |
| MSG-56 | THE actor MUST take the text of a person's line from what the message box shows of it (MSG-60) and MUST NOT take it from the keys or from outside the box. | `framework/crates/kernel/src/runtime/agent/card.rs` `CardReader::enter()`, `CardReader::frame()` | `framework/crates/kernel/src/runtime/agent/actor/enter.rs` `a_paste_after_a_cursor_move_is_not_read_as_after_the_line`, `msg_58_keys_no_box_showed_are_not_said` | implemented |
| MSG-57 | IF the draft changes after Enter, THEN THE typist MUST NOT repeat Enter, erase or rewrite it. | `framework/crates/kernel/src/runtime/agent/typist/posting.rs` `confirm()` | `framework/crates/kernel/src/runtime/agent/typist/mod.rs` `msg_57_a_changed_draft_is_left_alone` | implemented |
| MSG-58 | WHEN another Enter of the person's goes on with no key since, THE actor MUST go on over a line the CLI has not taken. WHEN a person's Enter, in any encoding, goes on and no recognized dialog or menu shows, THE actor MUST take the line the box shows in the last complete frame, or, WHERE no complete frame was drawn after their last key, what it shows after the Enter, and MUST say it at the first frame after the Enter that shows the box empty, within four seconds of the Enter. It MUST take none WHERE no key of the person's own went on since their last Enter outside a dialog or menu, the box in that frame shows what it showed before the line's first key, reads empty or is not found, or the Enter sends a message's paste left in the input, and MUST end a line unsaid at any other key after its Enter, a message's paste, a tool's or a start's write, the end of the person's input or a new run. | `framework/crates/kernel/src/runtime/agent/actor/keys.rs` `external_keys()`, `framework/crates/kernel/src/runtime/agent/actor/enter.rs` `follow_held_enter()`, `card_entered()`, `keys_follow_enter()`, `framework/crates/kernel/src/runtime/agent/enter.rs` `TypedLine::entered()`, `TypedLine::saw()`, `TypedLine::follow()`, `framework/crates/kernel/src/runtime/agent/card.rs` `CardReader::enter()`, `CardReader::frame()`, `CardReader::end_line()` | `framework/crates/kernel/src/runtime/agent/actor/enter.rs` `devin_on_macos_says_a_line_entered_before_it_drew_it`, `a_line_drawn_while_a_report_comes_in_two_parts_is_said`, `a_line_hidden_before_4_seconds_pass_is_not_kept_for_the_next_line`, `msg_58_keys_no_box_showed_are_not_said`, `msg_58_text_a_tool_types_starts_no_line`, `msg_58_an_enter_that_sends_a_message_left_in_the_box_says_no_line`, `msg_58_a_menu_after_a_late_enter_gives_the_line_no_text`, `msg_58_the_first_empty_box_after_the_enter_ends_the_line`, `msg_58_a_frame_with_no_box_does_not_show_the_line_taken`, `msg_58_an_enter_the_cli_ignores_says_nothing_where_only_another_row_changes`, `msg_58_a_key_after_the_enter_ends_the_line`, `msg_58_a_late_line_ends_at_the_empty_box_its_ctrl_c_drew`, `msg_58_a_line_that_ends_in_a_backslash_is_said_once_the_box_empties`, `msg_58_an_enter_that_leaves_the_line_in_the_box_says_nothing`, `msg_58_an_enter_in_each_encoding_ends_the_line`, `msg_58_a_key_in_the_enter_s_write_ends_its_line`, `msg_58_another_enter_in_any_encoding_goes_on_over_the_line_the_cli_did_not_take`, `msg_58_an_enter_after_a_frame_with_no_box_takes_no_line`, `msg_58_a_key_after_an_enter_in_one_write_starts_another_line`, `framework/crates/kernel/src/runtime/agent/enter.rs` `msg_58_the_first_empty_box_says_the_line_once`, `msg_58_a_line_past_its_deadline_waits_only_while_the_box_shows_it`, `msg_58_a_delivery_ends_the_line_and_a_lone_escape_keeps_it`, `msg_58_a_line_drawn_after_its_enter_is_said_as_drawn`, `framework/crates/kernel/src/runtime/agent/card.rs` `msg_58_an_enter_takes_the_line_only_where_a_key_changed_the_box`, `msg_58_a_key_that_changed_only_the_end_of_a_long_line_counts`, `msg_58_an_enter_takes_no_line_after_a_frame_with_no_box` | implemented |
| MSG-59 | WHEN a control of the CLI rule's dialogs matches, THE reader MUST report a menu, keeping any more specific wait kind. It MUST consider complete multi-key filter controls throughout the screen. WHILE no message input is visible, THE reader MUST recognize a fixed sign-in notice anywhere on the screen. WHILE the message input is visible, THE reader MUST recognize the notice only in the block of nonblank rows immediately above the input or in the area below the input's frame. A miss MUST NOT authorize a write. | `framework/crates/kernel/src/interface/reading.rs` `read_wait()`, `beside_input()`, `control_row()` | `framework/crates/drivers/tests/reading.rs` `msg_59_replay_dialogs_and_ordinary_screens`, `framework/crates/drivers/src/claude/mod.rs` and `framework/crates/drivers/src/copilot/mod.rs` `msg_59_its_sign_in_notice_counts_beside_the_input_and_a_quote_does_not`, `framework/crates/kernel/src/runtime/agent/actor/output.rs` `msg_30_controls_in_the_message_being_typed_read_as_a_dialog` | implemented |
| MSG-60 | THE actor MUST read the person's line in each complete frame that no synchronized update may still change, from the stored box, else the learned one, without its left text, edges, dim text and, unless the cursor shows in the box past its left text, colored text. It MUST go on from a row the terminal wrapped at the next row's first column, join a row whose text reaches the box's right edge to the next with nothing between them and other rows with a space, and keep at most 256 code points, ending a longer line with `…`; WHILE the box's start is off the screen, it MUST keep what the box showed last with its start and end it with `…`; it MUST begin with `…` a line whose start never showed and leave out the spaces and edges that start each of its rows. | `framework/crates/kernel/src/interface/input_box.rs` `Shape::card_read()`, `Shape::card_line()`, `framework/crates/kernel/src/runtime/agent/card.rs` `Shown::see()`, `framework/crates/kernel/src/runtime/agent/actor/output.rs` `feed_cli_output()`, `end_sync()`, `framework/crates/kernel/src/runtime/agent/actor/enter.rs` `card_follow_frame()` | `framework/crates/drivers/tests/input_box.rs` `msg_60_61_the_recorded_screens_read_as_typed_in_a_learned_box`, `framework/crates/kernel/src/interface/input_box.rs` `msg_60_a_row_the_terminal_wrapped_goes_on_from_its_first_column`, `msg_60_rows_under_the_first_keep_text_before_its_column`, `msg_60_a_row_joins_the_next_directly_only_where_it_reaches_the_last_column`, `framework/crates/kernel/src/runtime/agent/card.rs` `msg_60_the_card_keeps_the_first_256_characters_the_box_showed`, `msg_60_a_start_off_the_screen_leaves_what_the_box_showed_with_it`, `framework/crates/kernel/src/runtime/agent/actor/enter.rs` `msg_60_a_long_line_is_said_as_its_first_256_characters`, `msg_60_an_update_past_its_deadline_is_not_read_until_it_ends`, `msg_60_a_box_whose_upper_edge_changed_is_read_from_the_screen_s_top` | implemented |
| MSG-61 | WHILE no message stored the box, THE actor MUST learn it once, from the frame before the first key of the person's own in a line and a later frame before the line ends, within four seconds of that key: WHERE the later frame shows the cursor, the cursor's row once it differs, else the only row they show differently, below the screen's top row, whose left text holds no letter or digit. WHEN a new run starts, THE actor MUST discard the box it learned from the person's typing in the previous run. | `framework/crates/kernel/src/interface/input_box.rs` `Shape::typed()`, `framework/crates/kernel/src/runtime/agent/card.rs` `CardReader::start()`, `CardReader::frame()`, `framework/crates/kernel/src/runtime/agent/actor/end.rs` `restart_screen()` | `framework/crates/drivers/tests/input_box.rs` `msg_60_61_the_recorded_screens_read_as_typed_in_a_learned_box`, `framework/crates/kernel/src/interface/input_box.rs` `msg_61_a_box_is_learned_from_the_cursor_s_row_once_it_changes`, `framework/crates/kernel/src/runtime/agent/actor/enter.rs` `msg_60_a_long_line_is_said_as_its_first_256_characters`, `msg_61_a_box_is_learned_from_the_cursor_s_row_not_from_output_that_changed_first`, `msg_61_a_new_run_learns_its_box_anew` | implemented |

### Invariants

- Each body is written at most once. A typist and a read never both take it
  (`framework/crates/daemon/src/bus/messages/mod.rs` `a_typist_and_a_read_never_both_take_a_message`).
- A machine never gives a message number twice (`framework/tests/tests/messages_restart.rs`
  `message_numbers_are_never_given_twice_across_daemons`).
- Every delivery fact is in the store before it is acted on (`framework/crates/daemon/src/bus/messages/mod.rs` module doc).
- A restart never lengthens a deadline (`framework/crates/daemon/src/bus/messages/restart.rs` `time_left()`).
- Text that the message box shows, also what an unfinished automatic paste left there, prevents a new paste (MSG-29, MSG-37).
- A restart settles every unfinished paste for a running recipient without submitting it (MSG-41).
- Notices are never withdrawn (`framework/crates/daemon/src/bus/messages/settle.rs` `settle_open()`).

### Change guide

- Sending and storing: `framework/crates/daemon/src/bus/delivery/mod.rs`, `framework/crates/daemon/src/bus/messages/`,
  `framework/crates/daemon/src/records/store/messages.rs`, `framework/crates/daemon/src/bus/command_replies.rs`. MCP tools:
  `framework/crates/daemon/src/access/mcp/message_tools.rs`, `framework/crates/daemon/src/access/mcp/verified_tools.rs`; their
  descriptions in `framework/crates/base/src/texts/tools.json` and `framework/crates/base/src/texts/instructions.rs`.
  Shell: `framework/crates/facade/src/arguments.rs`, `framework/crates/facade/src/commands.rs`,
  `framework/crates/facade/src/help.rs`, `framework/crates/facade/src/errors.rs`.
- Typing: `framework/crates/kernel/src/runtime/agent/typist/mod.rs`,
  `framework/crates/kernel/src/runtime/agent/typist/posting.rs`, `framework/crates/kernel/src/interface/typing.rs`,
  `framework/crates/kernel/src/runtime/agent/actor/`,
  `framework/crates/kernel/src/runtime/agent/typist/input_gate.rs`,
  `framework/crates/kernel/src/runtime/agent/person.rs`, `framework/crates/kernel/src/runtime/agent/enter.rs`; screen
  checks in `framework/crates/kernel/src/interface/input_box.rs` and `framework/crates/kernel/src/interface/reading.rs`.
  A CLI's controls are in `reading.dialogs` of `framework/crates/drivers/src/<cli>/<cli>.json`.
- States and notices: `framework/crates/kernel/src/runtime/agent/state.rs`, `framework/crates/kernel/src/interface/reading.rs`,
  `framework/crates/drivers/src/<cli>/mod.rs`,
  `framework/crates/daemon/src/bus/notices.rs`, `framework/crates/base/src/model/message.rs`.
- Across machines: `framework/crates/daemon/src/network/directory.rs`, `framework/crates/daemon/src/network/machines.rs`,
  `framework/crates/daemon/src/network/activity.rs`, `framework/crates/daemon/src/bus/result_waits.rs`.
- Tests, from `framework/`: `cargo fmt --check`, `rustfmt --edition 2024 --check crates/drivers/src/*/mod.rs`,
  `cargo clippy --workspace --all-targets -- -D warnings`,
  `scripts/test-all.sh` (`docs/framework/quality/testing.md`). Focused suites:
  `framework/crates/drivers/tests/input_box.rs`, `framework/crates/drivers/tests/reading.rs`,
  `framework/tests/tests/messages.rs`, `framework/tests/tests/notices.rs`, `framework/tests/tests/guests.rs`,
  `framework/tests/tests/reliability.rs`, `framework/tests/tests/prompts.rs`, `framework/tests/tests/states.rs`,
  `framework/tests/tests/takeover_messages.rs`, `framework/tests/tests/machines_messages.rs`,
  `framework/tests/tests/messages_restart.rs`. Include a [recording](../../../CONTRIBUTING.md#adding-a-cli) when changing a CLI's dialog controls.
- Documents: `docs/framework/spec/interfaces/shell.md` and `docs/framework/spec/interfaces/mcp.md` (messages and tools), `docs/framework/islands/daemon.md`,
  `docs/framework/islands/drivers.md`, `docs/framework/spec/interfaces/daemon-api.md` (`agent.send`),
  `docs/framework/glossary.md`, the version's record in `docs/framework/changes/`, and this file.

### Pitfalls

Records in `docs/framework/changes/0.0.1.md` and `0.0.2.md`, with their commits:

- FW-101, Muse Code after a daemon restart or takeover (`be1f47d1c`): the 200 ms nudge ended before Muse redrew, so idle
  Muse agents took no messages. Recovery now nudges nothing: the next message's symbol makes the CLI draw (MSG-43).
- FW-103, Oh My Pi after a daemon restart or takeover (`28479902e`): the old hint reader could not
  locate the prediction. The box is now read from the replayed screen, and a hint takes a probe (MSG-33, MSG-43).
- FW-98, Pi and joined emoji (`6086d4c8a`, `bf1558674`): after one message with joined emoji, every later delivery
  failed.
- FW-89 and FW-97, Kiro's plain hints (`aaaec3256`, `b213f160b`, `e0b958694`, `d0ff6a99c`): messages failed as drafts
  when Kiro drew hints without color, and after turn output moved the input.
- FW-78 and FW-91, Qoder (`4217c8608`, `157ab7dbb`, `dc54fbee9`, `144988b21`): after a slow start every message failed
  as not empty, and a taken message could read unconfirmed.
- FW-81, model menus of Pi, Devin, Copilot, Oh My Pi, OpenCode and Qoder (`d8f0f2a3a`, `d520b5c35`, `8a21d5ba3`,
  `a5ab289a1`): an open model menu read as idle or unknown, so a message went into the menu. Some lists include a search
  field, so the initial character alone cannot protect them (MSG-59).
- FW-76, Claude Code not logged in (`0954dc47e`, `b213f160b`): the agent showed Idle and got a typed message.
- FW-104, Claude Code's first run (`eac4a3b4d`): menus without a wait kind gave the starter no notice.
- FW-25, MCP sending (`e4b8c65d0`, `98c36bc4c`): a managed sender could wait for a reply already routed to its terminal.
- FW-24, Codex and withdrawal (`46fc58375`, `b74b323ed`, `9c64705e1`): a clipped long paste stayed in the box and
  blocked the next messages.
- FW-100, replies after a reconnect (`08ed1ec22`): every reply from one machine timed out for about nine minutes.
- FW-111, an agent on a newer machine (`4c8e24136`): `facade send` to an agent on a newer build said only "No active
  agent or guest matches".
- Copilot tool search: deferred tools made later turns lose `send_message`
  (`framework/crates/drivers/src/copilot/launch.rs` `add_tools()` doc comment).

### Inconsistencies and open questions

| # | Current behavior (code) | Effect for a person | Options |
| --- | --- | --- | --- |
| 1 | A plain Shell send gets no failure report: only an agent caller's Inbox send is marked for a notice (`framework/crates/daemon/src/bus/delivery/mod.rs` `send_to_agent()`); the Shell prints `Saved …` and exits (`framework/crates/facade/src/commands.rs` `send()`). | A message that later fails is never reported. | Keep; hint at `-w`; show failures elsewhere; wait for delivery by default. |
| 2 | `-t` differs by mode: a plain send's deadline is 29.5 s from the save (`framework/crates/daemon/src/bus/delivery/mod.rs` `send_to_agent()`); `-w` and `-r` use the budget (`framework/crates/daemon/src/bus/delivery/mod.rs` `terminal_send_window()`). | A message can fail plain and succeed with `-w -t 120`. | Keep; let `-t` set a plain send's deadline; document it. |
| 3 | `-r` ends its reply wait at the delivery deadline; `-t` defaults to 30 (`framework/crates/daemon/src/bus/delivery/mod.rs` `finish_command_send()`, `framework/crates/facade/src/arguments.rs` `SendOperands`). | By default the agent must take and answer the message in about 29 s. | Keep (help says "Total time to wait"); a larger `-r` default; separate budgets. |
| 4 | A custom program: MCP sends are refused, a Shell send is saved and then fails as `unsupported` (`framework/crates/daemon/src/network/lookup.rs` `lookup_matches()`, `framework/crates/kernel/src/runtime/agent/typist/mod.rs` `advance_delivery()`). No test covers the Shell path. | The plain Shell receipt suggests a delivery that cannot happen. | Keep; refuse it in the Shell too; keep the receipt for `-w` only; add a test. |
| 5 | A remote Inbox send gets a fresh 29.5 s at the recipient after waking it (`framework/crates/daemon/src/bus/delivery/mod.rs` `admit_send()`, `send_to_agent()`); the tool says "Delivery has a 30-second deadline" (`framework/crates/base/src/texts/tools.json` `"send_message"`). | Up to about a minute from the call to a failure notice. | Keep; carry the original deadline; reword the tool text. |
| 6 | A managed agent's snapshot read takes pending messages so they are never typed (`framework/crates/daemon/src/records/store/messages.rs` `record_unstarted_reads()`), while the instructions present the tool as recovery (`framework/crates/base/src/texts/instructions.rs` `MANAGED`). | A message can reach the agent only as a tool result. | Keep; let managed reads return only failed or unsubmitted messages. |
| 7 | Waits of unknown kind notify nobody once the child's start prompt is typed (`framework/crates/daemon/src/bus/notices.rs` `report_incident()`, `framework/crates/base/src/model/agent.rs` `waiting_for()`); no menu of agy, kiro-cli, muse, omp, opencode or qoder names a `wait_kind`, and of Pi's only a question whose top border follows another rule does (`framework/crates/drivers/src/<cli>/<cli>.json`). FIXES row "Claude Code first run" records the owner's decision to type only Claude's two screens. | A child stuck in such a menu with no start prompt still to be typed shows Waiting for you, and its creator is not told. While its start prompt is still to be typed, its creator is told after 30 s, and the prompt stays queued rather than failing early. | Keep; give kinds to more recorded menus; notify unknown waits too. |
| 8 | Open: a child that exits before its first prompt is delivered may produce both a start result and an Ended notice (`framework/crates/daemon/src/bus/messages/settle.rs` `record_exit()`, `framework/crates/daemon/src/control/runs.rs` `save_exit()`). Not traced to a test. | Possibly two notices for one failure. | Confirm with a test; then keep or merge. |
| 9 | Ordinary replies and notices hold no route; sessions close 10 idle minutes after their last work (`framework/crates/daemon/src/network/activity.rs` `IDLE_DELAY`). Scenario tests run with a 30 s idle (`framework/tests/src/home.rs` `FACADE_TEST_SESSION_IDLE_MS`); only the constant's unit test covers 10 minutes. | Over a one-way connection, a reply after 10 idle minutes fails at the replier and a late notice is lost (`framework/crates/daemon/src/bus/notices.rs` `log_notice_error()`). | Keep; hold the route while a reply is expected; require `--bidirectional`; add a scenario test. |
| 10 | A bare ID or name queries every machine's records, even when a local agent matches (`framework/crates/daemon/src/network/directory.rs` `addressed_agent()`, `query_machine_states()`). | Extra latency and SSH traffic; a name can become ambiguous. | Keep; prefer a unique local match; query others only on a miss. |
| 11 | A send never upgrades the other machine (`framework/crates/daemon/src/network/machines.rs` `Network::open_route()`; test `framework/tests/tests/machines_versions.rs` `dapi_15_life_6_net_29_ovr_7_operations_on_an_older_machine_s_agent_do_not_upgrade_it`); a build that predates `wait_for` refuses the send (`framework/crates/facade/src/errors.rs` `send_failed()`). | Sends to a much older machine fail until something upgrades it. | Keep; say what upgrades it; upgrade on send. |
| 12 | Open: no reply exemption from reach was found (`framework/crates/daemon/src/network/lookup.rs` `Reach::reaches()`, `framework/crates/daemon/src/network/directory.rs` `local_target()`). A YOLO-off agent asked by a YOLO-on agent outside its tree probably cannot answer. No test. | The instructions tell it to reply. | Confirm; exempt replies; tell the agent. |
| 13 | `read_messages` rows carry no agent name (`framework/crates/daemon/src/access/mcp/inbox_page.rs` `view()`); the typed header does (`framework/crates/daemon/src/bus/delivery/mod.rs` `message_text()`). | A Guest sees `a3@devbox` where a managed agent sees `Nova (a3@devbox)`. | Keep; add the name. |
| 18 | A draft left at the deadline is not erased (MSG-37). | It holds later messages like any draft. | Keep: the text can be read and submitted by hand. |
| 21 | Open: Kiro offers "Type to steer · Ctrl+S to queue", Codex "tab to queue message", Devin "Guide Devin while it works"; Facade Framework always presses Enter (`framework/crates/kernel/src/runtime/agent/typist/mod.rs` `send_submission()`). | Codex steers. In a run on 2026-12-07 with Codex 0.174.0, Codex cut a model request short 29 times, each within half a second after a message reached it, and each turn went on to its end with that message in it. No message was lost. For the other CLIs this is not recorded. | Record each CLI's behavior. |
| 27 | agy, copilot, pi and omp read no state from the screen; with no OSC 7501 reports a run shows Error `not_ready` after 30 s (`framework/crates/kernel/src/runtime/agent/state.rs` `StateTracker::read()`). Oh My Pi has reported its state via OSC 7501 since version 18.8.7. Whether agy and copilot report is not recorded in code. | Wrong states if a build stops reporting, and messages wait for the start window to end (MSG-28). | Keep; add status rules; confirm with recordings. |
| 28 | Composer screen patterns give Working and Idle only until the first report (`framework/crates/kernel/src/runtime/agent/state.rs` `reads_screen()`). A sign-in, trust or permission screen they read as blocked still shows Waiting for you after it (MSG-30). | A CLI whose reports stop keeps its last reported state. | Keep. |
| 29 | Just finished is cleared only by a new viewer, not by `read_screen` (`framework/crates/kernel/src/runtime/agent/actor/viewers.rs` `add_viewer()`). | An agent whose result was read still shows Just finished. | Keep; clear on `read_screen` or a new message. |
| 30 | Unavailable tools show Error even mid-turn, and the creator is notified after 30 s (`framework/crates/kernel/src/runtime/agent/state.rs` `StateTracker::read()`). | A working agent can look broken. | Keep; Working with a tools warning. |
| 37 | The MCP interface (`docs/framework/spec/interfaces/mcp.md` MCP-11) and the tool text say 30 seconds; the deadline is 29.5 s from the save (`framework/crates/daemon/src/records/time_limits.rs` `DELIVERY_TIME`). | Small mismatch. | Keep; say 29.5 s. |
| 38 | Partly covered rules: MSG-8 (no test of the Shell path), MSG-12 (only a command-line original is tested), MSG-47 (only the constant is tested). | Regressions could pass the suite. | Add tests. |
