# Terminal input

## Guide

An agent can be busy and still accept a message. An idle agent can be showing a menu.
[Delivery](../spec/messaging.md#rules) therefore checks for a wait before writing, and reads the
message box from the screen: it learns the box where a message's symbol showed alone and finds it
again by its own rows. No rule has to describe a particular input box.

- To add a dialog, follow [Adding a CLI](../../../CONTRIBUTING.md#adding-a-cli).
  Include the complete terminal output and an ordinary screen that might look similar.
- For incorrect busy or idle status, check [state](kernel.md#state). Busy and idle have no role in
  deciding when to write. A screen that the status patterns read as blocked holds delivery as a
  dialog does (MSG-30).
- For a failed send, start with the [delivery outcome](../spec/messaging.md#delivery-outcomes).
  Inspect the screen before resending. A failed attempt can leave a symbol or a whole message behind.

## Reference

### Input

The [agent](kernel-agent.md) takes one [Frame](../../../framework/crates/kernel/src/interface/reading.rs) of a screen:
its physical rows, with empty rows preserved, its cells and its cursor. Every observation below is made on that frame,
and the screen is read again only once it changed. The agent supplies the frame and tracks writes, deadlines and event
order. The kernel uses the CLI's driver to interpret the frame.

| Question | Entry point | Evidence |
| --- | --- | --- |
| Is a response needed? | [read_wait](../../../framework/crates/kernel/src/interface/reading.rs) | A sign-in notice, a specific selection, a sign-in, trust or permission screen that the status patterns read as blocked, or the rule's keyboard instructions (MSG-30, MSG-59) |
| Where is the box, and what does it hold? | [Shape::find, Shape::content](../../../framework/crates/kernel/src/interface/input_box.rs) | The stored box's left text and the rows above and below it; the cursor tells empty, what may be a hint, and text (MSG-29, MSG-33) |
| Does an empty line belong to a draft? | [text_on_other_rows](../../../framework/crates/kernel/src/interface/input_box.rs) | If no stored box is visible, the reader follows the left border of the box up and down from the cursor or symbol to check for text on other rows (MSG-29, MSG-33) |
| Where did the symbol land? | [new_symbol, Shape::landing, plain_landing](../../../framework/crates/kernel/src/interface/input_box.rs) | Alone in an empty box, beside text, or outside a box (MSG-33) |
| Did the message leave the box? | [Shape::cleared](../../../framework/crates/kernel/src/interface/input_box.rs) | The box is visible and reads as empty or as a possible hint. Either its text matches the original box text exactly, or it contains neither the symbol nor eight consecutive visible characters from the message (MSG-35) |

See [dialogs](kernel.md#dialogs) for the search windows and [input_box](kernel.md#input_box) for
how a box is found and read.

[Reading](../../../framework/crates/kernel/src/runtime/agent/reading.rs) gives the input state that agent cards and
startup use: an incomplete frame is unknown, and a question takes priority over the keys of a draft.
Delivery decides by the box alone (MSG-29, MSG-33). The
[input gate](../../../framework/crates/kernel/src/runtime/agent/typist/input_gate.rs) can still
hold a write during startup or a reported wait.

### Change guide

- Change a CLI's controls in `reading.dialogs` of its rule file, `framework/crates/drivers/src/<cli>/<cli>.json`.
  Existing named wait kinds use `menus` or `sign_in` there. A match can hold
  delivery, affect the agent card, pause startup and determine the sender's failure reason.
- Keep terminal encoding and direct typing in `typing`. Automatic delivery
  uses the same box readings and single Enter for every program.
- Exercise [recorded dialogs](../../../framework/crates/drivers/tests/reading.rs),
  [screen variations](../../../framework/crates/drivers/tests/reading.rs) and
  [recorded boxes](../../../framework/crates/drivers/tests/input_box.rs). Test the actual key stream
  in [message scenarios](../../../framework/tests/tests/messages.rs).

### Pitfalls

A quoted instruction in the transcript can look like a dialog. A narrow screen can hide instructions entirely. Even if
the receiver shows a symbol alone between steady rows, it could be a search field. An unrecognized dialog can accept
more text. A box that reads empty before Enter lost the message, and gets no Enter (MSG-36). The typist never clears an
unconfirmed paste automatically (MSG-37, MSG-41).
