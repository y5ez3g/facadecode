# Messaging

Use [delivery outcomes](#delivery-outcomes) before retrying a send. See [deadlines](#which-clock-matters)
for a late reply, [input](#protecting-the-persons-input) for a stuck message and
[known limits](#not-done) for cases where the screen can mislead. The [rules](#rules) define MSG.

## Delivery outcomes

`waiting_in_inbox` confirms a save on the recipient's machine. A managed agent normally receives
a reply as input after its turn. Waiting for that reply inside `send_message` could keep the turn
open forever. A waiting read would compete with terminal delivery (MSG-1, MSG-17).

The Withdrawn column applies to messages. The daemon never withdraws a notice (MSG-22).

| Outcome | Meaning | Withdrawn |
| --- | --- | --- |
| `typed_into_input` | The CLI took the message (MSG-35) | no |
| `read_by_recipient` | `read_messages` returned the message (MSG-16) | no |
| `input_draft` | At the deadline, the typist's last view of the input box showed text (MSG-29, MSG-54) | if nothing was written |
| `input_interaction` | A dialog, sign-in prompt or question blocked delivery at the deadline (MSG-30, MSG-54) | if nothing was written |
| `input_unknown` | The typist did not recognize the input box, or the screen or terminal was not ready for a write | if nothing was written |
| `timeout` | The message timed out before it was read or fully typed. If the typist reported the timeout, its last view showed an empty input box (MSG-15, MSG-19, MSG-54) | if nothing was written |
| `submission_unconfirmed` | The paste began, but Facade Framework could not confirm that the CLI accepted the message (MSG-20, MSG-35) | no |
| `interaction_after_write` | A dialog or question opened after the typist began writing (MSG-30) | no |
| `ended` | The recipient ended, or its terminal stopped taking input, before delivery (MSG-7) | no |
| `unsupported` | The recipient is a custom program (MSG-8) | no |

**Before resending**, check the write evidence. A confirmed terminal submission can still be
queued inside the CLI. It says nothing about when the model will act. If the whole message and
Enter went through but confirmation is missing, Shell gives the Attach and screen commands.
Shell includes an observation after Enter only if an older daemon saved one (MSG-54).
Check `facade status AGENT` for the last input reading (SHELL-18).

A failed delivery is never retried automatically. `Not delivered` means a new send cannot duplicate
that delivery. With `Delivery unconfirmed` inspect the terminal and session first. If the result of
a request is unknown, preserve the original request ID, sender and recipient within the
one-hour repeat window (DAPI-28). Changing the text alone does not create
a distinct request. A forwarding retry with that identity is separate from sending another message.

## Rules

| ID | Rule |
| --- | --- |
| MSG-1 | WHEN an agent or Guest calls `send_message`, THE daemon MUST save the message in the recipient's inbox and return its address with `waiting_in_inbox` without waiting for delivery. |
| MSG-2 | WHEN `facade send` runs, THE Shell MUST wait for the save (no flag), the settlement (`-w`) or one linked reply (`-r`), and MUST print the receipt, the delivery receipt or the reply text. |
| MSG-3 | IF message text is blank, over 8,000 characters or 540 lines, or holds a control character other than tab or a line break, THEN THE daemon, THE MCP tool and THE Shell MUST refuse it before it is kept. |
| MSG-4 | Retired. See DAPI-28. |
| MSG-5 | WHILE sends arrive on one relay connection, THE daemon MUST admit them and hand them to each typist in line order. |
| MSG-6 | Retired. See SEC-8. |
| MSG-7 | IF the recipient has ended or its stop was accepted, THEN THE daemon MUST refuse the send with reason `ended` before saving it. |
| MSG-8 | IF the sender is a custom program, THEN THE daemon MUST refuse its send; IF the recipient is one, THEN THE daemon MUST refuse an MCP send and MUST save a Shell send and fail it as `unsupported`. |
| MSG-9 | WHEN a message is saved, THE recipient's daemon MUST number it from its own counter and MUST NOT reuse a number. |
| MSG-10 | THE daemon MUST save each message before acknowledging it or typing it. THE daemon MUST record the start of a paste before the typist writes any part of it to the terminal. WHEN a read delivers messages, THE daemon MUST record the delivery before returning the result. |
| MSG-11 | WHEN the typist starts a paste, THE daemon MUST use the fixed 0.0.2 heading. A message starts with `📨 Message mN from <sender>` and includes its `· in reply to` reference when present, followed on the next line by the text. A notice starts with `🔔`, followed by its text (MSG-23, LIFE-31). |
| MSG-12 | WHEN an agent-to-agent send names `reply_to`, THE daemon MUST require it in the sender's inbox and from the addressed agent, and MUST refuse a plain Shell message or a notice. WHEN the original waits for a Shell reply, MSG-13 applies. |
| MSG-13 | WHEN an agent sends a reply to a command-reply address, THE daemon MUST accept the reply only if the agent is the original recipient and `reply_to` identifies the original message. WHILE the command waits, THE daemon MUST pass the first valid reply to it. IF the daemon has already passed a reply to the command or the command is no longer waiting, THEN THE daemon MUST return `ended` for any valid reply unless it qualifies as a repeat under DAPI-28. THE daemon MUST NOT type any of these replies. |
| MSG-14 | WHILE a `facade send -r` waits, THE daemon MUST end the reply wait at the delivery deadline's instant. |
| MSG-15 | WHERE the recipient is a Guest, THE daemon MUST NOT type the message and MUST keep it until a read takes it or its deadline passes. |
| MSG-16 | WHEN `read_messages` returns unread messages whose paste has not begun, THE daemon MUST mark them `read_by_recipient`, and THE typist MUST NOT type them. WHILE a paste is pending THE daemon MUST exclude it from reads, including `last`. WHEN delivery succeeds it MUST include the message in history. |
| MSG-17 | IF a managed agent whose CLI has a rule calls `read_messages` with `timeout_seconds` above 0, THEN THE daemon MUST refuse it as `unsupported` without reading the inbox. |
| MSG-18 | THE daemon MUST set the delivery deadline 29.5 s after the save for an Inbox send, and to the remaining budget, at most 300 s, less three 250 ms graces for a Shell `-w` or `-r` send, and MUST move it only as MSG-55 says. |
| MSG-19 | IF the paste has not begun one 250 ms grace after the deadline, THEN THE daemon MUST fail the message as `timeout` with nothing typed and withdraw it. |
| MSG-20 | IF the paste began and no outcome arrives by the deadline, as MSG-55 moved it, THEN THE daemon MUST fail the message as `submission_unconfirmed` after two 250 ms graces. |
| MSG-21 | WHEN a send is cancelled before the paste begins, THE daemon MUST withdraw the message. IF the withdrawn send had a request ID, THEN THE daemon MUST keep only a receipt without the message text. Otherwise, THE daemon MUST keep no record of the withdrawn send. IF the paste began, THEN THE daemon MUST continue the delivery. |
| MSG-22 | THE daemon MUST NOT withdraw a notice, and MUST keep an unsubmitted notice readable by `read_messages`. |
| MSG-23 | WHEN a message from an agent or Guest, or the first prompt it gave a new agent, fails after the call that sent it returned, THE daemon MUST send the sender one notice, titled `Not delivered` or `Delivery unconfirmed`. THE title MUST be `Not delivered` only IF none of the text was typed, Enter was not pressed and the message can no longer be delivered. IF the message failed because the recipient ended and the sender is the recipient's creator, THEN THE daemon MUST NOT send this notice (LIFE-31). |
| MSG-24 | Retired. See LIFE-31. |
| MSG-25 | Retired. See LIFE-31. |
| MSG-26 | Retired. See MSG-23. |
| MSG-27 | Retired. See NET-32. |
| MSG-28 | THE typist MUST send the first prompt before any messages and MUST then send messages one at a time in number order. THE typist MUST NOT begin a message during the CLI's start window until the CLI has shown or reported a state. |
| MSG-29 | THE daemon MUST NOT type into or erase text that the message box shows, and MUST fail a message held by it as `input_draft` with nothing typed. It MUST NOT begin a message until 2.5 seconds after the person's last key went on to the CLI. |
| MSG-30 | WHILE a native wait, a recognized dialog or a screen that the rule's status patterns read as blocked is present, THE daemon MUST NOT deliver. After withdrawal it MUST require a complete ordinary frame. WHEN a native wait ends with a complete ordinary frame already on screen, THE daemon MUST release the person's keys immediately and MUST wait up to 200 ms for a fresh frame before resuming automatic input. WHEN a question opens, THE daemon MUST immediately forward the keys held for the paste. IF the question appears between the symbol and the first write of the body, even briefly within one read, THEN THE typist MUST report `interaction_after_write`. IF it interrupts the body between writes, THEN THE typist MUST report `submission_unconfirmed`. WHILE a question remains open after the paste, THE typist MUST withhold Enter. IF a question appears after Enter and before confirmation, THEN THE typist MUST report `interaction_after_write`. |
| MSG-31 | Retired. See MSG-33. |
| MSG-32 | Retired. See MSG-33. |
| MSG-33 | THE typist MUST begin a message only while the CLI is not starting, no dialog shows, 2.5 seconds have passed since the person's last key and the watched rows were still for 200 ms. THE typist MUST use the current, complete frame of the entire screen when asking the CLI's driver whether typing can begin. Until the frame is complete and the driver allows typing, THE typist MUST keep the message queued and MUST NOT reserve input for it. IF the driver specifies bytes that the CLI needs first, THEN THE typist MUST write those bytes once and MUST NOT write the symbol until the driver stops requesting them. It MUST write the symbol into a stored box that reads empty. It MAY write the symbol as a probe once per message if the stored box shows a possible hint, if the stored box is not visible or if no box has been stored. THE typist MUST read the input box in the pane containing the cursor. IF no stored box is visible, the cursor is visible and the typist detects draft text on another row of the same input box, THEN THE typist MUST NOT probe. It MAY probe again only if the previous probe for that message landed beside text and the same box now reads empty. WHEN the symbol appears beside text or outside a box, THE typist MUST retract it with one Backspace and MUST NOT write it again until the watched rows have changed since the retraction and the box reads empty. It MUST NOT write again a symbol that did not show, and MUST write the rest of the message once, after the symbol showed alone in an empty box. WHERE the CLI runs on Windows and its rule sets `typing.windows.drop_final_breaks` to `true`, THE typist MUST remove all trailing whitespace from a message if that whitespace includes a line break. |
| MSG-34 | THE typist MUST press Enter only once the box's rows changed after the paste and stayed still for 200 ms, or for the CLI's `typing.enter_ms` where that is longer, no dialog shows, a CLI that reads console input records had the transfer estimate, and the box has not lost the message (MSG-36). |
| MSG-35 | THE typist MUST confirm delivery only if the CLI, which was not reporting work at Enter, starts reporting work after it or a frame read after Enter shows the original box without the message. THE typist MUST treat the box as clear only when it is visible, reads as empty or as a possible hint, and either matches its contents before the first symbol exactly or contains neither the symbol nor any sequence of eight consecutive visible characters from the message. WHEN the typist confirms delivery, THE daemon MUST store the box. WHEN a new run starts, THE daemon MUST discard the stored box from the previous run. A display timeout MUST NOT confirm delivery. |
| MSG-36 | THE typist MUST send Enter at most once per automatic delivery and MUST NOT repeat the message body. IF the box is already clear under MSG-35 when Enter is due, THEN THE typist MUST NOT send Enter for that delivery, even if the message reappears. |
| MSG-37 | THE typist MUST report the actual writes and MUST preserve failed pastes except for the symbol in MSG-33. WHEN settling a message, THE typist MUST NOT settle a tool call whose write is still pending. After a completed Enter it MUST release the next delivery. |
| MSG-38 | THE daemon MUST deliver while the agent is working and MUST hold delivery while the CLI is starting (MSG-28). WHEN an automatic write is pending, THE daemon MUST read all the output available on its first attempt at that write and MUST then check the input box again. IF the box can still accept the write, THEN THE daemon MUST NOT wait for later output. |
| MSG-39 | THE daemon MUST treat attached and structured keys alike and MUST count every key but a terminal report for MSG-29 once it goes on to the CLI. It MUST hold attached keys during an automatic paste for at most the transfer estimate plus 2.7 seconds. A key of the person's that goes on to the CLI while a message is in the box, other than an answer to a question, MUST stop its automatic submission. THE daemon MUST check all CLI output available when it wrote the key and MUST count the key as an answer only if the question was still open at that point. An answer MUST NOT confirm delivery or replace the typist's Enter. IF the daemon sends two or more keys after the CLI last displays or reports the question but before the daemon sees it close, THEN THE typist MUST NOT press Enter unless the visible characters in the box match those of the entire message in order. |
| MSG-40 | Retired. See MSG-34. |
| MSG-41 | THE daemon MUST leave unfinished pastes unconfirmed on recovery and MUST use the box that the replaced daemon stored for the run. |
| MSG-42 | WHEN a newer daemon takes over, THE daemon MUST settle a begun paste first, MUST NOT begin another, and MUST leave queued messages to the next daemon. THE outgoing daemon MUST immediately close a partially written paste before forwarding the person's keys, even if a question is open. |
| MSG-43 | WHEN a run is recovered, THE daemon MUST read its input from the screen its log replays, MUST close any incomplete frame at the end of the log if the terminal has no unread output, and MUST NOT count a run whose state is not known yet as starting. |
| MSG-44 | WHEN the recipient is on another machine, THE sender's daemon MUST forward one `agent.send` request identifying the exact recipient, and THE recipient's daemon MUST save the message in its own store. |
| MSG-45 | IF a forward with a request ID ends with an unknown outcome, THEN THE sender's daemon MUST reopen the route and forward once more with the same request ID. |
| MSG-46 | Retired. See NET-18. |
| MSG-47 | Retired. See NET-18. |
| MSG-48 | THE daemon MUST decide the state in this order: Ended; blocked or error evidence; a question or menu; unavailable tools; Just finished; Working, held 2 s; Starting; Idle; Error (`not_ready`); Unknown. WHILE the daemon is answering a startup question under SEC-4, IT MUST publish Starting for that question (START-45) and MUST continue to block message delivery (MSG-30). WHEN a shell prompt marker (`OSC 133 ; A`) appears in the output of a custom program, THE daemon MUST clear any working or blocked state. WHEN the marker appears in the output of a CLI that Facade Framework started using that CLI's rule, THE daemon MUST leave the state unchanged. WHILE a CLI's state is read around its message input, THE reader MUST take a working line only from the input's edge or above it, a sign-in or approval cue only where no input shows, and each from any distance. WHEN the published state is Idle or Just finished and the decided state becomes Unknown, THE daemon MUST keep publishing the earlier state until the decided state changes or 2 s pass, and MUST NOT let that change any of its own decisions. After a person's keys from an attached terminal, until Facade next types into the CLI or a new run starts, the state last sent to clients also counts as the published state here, so a state decided after those keys and not yet sent, such as Working reported for an exit command, does not end the hold. |
| MSG-49 | WHEN a person presses Enter outside a question or menu, THE daemon MUST count that keystroke as a request in every supported encoding, even if the card shows no line. WHEN a turn ends while no viewer is attached and the run was asked something, THE daemon MUST show Just finished until a viewer attaches. |
| MSG-50 | Retired. See DAPI-19. |
| MSG-51 | Retired. See MSG-36 and MSG-38. |
| MSG-52 | Retired. No rule replaces it. |
| MSG-53 | Retired. See MSG-30, MSG-33 and MSG-59. |
| MSG-54 | WHEN a message that never went in fails, THE daemon MUST name the reason by what the box showed last: `input_draft` for text, `input_interaction` for a dialog, `input_unknown` for no box recognized and `timeout` for an empty box. WHEN the daemon settles a delivery, it MUST omit `seen`. WHEN it returns a delivery settled by an earlier daemon, it MUST preserve any stored `seen` value. THE daemon MUST log one warning per failed message with its sender, number, recipient and reason. WHERE the typist reports the failure, THE warning MUST also include the input reading and the CLI and, if available, the position in the recipient's screen log. |
| MSG-55 | WHEN a paste begins, THE typist MUST allow the transfer estimate plus 29.5 seconds, capped at 300 seconds. It MUST NOT extend the deadline on redraws. |
| MSG-56 | THE actor MUST take the text of a person's line from what the message box shows of it (MSG-60) and MUST NOT take it from the keys or from outside the box. |
| MSG-57 | IF the draft changes after Enter, THEN THE typist MUST NOT repeat Enter, erase or rewrite it. |
| MSG-58 | WHEN another Enter of the person's goes on with no key since, THE actor MUST go on over a line the CLI has not taken. WHEN a person's Enter, in any encoding, goes on and no recognized dialog or menu shows, THE actor MUST take the line the box shows in the last complete frame, or, WHERE no complete frame was drawn after their last key, what it shows after the Enter, and MUST say it at the first frame after the Enter that shows the box empty or, with the cursor right after the box's left text, text that does not start with the line, within four seconds of the Enter. After the Enter, it MUST NOT take the line's text from a frame where the cursor is right after the box's left text. It MUST take none WHERE no key of the person's own went on since their last Enter outside a dialog or menu, the box in that frame shows what it showed before the line's first key, reads empty or is not found, or the Enter sends a message's paste left in the input, and MUST end a line unsaid at any other key after its Enter, a message's paste, a tool's or a start's write, the end of the person's input or a new run. |
| MSG-59 | WHEN a control of the CLI rule's dialogs matches, THE reader MUST report a menu, keeping any more specific wait kind. It MUST consider complete multi-key filter controls throughout the screen. WHILE no message input is visible, THE reader MUST recognize a fixed sign-in notice anywhere on the screen. WHILE the message input is visible, THE reader MUST recognize the notice only in the block of nonblank rows immediately above the input or in the area below the input's frame. A miss MUST NOT authorize a write. |
| MSG-60 | THE actor MUST read the person's line in each complete frame that no synchronized update may still change, from the stored box, else the learned one, without its left text, edges and dim text. WHERE the cursor shows in the box past its left text or the box's start is off the screen, it MUST also leave out the text after the cursor if the box shows text before the cursor and all text after it, to the end of the box, is in colors other than the default that no text before it has, dim text not counted; elsewhere it MUST leave out colored text, but WHILE the cursor is hidden and the color of a hint seen just before a line's first key is known, only text in the last such color. It MUST go on from a row the terminal wrapped at the next row's first column, join a row whose text reaches the box's right edge to the next with nothing between them and other rows with a space, and keep at most 256 code points, ending a longer line with `…`; WHILE the box's start is off the screen, it MUST keep what the box showed last with its start and end it with `…`; it MUST begin with `…` a line whose start never showed and leave out the spaces and edges that start each of its rows. |
| MSG-61 | WHILE no delivery has stored the input box, THE actor MUST learn its location once by comparing the complete frame immediately before the person's first keystroke on a line with a later complete frame that shows a change. THE later frame MUST appear before the line ends and within four seconds of that keystroke. THE row used to locate the input MUST have changed. It MUST be below the top row and have an unchanged prefix containing no letters or digits. WHILE the cursor is hidden, other rows can have changed too only WHERE the earlier frame showed a hint at the cursor or each of them lies below that row and only lost dim or colored text. WHEN a new run starts, THE actor MUST discard the location it learned from the person's typing in the previous run. |

## Who can reply?

Numbers start at 1 in a new store. Pair the number with the machine that saved it. In the replying
agent's inbox `m42` and `#m42` identify the same message. Always use the original sender's address.
Replies obey the same reach restrictions as new sends, including the creation-tree limit with
YOLO off (SEC-8).

| Original sender | What the recipient gets |
| --- | --- |
| Named agent or Guest | The heading shows `Name (address)`. In `read_messages`, `from` is the address. Only command-line and Framework messages use `from_name`. |
| Plain or `-w` Shell send | `command line` with no reply address. Use `-w` for a delivery result. A plain send has no later failure notice. |
| `facade send -r` | `command line (cN@machine)`. N is the original inbox number on the replying agent's machine. Locally `cN` and `#cN` are equivalent. This address wins over an agent of the same name. |
| Notice | `facade`. A failed notice never generates another notice. Notices remain readable and cannot be replied to. |

The reply heading shows `· in reply to mK` when the original belongs to the reply recipient's
machine, otherwise `· in reply to mK@machine`. A command reply goes only to the waiting command.
For custom programs, only a Terminal client may request `allow_unsupported_receipt`. Shell does so.
Other callers get a refusal before save (MSG-8).

## Which clock matters?

| Clock | What can still happen after it ends? |
| --- | --- |
| Admission | MCP has up to 29.5 seconds to reach the destination including wake-up. A saved Inbox message gets a separate 29.5 seconds. A notice can arrive a minute or more after the call began. Plain Shell `-t` changes only the wait for save. |
| Shell settlement or reply | MSG-18 uses the remaining budget for `-w` and `-r`. Three 250 ms allowances leave room for settlement and reporting. A paste can outlast a local or forwarded wait. Even a remote cancellation then cannot withdraw it (DAPI-26). |
| Paste | From paste start allow at least the transfer estimate plus 29.5 seconds. Keep a later existing deadline, subject to the 300-second ceiling from paste start. Neither redraws nor keys buy more time. On restart, the saved deadline applies to messages still waiting to paste. If a paste began without a recorded outcome and the recipient is still running, report `submission_unconfirmed` (MSG-41). |

Withdrawal prevents late arrival. With a request ID, only a hidden receipt without the text remains.
The recipient's machine reports a failure. The sender's machine writes the notice and looks up the
recipient name in the current remote list. A missing entry, such as a departed Guest, leaves just
the address.

## Protecting the person's input

### What blocks a message?

A CLI at startup can echo 📨 before it accepts Enter (MSG-28). A tool connection
cannot establish readiness either. A first prompt waits for Idle or the startup
deadline and for questions to clear (START-42). A visible startup operation such as
Pi downloading a helper still blocks typing after a report or the end of the startup window.
Working, Idle, Just finished, Error and Unknown alone neither certify nor rule out safe input.

A question takes precedence over a draft. A blocked report, sign-in, trust or permission prompt
can block delivery before the card shows a wait. A later report can withdraw it. A driver can also
recognize idle input or completion in a fresh ordinary frame begun after the report. An unchanged
box, a title change or an update already in progress cannot do that. A visible dialog still blocks.
If a complete ordinary screen already exists at withdrawal, personal input resumes immediately.
Automatic input waits up to 200 ms for a fresh frame that updates the cursor row (MSG-30).

Only an eligible unattended launch may answer a startup question (SEC-4). A dialog match alone
cannot authorize any key. A menu that requires a selection and a hint needs both in one frame.
Complete list instructions and running shell controls count anywhere. Ordinary controls and the
end of wrapped list instructions count in the last six nonblank rows. A scrollbar alone is blank.
A wrap cannot join instructions across a visible input cursor. A quoted sign-in notice in the
conversation or a draft does not by itself identify the sign-in screen (MSG-59).

### What must stay still?

A key counts when it reaches the CLI, including an answer to a question. Focus reports and key
releases do not count. The 2.5-second pause gives the CLI time to draw the person's text. A slower
redraw can still let 📨 appear first. Screen evidence decides whether there is a draft.

| Before | Rows that must settle |
| --- | --- |
| The symbol | The visible stored box, otherwise the cursor row |
| The body or a retraction | The symbol row and the box |
| Enter | The box where the symbol landed, or all rows through the cursor if the top scrolled away |

Animated rows just outside the box do not reset the wait. Stillness counts from the last write.
At read boundaries, a redraw that restores the same contents can count as still only
if no wait or dialog intervened and the rows differed for less than half the
[quiet interval](../islands/kernel-agent.md#which-waits-change-together) in total.
The history spans `QUIET` (200 ms) and the cutoff is `QUIET / 2` (100 ms).
An open synchronized update still blocks writes after its display timeout. Once enabled
and then disabled, bracketed paste must return before delivery continues.

While a driver still requests the same preliminary bytes, only one report goes out. Another report requires
an intervening frame without the request. A persistent request can expire the message
without typing any of it. Attach and `type_text` remain usable while it waits.

### What can be removed or tried again?

- Only the message's own first symbol can probe the box. No test space, undo, unfolding or
  alternative queue key. A visible cursor past the prompt or on a later row can reveal even a
  spaces-only draft. Check adjacent aligned text on a blank line. A symbol can displace that
  text onto another row. A hidden cursor loses some of this evidence.
- Only a symbol accepted by the terminal counts as a probe. If a redraw or key blocks the
  pending write, the message can return to the queue with its original deadline once the recorded
  attempt is cleared. An accepted symbol that never appears gets neither Backspace nor a second
  attempt. At expiry it leaves submission unconfirmed.
- After 📨 appears, the body and Backspace must each wait for 200 ms of stillness. Retraction counts
  as a partial write until **all three** conditions hold. The new symbol has disappeared everywhere.
  The old row has returned or the same box is empty after the draft clears. The watched rows
  have settled for 200 ms. Only then is the message unwritten again. A draft cleared during
  retraction counts as the required change. Otherwise the rows must change afterward.
  The original deadline still applies (MSG-33).
- A remaining draft holds later messages. Once any body text goes through, it stays. An interrupt
  never authorizes completing the rest later. Finish a partial UTF-8 character and close an open
  bracketed paste when safe before releasing keys. On takeover the closing marker goes out at
  once, even during a question. An outstanding write without a receipt has unknown progress.

### What counts as one submission?

The symbol follows the terminal's paste mode. The body always has one pair of paste markers,
even when it takes multiple writes. Each further part requires the prior write receipt and a fresh input check.
Line breaks use carriage returns or the configured Windows key presses. Append a space when
the text ends in a visible character.
On Windows the final-break option in MSG-33 applies before that space. In `key_records` mode the
entire paste, including markers and line breaks, uses key-down records. Submission still uses carriage
return. In console mode allow transfer time per UTF-16 unit. A line break and a submission must stay
distinct.

Oh My Pi consumes key records directly on Windows. Plain carriage returns inside its paste could
otherwise arrive as Enter records and remain in the text.

Outside a paste, an attached Escape can begin a longer sequence. Allow 50 ms to distinguish it.
In either Windows key-record mode a lone Escape needs both down and up or the console can wait
for another key. A named Escape needs no delay. Preserve pasted text and longer sequences. Count
an incomplete sequence as one key after 2.5 seconds.

| Interruption | What the sender can rely on |
| --- | --- |
| A question takes held keys | Keep their order. Bound the hold by the delivery deadline as well as MSG-39. A key counts as an answer only if the question was still open when the daemon wrote the key. Another display or report of the question after a key identifies an answer. |
| An answer may have edited the message | Two or more keys since the last evidence of the question require a full visible match. A folded label or a partial match is insufficient. Otherwise Enter needs no specific echo beyond MSG-34 and MSG-36. |
| A question stays open after the body | No Enter while it remains open. At expiry report `submission_unconfirmed`. A tool answer can still fail independently if its write never goes through. |
| The CLI was already working at Enter | Only the original box clearing can confirm delivery. Work already waiting in the terminal belongs to the previous turn even if read later. New work after an intervening idle report is still insufficient. |
| Enter completed but confirmation is missing | Release the next delivery. Never repeat the body or Enter. A changed draft stays untouched regardless of who changed it. |

For MSG-35 and MSG-39, visible comparisons ignore whitespace and the variation selectors
U+FE0E (text) and U+FE0F (emoji).
An exact match to the original hint can establish clearance. A missing box, elapsed time or completed
paste alone cannot.

## What survives a restart?

| Last durable evidence | Outcome |
| --- | --- |
| Waiting | Only the remaining time is available. Messages to a Guest or an unreadable agent remain available to a read until expiry. |
| Paste begun for a running recipient | At most one per agent. Without a saved outcome it becomes `submission_unconfirmed` with unknown text and Enter progress. Neither daemon finishes it. Even a fully visible message could now be somebody's draft. |
| Recipient ended | Fail pending messages as `ended`. An unstarted paste wrote nothing. For a started one the amount and Enter can be unknown. |
| Same run recovered | Reuse its last confirmed box if intact. Missing or damaged box data counts as no stored box. A new run inherits neither that location nor a learned one. |

An outcome can reach the sender after saving that outcome failed, except for an attempt recorded
as begun that never wrote to the terminal. A replacement daemon knows only what was saved.
Screen replay contains no input history and cannot recover unlogged output (MSG-41 through MSG-43).

## What can the card establish?

An Enter can count as a request even when no line can safely be shown. Only the person's own
non-answer key can start their line. A tool, a startup action or an automatic paste cannot.
A message appears on delivery. A card reading cannot confirm a delivery or authorize input.

- A state read around the input uses the cursor pane at any terminal height. A menu
  or startup cue anywhere in that pane, or a dialog control below the input, means
  there is no usable box. Without input, a sign-in or approval cue can count anywhere
  but a working line cannot (MSG-48).
- Prefer the stored box to a learned one. Keep the first learned location until delivery or a new
  run. Text replacing a hint as the cursor advances can reveal an input even without a prompt.
  Learning ends on a question or menu answer. A person moving the cursor up keeps the whole
  draft in scope. Where a status line repeats the prompt, prefer the box with the visible cursor.
- A missing box is never an empty box. It preserves the earlier reading. A changed hint after
  submission cannot replace text already attributed to the person. A second Enter with no other
  key can retry a line the CLI did not take. Omit uncertain text after the four-second window.
- Preserve spaces at terminal wraps. Count the 256 code points before adding the ellipsis.
  If the top scrolls away, retain the last visible beginning until a complete short line or
  empty box returns.

<a id="not-done"></a>
## Known limits

### Failure notices

- If the last item is a notice, Facade Extension 0.1.7 and earlier can show only `🔔 Agent update`
  on the card. The notice still has its full text (FW-566).
- A start result saved by 0.1.0 or 0.1.1 can identify a remote agent and message by number alone.
  After upgrade those numbers can look local until the record expires after 30 days (FW-570).

Replies and notices do not keep connections open. After ten idle minutes only one end may be able
to reopen the route. A reply in the other direction can fail and a notice can be lost (NET-18,
NET-32). The following additional cases come from code review. We have not seen them in use.

- A daemon can stop after saving a failure but before saving its notice. On restart, failures from
  downtime can be reported before remote routes return. A lost remote notice then appears in the log.
- If the actor fails but the CLI lives on, a failed message may go unreported until the CLI exits.
- A persistent question just before typing can give the creator both a failure and a blocked notice.
  A recipient on 0.1.0 or 0.1.1 can also send both a failure and an exit notice to its creator.

### When the wrong input can take a message

| Situation | Risk |
| --- | --- |
| A hidden cursor (Kiro, Pi or Qoder) or a box that moves left after the first message (OpenCode) | If the typist cannot recognize a single-line draft, each queued message may briefly append 📨 even after a successful delivery. The typist removes only 📨 and waits for you to clear the unchanged draft. We also saw this in Copilot, but the recording did not show whether the cursor was visible. |
| A hidden cursor and only spaces | Without a stored box the spaces can go with the message. With one, the symbol can be retracted and the unchanged box reported as a draft. |
| Punctuation or emoji alone | A draft like `? ` can look like part of the prompt. With the cursor before `!!!` or `🙂`, even across spaces, Enter can submit both. |
| A blank line separates the cursor from text | Without a stored box, text farther up or partly drawn after Alt+Enter can go with the message. A draft below an empty first line can also go with it, especially with blank borders in Kiro and some Codex versions. OpenCode waits in the latter case. |
| A search field resembles an empty box | A menu with stable neighbors, a shrinking list mistaken for a wrapped hint or a disappearing list below a bare field can take the whole message. Enter can choose for the person. An unknown Kiro menu with an empty selected `› ` field is a possible example, unseen in use. |
| An external editor or password prompt has input | A probe can appear and be erased in the editor. Vim normal mode may never show it. An invisible probe can invalidate the password the person types next. |
| An unrecognized shell receives input | Even with shell detection in the built-in rules, a missed prompt can turn the message into a command and still produce a delivery receipt. Oh My Pi waits for the command to end. Kiro's running indicator can disappear on output or a key. Its command can then get 📨 and Backspace, or the full message and Enter if 📨 appears alone between blank rows. |
| A narrow or short window clips a question | In Pi a missing keys row can make an answer field look like the input unless the top border identifies it. Codex history, Oh My Pi setup, OpenCode providers and Pi sessions or sign-in require instructions that can be cut short. We lack narrow recordings for these screens. We have not seen the predicted probe and do not know whether Enter follows it. |

A new daemon can probe again after an earlier retraction. It also lacks the previous daemon's last
personal key time. A probe can briefly enter a draft before 2.5 seconds pass, with the person's keys
following it. In Qwen Code, before the first successful delivery, retracting 📨 can
[delete a folded paste](../drivers/qwen.md#known-limits) if the preceding text contains exactly one emoji.

### When a question and a write cross

- A question beyond the last six nonblank rows can fail to hold Enter when no report or list
  identifies it. A multiline paste can push it there. The case with status rows below the box
  was seen only on constructed screens. A new question may receive personal keys held for a paste.
- A menu arriving after the output check but before Enter can take the default action. Four Mac
  trials put that gap at 0.2–0.9 ms. It can be longer under load. The menu can also get Backspace.
  Its effect there has not been tested.
- In any CLI, a question that appears just as a redraw begins can prevent the daemon from sending
  Enter to submit a message. If that question closes before the redraw finishes and a second question
  opens before the daemon tries again, Enter can go to the second question. We reproduced this with
  a test CLI. We have not measured how often it happens in use.
- If a question takes the message and closes, other text can replace the box's top edge for at least
  200 ms. Enter can reach the empty box and the daemon can report delivery.
- A question between body writes leaves a partial paste and `submission_unconfirmed`. On Windows
  a write split beyond 4 KiB or only partly accepted can stop inside a key record. An interruption,
  released key or deadline can leave a character dropped or misread before the closing marker.
  This affects all paste text for Oh My Pi, and line breaks and characters above U+FFFF for
  Codex, Grok Build and Muse Code.

### When the CLI and receipt can disagree

- OpenCode has restored a submitted message after a connection reset. Once the box cleared after
  Enter, the receipt stands (MSG-35). The restored text can block later deliveries as a draft until
  someone clears it (FW-292).
- A CLI can ignore Enter, insert a newline or queue the input. Facade uses Enter even where a
  dedicated queue key exists. On 2026-12-07 Codex 0.174.0 cut short 29 model requests after an
  arrival. Each turn continued with the incoming message.
- If a fold hides the symbol and every eight-character match, the visible box can look clear
  while the cursor is hidden, elsewhere or at the prompt. Enter can be withheld and the paste left
  unconfirmed. After several answer keys a partial display can also prevent a full match (MSG-39).
- During existing work, a new hint sharing eight consecutive visible characters with the message
  can prevent confirmation even after acceptance. Conversely, if Enter failed, someone removing
  the text or submitting a different line that starts work can supply misleading evidence of success.
- A quoted instruction near the bottom can block Enter on its own message. In Muse Code a complete
  quoted choice with selection and hint can do the same or delay subsequent messages. The Muse Code
  case comes from code review and has not been observed.

### When an empty box can still time out

- A CLI with no recognizable state can consume the whole startup window. Recorded runs reported
  within 1.2 seconds. A single visible text row can keep Copilot in startup until resize, a case
  inferred from code and unseen in use.
- An input in the top row has no neighbor above it. The probe can be retracted with `input_unknown`.
  With no visible stored box, two other cases have no recording. A menu closes below the last text
  row and leaves a partial frame for 200 ms, or a person submits a line while the waiting CLI has
  a completely blank last input row. Both can lead to retraction and `input_unknown`.
- A scrolled draft, changed prompt or newly visible plain hint under `NO_COLOR` can leave the same
  empty box unrecognizable. Without a known empty box, the cursor must return to the input start
  and a plain hint must match the prompt, cursor column and every hint row seen before typing.
  Even after the person clears the draft, the waiting message can expire with `input_draft`.
  The next message can get the same result if it expires before its own probe.
  A later message may succeed.
- With blank borders, a blank line followed by more than five rows can hide the pasted box.
  Continuous output then prevents the whole area through the cursor from settling before Enter.

### Focus reports in Qwen Code

- If the daemon tries to send a focus report partway through a redraw that spans several reads,
  it waits for the redraw to finish and checks for more output. If new output interrupts every
  retry until the deadline, the message expires.
- If a message expires while its focus report is still pending, the daemon can reuse the expired
  deadline for the next message's focus report. This can happen only if the next message is already
  queued and the cursor is still hidden when the first message expires. If the daemon has already
  sent the first report, this cannot happen.

In either timeout the typist never starts typing the message. The sender gets the failure notice
under MSG-23.

### When the card gets the line wrong

The card can show only visible input. Masks, CLI additions and paste labels can therefore appear
literally. It can keep the previous line even though the CLI took a new one.

| Evidence that can mislead | Possible result |
| --- | --- |
| First key just after resizing, before repaint, or a leading space replacing a plain hint | The box may remain unknown until another line or delivery. We have one Windows Devin recording of the leading space. |
| Several rows change with the cursor hidden | The card may mistake a moving progress row for the input box or fail to locate the box. An advancing cursor helps only if there was a hint there or only lower colored or dim hints disappeared. |
| The input starts at the top or scrolls away | Learning requires a row above. Reading an existing box can still work with a visible cursor and matching nonblank row below. Recordings of Codex, Kiro and Oh My Pi lack that lower row in some layouts. A changed upper edge can pull conversation text or an agent's answer into the line. |
| A repeated prompt, a recalled draft or wrapping at an edge | A middle fragment can look like the beginning without `…`. The old draft's prefix can survive with `…`. Words can join across an actual break or split at a wrap. |
| Dim or colored input resembles a hint | The person's words can disappear. With a hidden cursor and a known hint color, other colors can leak into the line, including Kiro's `61 lines ▸`. The recordings do not establish whether `Press Tab to expand` has the excluded color. |
| A completion shares ordinary text colors or has no text before the cursor | It can appear as input. Moving back before a uniquely colored suffix can instead drop a real filename or paste label, including during a partial redraw. |
| No complete frame shows the last key before Enter | A late hint can replace the line. Returning to the start and immediately submitting can leave the previous line. A title-only update, another row changing or an interrupted redraw can show an empty box too early. The card may retain only a fragment or miss the line entirely. |
| A hint changes after clearing, starts with the line or appears away from the prompt | A default-color hint can delay recognition under `NO_COLOR`. Deleting the draft and pressing Enter on a changed hint can publish that hint if the box clears or changes again within four seconds. The deletion case comes from code review. |
| The cursor returns to the prompt during a redraw or list selection | The card can show an unaccepted line if the replacement text looks like a hint. |
| Another key, tool write or paste arrives before clearance | The earlier line can be skipped. A new line can also be skipped if the next Enter sees the same box as before its first key. |

A CLI that stops reporting can leave its last reported state on the card indefinitely. We found
this by reading the code. Dialog checks continue. A custom shell running Devin can instead show
Unknown after a message interrupts work because Devin emits the shell prompt marker for messages.
Starting Devin through its own rule avoids that interpretation (MSG-48).

### Other timing risks

The following combinations can leave a message stuck, reorder keys or misattribute a line.
We have seen none of these particular failures in recordings, stress runs or user reports.
Facade must never report an undelivered message as delivered. Text left in the box
alone must never count as delivery.

- Personal input overlaps delivery and a slow redraw, resize, exit, question or upgrade. Enter on
  a leftover paste can coincide with exit. A recalled draft can appear after a delivery is ready.
- A late, split, multi-key or unsuccessful answer overlaps expiry or another send. A question can
  flash during retraction, around Enter or within one unreadable update. The box can empty and
  refill within that read.
- A CLI ignores Enter on a folded shell command or ignores two Enters before drawing. A new paste,
  Ctrl+C or another submission can arrive first. A suggestion or question may replace an undrawn line.
- A partial escape, paste marker or report spans input, a terminal query, a synchronized display
  timeout or takeover. Escape can coincide with a menu redraw or a split focus report. Takeover can
  interrupt a paste or a synchronized Muse Code question.
- The terminal fails after clearance or the store fails as a draft appears. Expiry can interrupt a
  key record, Escape sequence or Enter receipt. A redraw can close in the last 300 ms, a draft can
  disappear in the last 100 ms, a changing hint can mask a draft or an older message row can change
  before the new symbol appears.

## Typing checks

For automatic delivery, run the kernel runtime and driver tests. Exercise drafts and submission
(`messages`), handover (`takeover_messages`), retries and cancellation (`reliability`) and first
prompts (`prompts`). Include all `attach` targets for terminal input. From `framework/` on macOS
or Linux use the [isolated runner](../quality/testing.md#commands).

```sh
scripts/test-all.sh target/actor.log -- --locked -p facade-kernel --lib --test runtime
scripts/test-all.sh target/drivers.log -- --locked -p facade-drivers
scripts/test-all.sh target/delivery.log -- --locked -p facade-scenarios --test messages --test takeover_messages --test reliability --test prompts --test 'attach*'
```

For a dialog change add a [recording](../drivers/README.md#make-test-cases). Compare driver evidence,
[terminal decisions](../islands/kernel-agent.md) and the card. For inbox or notice changes compare
Shell and MCP through restart, Guest departure, cancellation and takeover. Across machines include
connection loss. Check the full ten-minute idle timeout separately because scenarios shorten it
(NET-18).
