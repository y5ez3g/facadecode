# Messaging

This page explains how agents, Guests and the Shell send messages to one another. It covers storage, local and remote
delivery, deadlines, replies and failures. It explains how the typist enters messages in a CLI's input box, how Facade
Framework determines an agent's state and how the agent's card shows the last line a person entered.

Read this page before you change how messages are sent, how inboxes and the typist work, or how Facade Framework
determines an agent's state and the line to show on its card. See [Shell](interfaces/shell.md) and
[MCP](interfaces/mcp.md) for the commands and tools, [lifecycle](lifecycle.md) for notices to an agent's creator,
[network](network.md) for connections between machines and [terminal input](../islands/kernel-agent.md#terminal-input) for the code
that reads the input box.

## Rules

| ID | Rule | Implementation | Test | Status |
| --- | --- | --- | --- | --- |
| MSG-1 | WHEN an agent or Guest calls `send_message`, THE daemon MUST save the message in the recipient's inbox and return its address with `waiting_in_inbox` without waiting for delivery. | `framework/crates/daemon/src/access/mcp/message_tools.rs` `send_verified()`, `framework/crates/daemon/src/bus/delivery/mod.rs` `send_to_agent()` | `framework/tests/tests/mcp.rs` `mcp_5_11_msg_1_mcp_sends_acknowledge_the_inbox_and_reject_removed_arguments` | implemented |
| MSG-2 | WHEN `facade send` runs, THE Shell MUST wait for the save (no flag), the settlement (`-w`) or one linked reply (`-r`), and MUST print the receipt, the delivery receipt or the reply text. | `framework/crates/facade/src/commands.rs` `send()` | `framework/tests/tests/messages.rs` `dapi_23_msg_2_shell_17_shell_send_saves_behind_a_draft_and_waits_for_delivery_when_requested` | implemented |
| MSG-3 | IF message text is blank, over 8,000 characters or 540 lines, or holds a control character other than tab or a line break, THEN THE daemon, THE MCP tool and THE Shell MUST refuse it before it is kept. | `framework/crates/base/src/model/message.rs` `check_message_text()` | `framework/tests/tests/messages.rs` `msg_3_a_message_too_long_for_any_cli_is_refused_before_it_is_kept` | implemented |
| MSG-4 | Retired. See DAPI-28. | | | retired |
| MSG-5 | WHILE sends arrive on one relay connection, THE daemon MUST admit them and hand them to each typist in line order. | `framework/crates/daemon/src/bus/delivery/order.rs` `SendOrder` | `framework/tests/tests/takeover_messages.rs` `msg_5_relay_replays_sends_in_order` | implemented |
| MSG-6 | Retired. See SEC-8. | | | retired |
| MSG-7 | IF the recipient has ended or its stop was accepted, THEN THE daemon MUST refuse the send with reason `ended` before saving it. | `framework/crates/daemon/src/network/lookup.rs` `OperationTarget::rejection()`; `framework/crates/daemon/src/bus/delivery/mod.rs` | `framework/tests/tests/messages.rs` `msg_7_11_12_a_message_is_typed_into_its_recipient_s_input_under_a_header_naming_its_sender` | implemented |
| MSG-8 | IF the sender is a custom program, THEN THE daemon MUST refuse its send; IF the recipient is one, THEN THE daemon MUST refuse an MCP send and MUST save a Shell send and fail it as `unsupported`. | `framework/crates/daemon/src/bus/delivery/mod.rs` `check_message_sender()`, `framework/crates/daemon/src/network/lookup.rs` `lookup_matches()` | `framework/tests/tests/messages_restart.rs` `msg_8_messages_and_what_became_of_them_outlive_their_daemon`, `framework/tests/tests/messages.rs` `msg_8_a_shell_send_to_a_custom_program_is_saved_and_fails_as_unsupported` | implemented |
| MSG-9 | WHEN a message is saved, THE recipient's daemon MUST number it from its own counter and MUST NOT reuse a number. | `framework/crates/daemon/src/records/store/messages.rs` `take_number()` | `framework/crates/daemon/src/bus/messages/mod.rs` `messages_older_than_30_days_are_deleted_and_numbers_go_on`; `framework/crates/daemon/src/records/store/mod.rs` `message_numbers_and_new_names_survive_a_reopen`; `framework/tests/tests/messages_restart.rs` `message_numbers_are_never_given_twice_across_daemons` | implemented |
| MSG-10 | THE daemon MUST save each message before acknowledging it or typing it. THE daemon MUST record the start of a paste before the typist writes any part of it to the terminal. WHEN a read delivers messages, THE daemon MUST record the delivery before returning the result. | `framework/crates/daemon/src/bus/messages/mod.rs` `post()`, `framework/crates/daemon/src/records/store/messages.rs` `begin_paste()`, `framework/crates/daemon/src/bus/delivery/mod.rs` `Bus::send()`, `framework/crates/daemon/src/bus/messages/handle.rs` `DeliveryHandle::begin_paste()` | `framework/crates/daemon/src/bus/messages/mod.rs` `every_change_is_in_the_store_when_its_call_returns` | implemented |
| MSG-11 | WHEN the typist starts a paste, THE daemon MUST use the fixed 0.0.2 heading. A message starts with `📨 Message mN from <sender>` and includes its `· in reply to` reference when present, followed on the next line by the text. A notice starts with `🔔`, followed by its text (MSG-23, LIFE-31). | `framework/crates/daemon/src/bus/delivery/mod.rs` `message_text()` | `framework/tests/tests/messages.rs` `msg_7_11_12_a_message_is_typed_into_its_recipient_s_input_under_a_header_naming_its_sender`, `msg_11_13_shell_receives_only_the_first_linked_reply_from_the_managed_recipient`, `framework/tests/tests/messages_restart.rs` `msg_11_41_recovery_leaves_a_draft_with_the_0_0_3_header_alone` | implemented |
| MSG-12 | WHEN an agent-to-agent send names `reply_to`, THE daemon MUST require it in the sender's inbox and from the addressed agent, and MUST refuse a plain Shell message or a notice. WHEN the original waits for a Shell reply, MSG-13 applies. | `framework/crates/daemon/src/bus/delivery/mod.rs` `original_reply()` | `framework/tests/tests/messages.rs` `msg_7_11_12_a_message_is_typed_into_its_recipient_s_input_under_a_header_naming_its_sender`, `framework/tests/tests/messages.rs` `msg_12_a_reply_to_a_notice_is_refused_without_saving_or_typing_it` | implemented |
| MSG-13 | WHEN an agent sends a reply to a command-reply address, THE daemon MUST accept the reply only if the agent is the original recipient and `reply_to` identifies the original message. WHILE the command waits, THE daemon MUST pass the first valid reply to it. IF the daemon has already passed a reply to the command or the command is no longer waiting, THEN THE daemon MUST return `ended` for any valid reply unless it qualifies as a repeat under DAPI-28. THE daemon MUST NOT type any of these replies. | `framework/crates/daemon/src/bus/delivery/mod.rs` `send_command_reply()`, `accept_command_reply()`, `framework/crates/daemon/src/bus/command_replies.rs` `accept()` | `framework/tests/tests/messages.rs` `msg_11_13_shell_receives_only_the_first_linked_reply_from_the_managed_recipient`; `framework/tests/tests/machines_messages.rs` `msg_13_net_21_a_reply_to_a_command_over_a_cut_link_is_unconfirmed`; `framework/tests/tests/machines_versions.rs` `msg_13_shell_command_reply_addresses_work_between_old_and_new_daemons`; `framework/crates/base/src/protocol/address/mod.rs` `command_reply_addresses_round_trip_with_or_without_the_legacy_prefix` | implemented |
| MSG-14 | WHILE a `facade send -r` waits, THE daemon MUST end the reply wait at the delivery deadline's instant. | `framework/crates/daemon/src/bus/delivery/mod.rs` `finish_command_send()` | `framework/tests/tests/messages.rs` `msg_14_a_guest_can_answer_shell_and_a_late_reply_exceeds_the_same_delivery_and_reply_budget` | implemented |
| MSG-15 | WHERE the recipient is a Guest, THE daemon MUST NOT type the message and MUST keep it until a read takes it or its deadline passes. | `framework/crates/daemon/src/bus/delivery/mod.rs` `send_to_agent()` | `framework/tests/tests/guests.rs` `a_guest_waits_for_the_reply_to_its_message` | implemented |
| MSG-16 | WHEN `read_messages` returns unread messages whose paste has not begun, THE daemon MUST mark them `read_by_recipient`, and THE typist MUST NOT type them. WHILE a paste is pending THE daemon MUST exclude it from reads, including `last`. WHEN delivery succeeds it MUST include the message in history. | `framework/crates/daemon/src/bus/messages/inbox.rs` `deliver_read()`; `framework/crates/daemon/src/access/mcp/inbox_page.rs` `project_inbox()` | `framework/tests/tests/messages.rs` `msg_16_a_read_delivers_a_waiting_message_so_it_is_never_typed`, `msg_16_last_excludes_a_paste_until_terminal_delivery`; `framework/tests/tests/mcp.rs` `msg_16_a_managed_read_delivers_only_whole_inline_messages`; `framework/crates/daemon/src/bus/messages/mod.rs` `a_typist_and_a_read_never_both_take_a_message` | implemented |
| MSG-17 | IF a managed agent whose CLI has a rule calls `read_messages` with `timeout_seconds` above 0, THEN THE daemon MUST refuse it as `unsupported` without reading the inbox. | `framework/crates/daemon/src/access/mcp/verified_tools.rs` `read()` | `framework/crates/daemon/src/access/mcp/lines.rs` `a_timed_read_is_refused_only_with_terminal_message_delivery` | implemented |
| MSG-18 | THE daemon MUST set the delivery deadline 29.5 s after the save for an Inbox send, and to the remaining budget, at most 300 s, less three 250 ms graces for a Shell `-w` or `-r` send, and MUST move it only as MSG-55 says. | `framework/crates/daemon/src/bus/delivery/mod.rs` `terminal_send_window()`, `framework/crates/daemon/src/bus/messages/outcome.rs` `Due::now()` | `framework/crates/daemon/src/bus/messages/mod.rs` `a_delivery_s_deadline_is_what_is_left_of_its_send_at_most_29_5_seconds` | implemented |
| MSG-19 | IF the paste has not begun one 250 ms grace after the deadline, THEN THE daemon MUST fail the message as `timeout` with nothing typed and withdraw it. | `framework/crates/daemon/src/bus/messages/settle.rs` `settle_by_deadline()`, `withdraws()` | `framework/crates/daemon/src/bus/messages/mod.rs` `a_message_nobody_settled_by_its_deadline_fails_as_timeout` | implemented |
| MSG-20 | IF the paste began and no outcome arrives by the deadline, as MSG-55 moved it, THEN THE daemon MUST fail the message as `submission_unconfirmed` after two 250 ms graces. | `framework/crates/daemon/src/bus/messages/settle.rs` `settle_by_deadline()` | `framework/crates/daemon/src/bus/messages/mod.rs` `a_send_whose_typist_never_answers_settles_after_the_deadline_and_two_graces`, `msg_55_a_send_waits_for_the_deadline_its_typist_moved` | implemented |
| MSG-21 | WHEN a send is cancelled before the paste begins, THE daemon MUST withdraw the message. IF the withdrawn send had a request ID, THEN THE daemon MUST keep only a receipt without the message text. Otherwise, THE daemon MUST keep no record of the withdrawn send. IF the paste began, THEN THE daemon MUST continue the delivery. | `framework/crates/daemon/src/bus/messages/mod.rs` `Messages::withdraw()` | `framework/tests/tests/reliability.rs` `a_cancelled_send_whose_paste_has_not_begun_is_withdrawn_and_kept_nowhere`, `a_cancelled_send_whose_paste_began_goes_on`; `framework/tests/tests/messages.rs` `dapi_40_msg_21_an_explicit_send_cancelled_before_paste_keeps_its_assigned_reference`; `framework/tests/tests/mcp_relay.rs` `mcp_15_msg_21_a_send_cancelled_over_a_relay_connection_leaves_no_message` | implemented |
| MSG-22 | THE daemon MUST NOT withdraw a notice, and MUST keep an unsubmitted notice readable by `read_messages`. | `framework/crates/daemon/src/bus/messages/settle.rs` `settle_open()`, `framework/crates/daemon/src/records/store/messages.rs` `UNSUBMITTED_NOTICE` | `framework/tests/tests/notices.rs` `a_notice_that_expires_before_its_paste_can_still_be_read_once` | implemented |
| MSG-23 | WHEN a message from an agent or Guest, or the first prompt it gave a new agent, fails after the call that sent it returned, THE daemon MUST send the sender one notice, titled `Not delivered` or `Delivery unconfirmed`. THE title MUST be `Not delivered` only IF none of the text was typed, Enter was not pressed and the message can no longer be delivered. IF the message failed because the recipient ended and the sender is the recipient's creator, THEN THE daemon MUST NOT send this notice (LIFE-31). | `framework/crates/daemon/src/bus/notices/mod.rs` `Bus::report_send_failure()`, `framework/crates/daemon/src/bus/notices/text.rs` `send_failed()` | `framework/crates/daemon/src/bus/notices/text.rs` `only_a_message_that_cannot_arrive_is_called_not_delivered`; `framework/tests/tests/notices.rs` `an_inbox_send_failure_reaches_the_managed_senders_inbox`; `framework/tests/tests/prompts.rs` `a_failed_first_message_is_reported_once_by_the_next_daemon`, `a_first_message_cut_off_by_its_agent_s_end_is_reported_only_as_the_end` | implemented |
| MSG-24 | Retired. See LIFE-31. | | | retired |
| MSG-25 | Retired. See LIFE-31. | | | retired |
| MSG-26 | Retired. See MSG-23. | | | retired |
| MSG-27 | Retired. See NET-32. | | | retired |
| MSG-28 | THE typist MUST send the first prompt before any messages and MUST then send messages one at a time in number order. THE typist MUST NOT begin a message during the CLI's start window until the CLI has shown or reported a state. | `framework/crates/kernel/src/runtime/agent/typist/mod.rs` `advance_delivery()`; `framework/crates/kernel/src/runtime/agent/actor/start.rs` `starting()`; `framework/crates/kernel/src/runtime/agent/state.rs` `StateTracker::cli_starting()`; `framework/crates/kernel/src/interface/reading.rs` `before_typing()` | `framework/tests/tests/messages.rs` `msg_28_messages_and_a_person_s_lines_go_in_one_at_a_time`; `framework/crates/kernel/src/runtime/agent/typist/mod.rs` `msg_28_a_message_waits_while_the_driver_holds_it`; `framework/crates/kernel/src/runtime/agent/state.rs` `msg_28_a_cli_is_starting_until_it_shows_a_state` | implemented |
| MSG-29 | THE daemon MUST NOT type into or erase text that the message box shows, and MUST fail a message held by it as `input_draft` with nothing typed. It MUST NOT begin a message until 2.5 seconds after the person's last key went on to the CLI. | `framework/crates/kernel/src/runtime/agent/typist/posting.rs` `begin()`, `post()`, `land()`, `framework/crates/kernel/src/interface/input_box.rs` `Shape::content()`, `text_on_other_rows()` | `framework/crates/kernel/src/runtime/agent/typist/mod.rs` `msg_29_a_stored_box_with_text_holds_the_message`, `msg_29_a_symbol_beside_text_is_taken_back_and_the_message_waits`, `msg_29_text_on_another_row_of_a_bordered_box_holds_the_message`, `framework/crates/kernel/src/runtime/agent/actor/keys.rs` `msg_29_a_persons_wrapped_words_hold_the_first_message_byte`, `framework/crates/kernel/src/interface/input_box.rs` `msg_29_text_on_another_row_of_a_box_with_a_left_border_is_a_draft`, `msg_29_the_cursor_tells_a_hint_from_text`, `msg_29_with_the_cursor_hidden_a_box_shows_only_whether_it_holds_text`, `framework/crates/drivers/src/opencode/tests/keys.rs` `msg_29_opencode_takes_no_message_on_an_empty_line_of_a_draft` | implemented |
| MSG-30 | WHILE a native wait, a recognized dialog or a screen that the rule's status patterns read as blocked is present, THE daemon MUST NOT deliver. After withdrawal it MUST require a complete ordinary frame. WHEN a native wait ends with a complete ordinary frame already on screen, THE daemon MUST release the person's keys immediately and MUST wait up to 200 ms for a fresh frame before resuming automatic input. WHEN a question opens, THE daemon MUST immediately forward the keys held for the paste. IF the question appears between the symbol and the first write of the body, even briefly within one read, THEN THE typist MUST report `interaction_after_write`. IF it interrupts the body between writes, THEN THE typist MUST report `submission_unconfirmed`. WHILE a question remains open after the paste, THE typist MUST withhold Enter. IF a question appears after Enter and before confirmation, THEN THE typist MUST report `interaction_after_write`. | `framework/crates/kernel/src/interface/reading.rs` `read_wait()`, `framework/crates/kernel/src/runtime/agent/typist/input_gate.rs` `InputGate::frame()`, `framework/crates/kernel/src/runtime/agent/actor/keys.rs` `paste_holds_keys()`, `framework/crates/kernel/src/runtime/agent/typist/posting.rs` `land()`, `submit()` | `framework/crates/kernel/src/runtime/agent/typist/input_gate.rs` `withdrawal_needs_an_ordinary_frame_in_that_order`, `a_complete_menu_blocks_even_without_native_reports`, `framework/crates/kernel/src/runtime/agent/typist/mod.rs` `msg_30_a_dialog_after_a_write_holds_the_rest_of_the_message`, `framework/crates/kernel/src/runtime/agent/actor/output.rs` `msg_30_after_a_question_before_enter_the_box_rows_must_be_still`, `msg_30_a_sign_in_report_after_the_paste_holds_enter_before_the_menu`, `msg_30_muse_s_question_can_appear_a_second_after_its_report`, `msg_30_controls_in_the_message_being_typed_read_as_a_dialog`, `msg_30_a_question_between_the_box_s_edges_holds_enter`, `msg_30_a_blocked_screen_holds_delivery_until_the_composer_returns`, `msg_30_a_blocked_screen_stops_the_rest_of_a_paste`, `msg_30_a_blocked_screen_is_read_anew_around_reports`, `msg_30_no_message_goes_into_a_recorded_screen_that_waits_for_the_person`, `msg_30_a_message_goes_once_the_person_s_command_has_ended`, `framework/crates/kernel/src/runtime/agent/actor/delivery.rs` `a_submission_intent_waits_for_reading_and_can_be_revoked_before_issue`, `framework/crates/drivers/tests/reading.rs` `msg_30_a_shell_command_in_the_conversation_does_not_hold_delivery`, `framework/crates/drivers/src/devin/mod.rs` `msg_30_a_screen_its_status_patterns_read_as_blocked_is_a_wait`, `framework/crates/drivers/src/kiro-cli/mod.rs` `msg_30_a_screen_its_status_patterns_read_as_blocked_is_a_wait`, `framework/crates/drivers/src/muse/mod.rs` `msg_30_a_screen_its_status_patterns_read_as_blocked_is_a_wait`, `framework/crates/drivers/src/qoder/mod.rs` `msg_30_a_screen_its_status_patterns_read_as_blocked_is_a_wait`, `framework/crates/drivers/src/opencode/tests/output.rs` `msg_30_a_question_drawn_like_the_box_holds_enter` | implemented |
| MSG-31 | Retired. See MSG-33. | | | retired |
| MSG-32 | Retired. See MSG-33. | | | retired |
| MSG-33 | THE typist MUST begin a message only while the CLI is not starting, no dialog shows, 2.5 seconds have passed since the person's last key and the watched rows were still for 200 ms. THE typist MUST use the current, complete frame of the entire screen when asking the CLI's driver whether typing can begin. Until the frame is complete and the driver allows typing, THE typist MUST keep the message queued and MUST NOT reserve input for it. IF the driver specifies bytes that the CLI needs first, THEN THE typist MUST write those bytes once and MUST NOT write the symbol until the driver stops requesting them. It MUST write the symbol into a stored box that reads empty. It MAY write the symbol as a probe once per message if the stored box shows a possible hint, if the stored box is not visible or if no box has been stored. THE typist MUST read the input box in the pane containing the cursor. IF no stored box is visible, the cursor is visible and the typist detects draft text on another row of the same input box, THEN THE typist MUST NOT probe. It MAY probe again only if the previous probe for that message landed beside text and the same box now reads empty. WHEN the symbol appears beside text or outside a box, THE typist MUST retract it with one Backspace and MUST NOT write it again until the watched rows have changed since the retraction and the box reads empty. It MUST NOT write again a symbol that did not show, and MUST write the rest of the message once, after the symbol showed alone in an empty box. WHERE the CLI runs on Windows and its rule sets `typing.windows.drop_final_breaks` to `true`, THE typist MUST remove all trailing whitespace from a message if that whitespace includes a line break. | `framework/crates/kernel/src/interface/reading.rs` `before_typing()`, `framework/crates/kernel/src/runtime/agent/typist/posting.rs` `whole_view()`, `begin()`, `post()`, `land()`, `take_back()`, `framework/crates/kernel/src/runtime/agent/typist/mod.rs` `pasted_text()`, `framework/crates/kernel/src/interface/input_box.rs` `emptied()`, `new_symbol()`, `Shape::find()`, `Shape::landing()`, `plain_landing()`, `hint_rows()`, `text_on_other_rows()` | `framework/crates/kernel/src/runtime/agent/typist/mod.rs` `msg_33_a_message_waits_for_the_person_s_last_key_and_a_still_input`, `msg_33_what_the_driver_asks_for_goes_in_once_before_the_message`, `msg_33_a_first_message_goes_where_its_symbol_shows_alone_between_steady_rows`, `msg_33_a_symbol_that_never_left_uses_up_no_probe`, `msg_33_a_message_goes_into_a_box_whose_prompt_changed`, `msg_33_a_symbol_that_never_shows_is_not_typed_again`, `msg_33_a_message_goes_without_its_final_line_breaks_where_its_rule_says_so`, `msg_33_a_symbol_beside_a_draft_goes_again_once_its_box_is_empty`, `msg_33_a_hint_without_color_after_a_draft_keeps_the_message_out`, `msg_33_a_draft_with_a_colored_first_line_takes_only_the_symbol_again`, `msg_33_a_draft_that_goes_while_its_symbol_is_taken_back_lets_the_message_in`, `msg_33_a_symbol_sent_with_its_draft_is_a_partial_write`, `msg_33_a_symbol_beside_a_draft_stays_out_of_its_empty_lines_and_other_boxes`, `msg_33_a_symbol_outside_a_box_takes_no_other_probe`, `msg_33_a_symbol_typed_over_half_a_frame_lands_by_the_last_whole_one`, `msg_33_an_input_on_the_last_row_is_compared_as_it_shows`, `msg_33_a_symbol_beside_a_draft_that_half_a_frame_hid_is_taken_back`, `framework/crates/kernel/src/runtime/agent/actor/delivery.rs` `a_submission_intent_waits_for_reading_and_can_be_revoked_before_issue`, `msg_33_claude_s_hint_takes_a_probe_and_then_the_message`, `msg_33_a_symbol_typed_between_the_pieces_of_a_frame_gets_its_message`, `msg_33_a_cli_slow_to_draw_after_each_key_gets_its_message`, `framework/crates/kernel/src/interface/input_box.rs` `msg_33_an_old_symbol_is_not_new_because_the_text_around_it_changed`, `msg_33_a_new_symbol_is_found_beside_old_ones_with_the_cursor_hidden`, `msg_33_a_symbol_lands_in_a_known_empty_box_right_after_its_left_text`, `msg_33_a_symbol_with_no_box_to_compare_needs_a_bare_row_a_blank_before_it_and_steady_neighbors`, `msg_33_a_hint_that_wraps_goes_from_all_its_rows`, `msg_33_the_box_is_found_after_output_moves_it_down`, `msg_33_a_footer_under_the_blank_row_below_a_box_is_not_in_it`, `msg_33_empty_lines_do_not_end_a_box_with_a_border_on_every_row`, `msg_33_a_ticking_timer_and_a_narrower_window_keep_the_box`, `msg_33_words_beside_a_box_with_a_left_border_are_not_its_text`, `msg_33_a_symbol_on_an_empty_line_of_a_draft_landed_beside_text`, `framework/crates/drivers/src/opencode/mod.rs` `msg_33_a_symbol_under_a_recorded_draft_lands_beside_text`, `framework/crates/drivers/src/kiro-cli/tests/keys.rs` `msg_33_a_message_goes_into_a_box_whose_hint_wraps`, `framework/crates/drivers/src/qoder/tests/keys.rs` `msg_33_a_message_goes_into_a_box_whose_hint_wraps`, `framework/crates/drivers/src/qwen/mod.rs` `msg_33_a_hidden_cursor_needs_the_focus_before_a_message` | implemented |
| MSG-34 | THE typist MUST press Enter only once the box's rows changed after the paste and stayed still for 200 ms, or for the CLI's `typing.enter_ms` where that is longer, no dialog shows, a CLI that reads console input records had the transfer estimate, and the box has not lost the message (MSG-36). | `framework/crates/kernel/src/runtime/agent/typist/posting.rs` `submit()` | `framework/crates/kernel/src/runtime/agent/typist/mod.rs` `msg_36_enter_waits_for_the_paste_to_show_and_the_box_to_stand_still`, `msg_34_a_cli_s_own_wait_can_only_lengthen_the_one_before_enter`, `framework/crates/drivers/src/codex/tests/delivery.rs` `msg_34_codex_gets_its_enter_over_a_wrapped_draft_without_paint`, `msg_34_codex_gets_no_enter_over_a_draft_a_person_edited`, `framework/crates/drivers/tests/input_box.rs` `msg_34_recorded_boxes_across_wraps_folds_and_scrolling` | implemented |
| MSG-35 | THE typist MUST confirm delivery only if the CLI, which was not reporting work at Enter, starts reporting work after it or a frame read after Enter shows the original box without the message. THE typist MUST treat the box as clear only when it is visible, reads as empty or as a possible hint, and either matches its contents before the first symbol exactly or contains neither the symbol nor any sequence of eight consecutive visible characters from the message. WHEN the typist confirms delivery, THE daemon MUST store the box. WHEN a new run starts, THE daemon MUST discard the stored box from the previous run. A display timeout MUST NOT confirm delivery. | `framework/crates/kernel/src/runtime/agent/typist/posting.rs` `confirm()`, `framework/crates/kernel/src/interface/input_box.rs` `Shape::cleared()`, `framework/crates/kernel/src/runtime/agent/actor/end.rs` `restart_screen()` | `framework/crates/kernel/src/runtime/agent/typist/mod.rs` `msg_35_only_work_reported_after_enter_or_the_box_shown_empty_after_it_confirms`, `framework/crates/kernel/src/interface/input_box.rs` `msg_35_a_tall_message_is_cleared_only_once_the_box_shows_without_it`, `msg_35_the_hint_the_box_showed_before_the_message_is_not_the_message`, `framework/crates/kernel/src/runtime/agent/actor/output.rs` `msg_35_the_hint_shown_before_a_message_confirms_it_while_the_cli_works`, `msg_35_a_new_run_forgets_the_box_of_the_run_before`, `framework/crates/kernel/src/runtime/agent/actor/delivery.rs` `msg_35_a_display_timeout_cannot_confirm_an_open_update`, `framework/crates/kernel/src/runtime/agent/actor/keys.rs` `a_person_s_enter_over_an_edited_message_does_not_confirm_the_original` | implemented |
| MSG-36 | THE typist MUST send Enter at most once per automatic delivery and MUST NOT repeat the message body. IF the box is already clear under MSG-35 when Enter is due, THEN THE typist MUST NOT send Enter for that delivery, even if the message reappears. | `framework/crates/kernel/src/runtime/agent/typist/posting.rs` `submit()`, `without_message()` | `framework/crates/kernel/src/runtime/agent/typist/mod.rs` `msg_36_a_box_read_empty_before_enter_takes_no_enter`, `framework/crates/drivers/src/opencode/tests/output.rs` `msg_36_a_message_folded_after_its_symbol_with_the_cursor_hidden_takes_its_enter`, `msg_36_opencode_takes_a_message_that_ends_in_line_breaks`, `framework/crates/drivers/src/codex/tests/delivery.rs` `msg_36_codex_console_enters_only_after_a_frame_shows_the_paste` | implemented |
| MSG-37 | THE typist MUST report the actual writes and MUST preserve failed pastes except for the symbol in MSG-33. WHEN settling a message, THE typist MUST NOT settle a tool call whose write is still pending. After a completed Enter it MUST release the next delivery. | `framework/crates/kernel/src/runtime/agent/typist/posting.rs` `fail_batch()`, `framework/crates/kernel/src/runtime/agent/typist/mod.rs` `Typist::stalled()`, `Typist::paste_closer()`, `framework/crates/kernel/src/runtime/agent/terminal.rs` | `framework/crates/kernel/src/runtime/agent/terminal.rs` `msg_37_a_short_write_finishes_the_character_before_the_marker_and_keys`, `msg_37_omp_s_paste_cut_inside_a_record_closes_with_key_records`, `framework/crates/kernel/src/runtime/agent/actor/output.rs` `msg_30_a_blocked_screen_stops_the_rest_of_a_paste`, `framework/crates/kernel/src/runtime/agent/typist/mod.rs` `msg_33_a_symbol_that_stays_after_its_backspace_is_a_partial_write` | implemented |
| MSG-38 | THE daemon MUST deliver while the agent is working and MUST hold delivery while the CLI is starting (MSG-28). WHEN an automatic write is pending, THE daemon MUST read all the output available on its first attempt at that write and MUST then check the input box again. IF the box can still accept the write, THEN THE daemon MUST NOT wait for later output. | `framework/crates/kernel/src/runtime/agent/actor/delivery.rs` `delivery_can_issue()`, `framework/crates/kernel/src/runtime/agent/actor/start.rs` `starting()`, `framework/crates/kernel/src/runtime/agent/terminal.rs` `ready_checked_input()`, `ready()` | `framework/tests/tests/providers.rs` `messages_of_every_size_reach_grok`, `framework/tests/tests/notices.rs` `codex_uses_enter_for_delivery_while_working`, `framework/crates/kernel/src/runtime/agent/actor/delivery.rs` `continuous_complete_composer_output_leaves_a_write_turn`, `msg_38_after_a_split_frame_the_symbol_does_not_wait_for_later_output`, `msg_38_after_a_split_frame_the_body_does_not_wait_for_later_output`, `msg_38_after_a_split_frame_enter_does_not_wait_for_later_output`, `framework/crates/kernel/src/runtime/agent/actor/output.rs` `msg_38_a_cli_that_keeps_drawing_does_not_hold_the_rest_of_a_message`, `framework/crates/kernel/src/runtime/agent/terminal.rs` `msg_38_each_part_of_a_message_waits_only_for_the_output_ready_at_first` | implemented |
| MSG-39 | THE daemon MUST treat attached and structured keys alike and MUST count every key but a terminal report for MSG-29 once it goes on to the CLI. It MUST hold attached keys during an automatic paste for at most the transfer estimate plus 2.7 seconds. A key of the person's that goes on to the CLI while a message is in the box, other than an answer to a question, MUST stop its automatic submission. THE daemon MUST check all CLI output available when it wrote the key and MUST count the key as an answer only if the question was still open at that point. An answer MUST NOT confirm delivery or replace the typist's Enter. IF the daemon sends two or more keys after the CLI last displays or reports the question but before the daemon sees it close, THEN THE typist MUST NOT press Enter unless the visible characters in the box match those of the entire message in order. | `framework/crates/kernel/src/runtime/agent/actor/keys.rs` `write_external_input()`, `paste_holds_keys()`, `framework/crates/kernel/src/runtime/agent/person.rs` `last_key()`, `framework/crates/kernel/src/runtime/agent/terminal.rs` `settle_draft_edits()`; `framework/crates/kernel/src/interface/input_box.rs` `Shape::holds_only()` | `framework/crates/kernel/src/runtime/agent/actor/keys.rs` `msg_39_a_key_in_the_same_packet_as_a_report_is_the_person_s_last_key`, `a_person_s_enter_over_an_edited_message_does_not_confirm_the_original`, `framework/crates/kernel/src/runtime/agent/actor/output.rs` `msg_39_an_enter_that_answers_a_question_leaves_the_message_its_own`, `framework/tests/tests/messages.rs` `msg_39_a_key_during_a_waiting_send_goes_only_to_the_persons_draft` | implemented |
| MSG-40 | Retired. See MSG-34. | | | retired |
| MSG-41 | THE daemon MUST leave unfinished pastes unconfirmed on recovery and MUST use the box that the replaced daemon stored for the run. | `framework/crates/daemon/src/bus/messages/restart.rs`, `framework/crates/kernel/src/runtime/agent/typist/mod.rs` | `framework/tests/tests/messages_restart.rs` `msg_41_a_restart_leaves_the_entire_visible_message_alone`, `msg_41_a_draft_kept_across_a_crash_holds_the_next_message`, `framework/crates/kernel/src/runtime/agent/actor/keys.rs` `msg_41_a_damaged_or_missing_box_counts_as_none`, `msg_41_a_stored_box_counts_for_its_run_alone` | implemented |
| MSG-42 | WHEN a newer daemon takes over, THE daemon MUST settle a begun paste first, MUST NOT begin another, and MUST leave queued messages to the next daemon. THE outgoing daemon MUST immediately close a partially written paste before forwarding the person's keys, even if a question is open. | `framework/crates/daemon/src/records/lifecycle/takeover.rs` `hand_over()`, `framework/crates/kernel/src/runtime/agent/typist/mod.rs` `hold_pastes()`, `framework/crates/kernel/src/runtime/agent/terminal.rs` `close_paste()` | `framework/tests/tests/takeover_messages.rs` `msg_42_a_message_waiting_as_the_daemon_before_drains_is_typed_by_the_next_daemon_alone`, `framework/crates/kernel/src/runtime/agent/typist/mod.rs` `msg_42_a_takeover_drains_the_body_and_enter_of_a_started_paste` | implemented |
| MSG-43 | WHEN a run is recovered, THE daemon MUST read its input from the screen its log replays, MUST close any incomplete frame at the end of the log if the terminal has no unread output, and MUST NOT count a run whose state is not known yet as starting. | `framework/crates/kernel/src/runtime/agent/actor/mod.rs` `begin()`, `framework/crates/kernel/src/runtime/agent/actor/start.rs` `starting()` | `framework/crates/kernel/src/runtime/agent/actor/end.rs` `msg_43_a_recovered_agent_s_input_reads_the_screen_it_recovers`, `msg_43_a_frame_whose_end_a_crash_lost_ends_with_the_log` | implemented |
| MSG-44 | WHEN the recipient is on another machine, THE sender's daemon MUST forward one `agent.send` request identifying the exact recipient, and THE recipient's daemon MUST save the message in its own store. | `framework/crates/daemon/src/bus/delivery/mod.rs` `admit_send()` | `framework/tests/tests/machines_agents.rs` `life_5_msg_44_two_machines_start_message_attach_and_stop_the_same_agent` | implemented |
| MSG-45 | IF a forward with a request ID ends with an unknown outcome, THEN THE sender's daemon MUST reopen the route and forward once more with the same request ID. | `framework/crates/daemon/src/bus/delivery/mod.rs` `admit_send()` | `framework/tests/tests/machines_messages.rs` `msg_45_net_21_a_cross_machine_send_replays_its_original_settlement_after_reconnect` | implemented |
| MSG-46 | Retired. See NET-18. | | | retired |
| MSG-47 | Retired. See NET-18. | | | retired |
| MSG-48 | THE daemon MUST decide the state in this order: Ended; blocked or error evidence; a question or menu; unavailable tools; Just finished; Working, held 2 s; Starting; Idle; Error (`not_ready`); Unknown. WHILE the daemon is answering a startup question under SEC-4, IT MUST publish Starting for that question (START-45) and MUST continue to block message delivery (MSG-30). WHEN a shell prompt marker (`OSC 133 ; A`) appears in the output of a custom program, THE daemon MUST clear any working or blocked state. WHEN the marker appears in the output of a CLI that Facade Framework started using that CLI's rule, THE daemon MUST leave the state unchanged. WHILE a CLI's state is read around its message input, THE reader MUST take a working line only from the input's edge or above it, a sign-in or approval cue only where no input shows, and each from any distance. WHEN the published state is Idle or Just finished and the decided state becomes Unknown, THE daemon MUST keep publishing the earlier state until the decided state changes or 2 s pass, and MUST NOT let that change any of its own decisions. After a person's keys from an attached terminal, until Facade next types into the CLI or a new run starts, the state last sent to clients also counts as the published state here, so a state decided after those keys and not yet sent, such as Working reported for an exit command, does not end the hold. | `framework/crates/kernel/src/runtime/agent/state.rs` `StateTracker::read()`, `take_event()`, `UnknownHold`; `framework/crates/kernel/src/runtime/agent/actor/report.rs` `record_state()`; `framework/crates/kernel/src/runtime/agent/actor/keys.rs` `take_keys()`; `framework/crates/kernel/src/runtime/agent/actor/delivery.rs` `type_next()`; `framework/crates/kernel/src/runtime/agent/mod.rs` `Shared::show()`; `framework/crates/kernel/src/interface/reading.rs` `composer_state()`, `input_edge()` | `framework/crates/kernel/src/runtime/agent/state.rs` `each_state_comes_before_the_ones_after_it`, `msg_48_idle_or_just_done_outlasts_an_unknown_reading_by_two_seconds`, `msg_48_an_unknown_reading_after_any_other_state_is_published_at_once`, `msg_48_a_starting_cli_publishes_each_reading_as_it_is`, `msg_48_after_a_persons_keys_the_state_last_sent_counts_too`, `msg_48_a_shell_prompt_mark_ends_only_a_custom_programs_work`; `framework/crates/drivers/src/claude/tests/end.rs` `msg_48_claude_keeps_its_card_through_a_persons_exit`, `msg_48_claude_exiting_from_facade_typing_is_published_as_before`, `msg_48_facade_typing_after_a_persons_keys_compares_the_recorded_state_again`, `msg_48_a_typist_step_that_writes_nothing_is_not_facade_typing`, `msg_48_claude_working_on_a_persons_prompt_is_published`, `msg_48_an_idle_not_yet_sent_still_holds_after_a_persons_keys`; `framework/tests/tests/states.rs` `msg_48_a_cli_that_clears_its_screen_to_exit_shows_no_unknown`, `msg_48_a_screen_unreadable_for_over_two_seconds_is_unknown`; `framework/crates/kernel/src/interface/reading.rs` `msg_48_the_input_is_the_line_the_cursor_is_on` | implemented |
| MSG-49 | WHEN a person presses Enter outside a question or menu, THE daemon MUST count that keystroke as a request in every supported encoding, even if the card shows no line. WHEN a turn ends while no viewer is attached and the run was asked something, THE daemon MUST show Just finished until a viewer attaches. | `framework/crates/kernel/src/runtime/agent/actor/keys.rs` `take_keys()`, `framework/crates/kernel/src/runtime/agent/actor/enter.rs` `enters()`, `framework/crates/kernel/src/runtime/agent/state.rs` `TurnProgress::advance()`, `framework/crates/kernel/src/runtime/agent/actor/viewers.rs` `add_viewer()` | `framework/crates/kernel/src/runtime/agent/actor/enter.rs` `msg_58_an_enter_in_each_encoding_ends_the_line`, `framework/tests/tests/states.rs` `a_turn_is_working_then_just_done_until_a_terminal_shows_the_agent` | implemented |
| MSG-50 | Retired. See DAPI-19. | | | retired |
| MSG-51 | Retired. See MSG-36 and MSG-38. | | | retired |
| MSG-52 | Retired. No rule replaces it. | | | retired |
| MSG-53 | Retired. See MSG-30, MSG-33 and MSG-59. | | | retired |
| MSG-54 | WHEN a message that never went in fails, THE daemon MUST name the reason by what the box showed last: `input_draft` for text, `input_interaction` for a dialog, `input_unknown` for no box recognized and `timeout` for an empty box. WHEN the daemon settles a delivery, it MUST omit `seen`. WHEN it returns a delivery settled by an earlier daemon, it MUST preserve any stored `seen` value. THE daemon MUST log one warning per failed message with its sender, number, recipient and reason. WHERE the typist reports the failure, THE warning MUST also include the input reading and the CLI and, if available, the position in the recipient's screen log. | `framework/crates/kernel/src/runtime/agent/typist/posting.rs` `Seen::reason()`, `framework/crates/kernel/src/runtime/agent/typist/mod.rs` `FailureNote::line()`, `framework/crates/kernel/src/runtime/agent/actor/delivery.rs` `log_failed_deliveries()`, `framework/crates/daemon/src/bus/messages/settle.rs` `Deliveries::settle_open()` | `framework/crates/kernel/src/runtime/agent/typist/mod.rs` `msg_33_a_symbol_beside_a_draft_stays_out_of_its_empty_lines_and_other_boxes`, `framework/crates/kernel/src/runtime/agent/actor/delivery.rs` `msg_54_no_screen_and_an_open_update_report_an_unknown_input`, `framework/crates/drivers/src/codex/tests/delivery.rs` `codex_on_windows_line_break_is_never_recorded_as_delivered`, `framework/tests/tests/messages.rs` `msg_54_a_suspended_paste_reports_why_it_holds_delivery` | implemented |
| MSG-55 | WHEN a paste begins, THE typist MUST allow the transfer estimate plus 29.5 seconds, capped at 300 seconds. It MUST NOT extend the deadline on redraws. | `framework/crates/daemon/src/bus/messages/handle.rs` `begin_paste()`, `framework/crates/kernel/src/runtime/agent/typist/mod.rs` `Batch::new()` | `framework/crates/kernel/src/runtime/agent/typist/mod.rs` `msg_55_transfer_estimate_moves_the_deadline_once_and_never_past_the_ceiling` | implemented |
| MSG-56 | THE actor MUST take the text of a person's line from what the message box shows of it (MSG-60) and MUST NOT take it from the keys or from outside the box. | `framework/crates/kernel/src/runtime/agent/card.rs` `CardReader::enter()`, `CardReader::frame()` | `framework/crates/kernel/src/runtime/agent/actor/enter.rs` `msg_58_keys_no_box_showed_are_not_said`, `framework/tests/tests/states.rs` `a_line_pasted_into_again_is_said_with_each_paste_where_it_went` | implemented |
| MSG-57 | IF the draft changes after Enter, THEN THE typist MUST NOT repeat Enter, erase or rewrite it. | `framework/crates/kernel/src/runtime/agent/typist/posting.rs` `confirm()` | `framework/crates/kernel/src/runtime/agent/typist/mod.rs` `msg_57_a_changed_draft_is_left_alone` | implemented |
| MSG-58 | WHEN another Enter of the person's goes on with no key since, THE actor MUST go on over a line the CLI has not taken. WHEN a person's Enter, in any encoding, goes on and no recognized dialog or menu shows, THE actor MUST take the line the box shows in the last complete frame, or, WHERE no complete frame was drawn after their last key, what it shows after the Enter, and MUST say it at the first frame after the Enter that shows the box empty or, with the cursor right after the box's left text, text that does not start with the line, within four seconds of the Enter. After the Enter, it MUST NOT take the line's text from a frame where the cursor is right after the box's left text. It MUST take none WHERE no key of the person's own went on since their last Enter outside a dialog or menu, the box in that frame shows what it showed before the line's first key, reads empty or is not found, or the Enter sends a message's paste left in the input, and MUST end a line unsaid at any other key after its Enter, a message's paste, a tool's or a start's write, the end of the person's input or a new run. | `framework/crates/kernel/src/runtime/agent/actor/keys.rs` `external_keys()`, `framework/crates/kernel/src/runtime/agent/actor/enter.rs` `follow_held_enter()`, `card_entered()`, `keys_follow_enter()`, `framework/crates/kernel/src/runtime/agent/enter.rs` `TypedLine::entered()`, `TypedLine::saw()`, `TypedLine::follow()`, `framework/crates/kernel/src/runtime/agent/card.rs` `CardReader::enter()`, `CardReader::frame()`, `CardReader::end_line()` | `framework/crates/drivers/src/devin/tests/enter.rs` `devin_on_macos_says_a_line_entered_before_it_drew_it`, `framework/crates/kernel/src/runtime/agent/actor/enter.rs` `a_line_drawn_just_before_an_update_that_clears_it_is_said`, `a_line_taken_after_4_seconds_is_not_said_nor_kept_for_the_next_line`, `msg_58_keys_no_box_showed_are_not_said`, `msg_58_text_a_tool_types_starts_no_line`, `msg_58_an_enter_that_sends_a_message_left_in_the_box_says_no_line`, `msg_58_a_menu_after_a_late_enter_gives_the_line_no_text`, `msg_58_a_frame_with_no_box_does_not_show_the_line_taken`, `msg_58_an_enter_the_cli_ignores_says_nothing_where_only_another_row_changes`, `msg_58_a_key_after_the_enter_ends_the_line`, `msg_58_a_line_that_ends_in_a_backslash_is_said_once_the_box_empties`, `msg_58_an_enter_that_leaves_the_line_in_the_box_says_nothing`, `msg_58_an_enter_in_each_encoding_ends_the_line`, `msg_58_another_enter_in_any_encoding_goes_on_over_the_line_the_cli_did_not_take`, `msg_58_an_enter_after_a_frame_with_no_box_takes_no_line`, `msg_58_a_hint_in_the_default_color_after_the_enter_says_the_line`, `msg_58_a_hint_after_another_key_or_a_paste_says_nothing`, `msg_58_a_line_still_being_drawn_takes_no_text_from_a_hint`, `framework/crates/kernel/src/runtime/agent/enter.rs` `msg_58_the_first_empty_box_says_the_line_once`, `msg_58_text_the_cursor_stands_before_is_a_hint_unless_it_starts_with_the_line`, `msg_58_a_line_past_its_deadline_waits_only_while_the_box_shows_it`, `msg_58_a_delivery_ends_the_line_and_a_lone_escape_keeps_it`, `msg_58_a_line_drawn_after_its_enter_is_said_as_drawn`, `framework/crates/kernel/src/runtime/agent/card.rs` `msg_58_an_enter_takes_the_line_only_where_a_key_changed_the_box`, `msg_58_a_key_that_changed_only_the_end_of_a_long_line_counts`, `msg_58_an_enter_takes_no_line_after_a_frame_with_no_box`, `framework/tests/tests/states.rs` `a_line_the_person_clears_is_not_said_nor_its_paste` | implemented |
| MSG-59 | WHEN a control of the CLI rule's dialogs matches, THE reader MUST report a menu, keeping any more specific wait kind. It MUST consider complete multi-key filter controls throughout the screen. WHILE no message input is visible, THE reader MUST recognize a fixed sign-in notice anywhere on the screen. WHILE the message input is visible, THE reader MUST recognize the notice only in the block of nonblank rows immediately above the input or in the area below the input's frame. A miss MUST NOT authorize a write. | `framework/crates/kernel/src/interface/reading.rs` `read_wait()`, `control_row()`; `framework/crates/drivers/src/claude/mod.rs` and `framework/crates/drivers/src/copilot/mod.rs` `shown_wait()` | `framework/crates/drivers/tests/reading.rs` `msg_59_replay_dialogs_and_ordinary_screens`, `framework/crates/drivers/src/claude/mod.rs` and `framework/crates/drivers/src/copilot/mod.rs` `msg_59_its_sign_in_notice_counts_beside_the_input_and_a_quote_does_not`, `framework/crates/kernel/src/runtime/agent/actor/output.rs` `msg_30_controls_in_the_message_being_typed_read_as_a_dialog` | implemented |
| MSG-60 | THE actor MUST read the person's line in each complete frame that no synchronized update may still change, from the stored box, else the learned one, without its left text, edges and dim text. WHERE the cursor shows in the box past its left text or the box's start is off the screen, it MUST also leave out the text after the cursor if the box shows text before the cursor and all text after it, to the end of the box, is in colors other than the default that no text before it has, dim text not counted; elsewhere it MUST leave out colored text, but WHILE the cursor is hidden and the color of a hint seen just before a line's first key is known, only text in the last such color. It MUST go on from a row the terminal wrapped at the next row's first column, join a row whose text reaches the box's right edge to the next with nothing between them and other rows with a space, and keep at most 256 code points, ending a longer line with `…`; WHILE the box's start is off the screen, it MUST keep what the box showed last with its start and end it with `…`; it MUST begin with `…` a line whose start never showed and leave out the spaces and edges that start each of its rows. | `framework/crates/kernel/src/interface/input_box.rs` `Shape::card_read()`, `Shape::card_line()`, `Hint::read()`, `framework/crates/kernel/src/runtime/agent/card.rs` `CardReader::start()`, `Shown::see()`, `framework/crates/kernel/src/runtime/agent/actor/output.rs` `feed_cli_output()`, `end_sync()`, `framework/crates/kernel/src/runtime/agent/actor/enter.rs` `card_follow_frame()` | `framework/crates/drivers/tests/input_box.rs` `msg_60_61_the_recorded_screens_read_as_typed_in_a_learned_box`, `framework/crates/kernel/src/interface/input_box.rs` `msg_60_a_row_the_terminal_wrapped_goes_on_from_its_first_column`, `msg_60_rows_under_the_first_keep_text_before_its_column`, `msg_60_a_row_joins_the_next_directly_only_where_it_reaches_the_last_column`, `framework/crates/kernel/src/runtime/agent/card.rs` `msg_60_the_card_keeps_the_first_256_characters_the_box_showed`, `msg_60_a_start_off_the_screen_leaves_what_the_box_showed_with_it`, `framework/crates/kernel/src/runtime/agent/actor/enter.rs` `msg_60_a_long_line_is_said_as_its_first_256_characters`, `a_line_drawn_just_before_an_update_that_clears_it_is_said`, `msg_60_a_box_whose_upper_edge_changed_is_read_from_the_screen_s_top`, `msg_60_with_the_cursor_hidden_only_the_hint_s_color_is_left_out`, `msg_60_a_completion_after_the_cursor_is_left_out` | implemented |
| MSG-61 | WHILE no delivery has stored the input box, THE actor MUST learn its location once by comparing the complete frame immediately before the person's first keystroke on a line with a later complete frame that shows a change. THE later frame MUST appear before the line ends and within four seconds of that keystroke. THE row used to locate the input MUST have changed. It MUST be below the top row and have an unchanged prefix containing no letters or digits. WHILE the cursor is hidden, other rows can have changed too only WHERE the earlier frame showed a hint at the cursor or each of them lies below that row and only lost dim or colored text. WHEN a new run starts, THE actor MUST discard the location it learned from the person's typing in the previous run. | `framework/crates/kernel/src/interface/input_box.rs` `Shape::typed()`, `framework/crates/kernel/src/runtime/agent/card.rs` `after_key()`, `CardReader::start()`, `CardReader::frame()`, `framework/crates/kernel/src/runtime/agent/actor/end.rs` `restart_screen()` | `framework/crates/drivers/tests/input_box.rs` `msg_60_61_the_recorded_screens_read_as_typed_in_a_learned_box`, `framework/crates/kernel/src/interface/input_box.rs` `msg_61_a_box_is_learned_from_the_cursor_s_row_once_it_changes`, `framework/crates/kernel/src/runtime/agent/actor/enter.rs` `msg_60_a_long_line_is_said_as_its_first_256_characters`, `msg_61_a_box_is_learned_from_the_cursor_s_row_not_from_output_that_changed_first`, `msg_61_a_new_run_learns_its_box_anew`, `msg_61_a_key_that_replaces_a_hint_teaches_the_box_though_other_rows_change` | implemented |

### Details

Facts the rules above do not state:

- **MSG-1** A managed agent receives replies as input only after its turn ends. If `send_message` waited for a reply, it
  would hold that turn open.
- **MSG-8** The Shell sets `allow_unsupported_receipt` in every `agent.send`. Only a Terminal client can set it. Without
  that flag, the daemon refuses sends to custom programs, just as it does for MCP.
- **MSG-9** In a new store, message numbers start at 1. A reference such as `m42@devbox` must never be reassigned to
  another message.
- **MSG-10** Recording the start of each paste before writing to the terminal prevents the daemon from typing a message
  twice after a restart. On restart, the daemon finds at most one unfinished paste per agent. It marks a pending message
  to an ended agent as failed with reason `ended`. If the paste had not begun, nothing was typed. Otherwise, the daemon
  cannot tell how much text reached the terminal or whether Enter was sent. A pending message to a Guest or to an agent
  whose record this build cannot read stays in the inbox until it is read or its deadline passes. The daemon tries to
  save the outcome before reporting it. If the write fails, it still reports the outcome to the sender, except for a
  paste the daemon recorded as started but never wrote to the terminal. After a restart, the daemon sees only the last
  state it saved for that message.
- **MSG-11** An agent or Guest whose name is known appears as `Name (address)`. The sender appears as
  `command line (cN@machine)` for `facade send -r` and as `command line` for other Shell sends. The reply header
  includes `· in reply to mK` if the original message is on the same machine as the recipient of the reply. Otherwise,
  it includes `· in reply to mK@machine`.
- **MSG-12** Both `m42` and `#m42` refer to message 42 on the replying agent's machine.
- **MSG-13** In `cN@machine`, `N` is the number of the original message (`mN`) in the replying agent's inbox. `machine`
  identifies that agent's machine. When no machine is specified, `cN` and `#cN` refer to the same address. The daemon
  treats a message to a command-reply address as a reply to the command even if the address is also an agent's name.
- **MSG-17** For a managed agent with terminal message delivery, a waiting `read_messages` call would compete with
  delivery to the CLI's input box.
- **MSG-18** An MCP `send_message` call has up to 29.5 seconds to reach the recipient's daemon, including any time
  needed to wake that machine. For an Inbox send, a separate 29.5-second delivery period begins when that daemon saves
  the message. A failure notice can therefore arrive a minute or more after the call begins. For a plain `facade send`,
  `-t` limits how long the Shell waits for the message to be saved. It does not change the delivery deadline. The MCP
  tool description rounds 29.5 seconds to 30.
- **MSG-19** The daemon withdraws the message so that it cannot surprise the recipient later and the sender can send it
  again safely. If the send had a request ID, a hidden receipt without the text remains.
- **MSG-22** Notices report facts about other agents, and those facts must remain readable.
- **MSG-23** `Not delivered` says that the message cannot arrive any more, so the sender can send it again. Everything
  else is `Delivery unconfirmed`, and the sender should check the terminal first. The notice is a message like any other,
  from `facade`. A notice that fails is not reported in turn. The recipient's machine reports the failure and the sender's
  machine writes the text. The title names the recipient as a message header names its sender, such as `Cedar (a2@mac)`.
  The notice between two machines does not carry the name. The sender's machine takes it from the other machine's agent
  list, which it has while the two are connected.
- **MSG-28** The typist sends the first prompt first and then one message at a time in number order. No message goes in
  while the CLI is starting: until it has shown or reported a state, at most until its start window ends (START-44). The
  first prompt also waits until the CLI is idle and for the answer to a question (START-42). Whether Facade Framework's
  tools have connected does not count. If the screen shows that startup is still in progress, as when Pi downloads fd or
  ripgrep, the typist holds each message until that indication clears or the message expires, even if the CLI has
  reported a state or its start window has ended.
- **MSG-29** Give the person's input priority. Never type a message into text in the message box and never erase that
  text. Only the screen tells what the box holds (MSG-33). The person's keys only tell that someone is typing, whatever
  they are. A message begins only once the person's last key went on to the CLI 2.5 seconds before (MSG-39). While the
  box shows text the message waits, and at its deadline it fails as `input_draft` with nothing typed. Keys never move a
  message's deadline. The typist erases only its own symbol (MSG-33). The 2.5-second delay gives the CLI time to display
  what the person typed. If the CLI takes longer, the message symbol may appear before the person's text.
- **MSG-30** A reported wait, a specific question, a dialog of the CLI's rule, or a sign-in, trust or permission screen
  that the rule's status patterns read as blocked (MSG-48) holds delivery. Such a screen is a dialog wherever these
  rules speak of one, also once the CLI has sent reports. Check again before each write. A `blocked` report
  pauses delivery immediately, even if the driver delays showing the wait on the card. A later report can
  withdraw the wait. The driver can also resolve it by recognizing idle input or a finished turn in a
  complete, ordinary frame that began after the report. An unchanged input box, a title change alone or a
  frame already in progress when the report arrived cannot resolve the wait (MSG-30).
  When a native wait ends, a complete ordinary frame already on screen returns the next
  key to the person immediately. Automatic writes still wait up to 200 ms for another frame. A visible dialog still
  holds delivery. A question that opens while the typist holds the person's keys for a paste (MSG-39) takes them at
  once. Forward new answers in order while delivery waits for the question. If a question opens after the typist writes
  the symbol but before it starts the body, the typist stops and reports `interaction_after_write` (MSG-37). If the
  question interrupts a write between chunks of the body, the typist stops and reports `submission_unconfirmed`. A
  question after the rest went holds Enter. Enter goes only once the question has closed and MSG-34 allows it. A
  question still open at the deadline leaves the message `submission_unconfirmed`. A question after Enter makes it
  `interaction_after_write`. Never repeat the paste or Enter (MSG-36). A dialog match without a specific kind affects
  Waiting for you (MSG-48), the startup clock (START-45) and the reason reported at expiry.
- **MSG-33** A message goes into the message box: its symbol first, the rest once the symbol showed alone in an empty
  box, and one Enter after that (MSG-34). The same steps serve every CLI. A message begins once the CLI is alive and not
  starting (MSG-28), no dialog or native wait shows (MSG-30), the person's last key came 2.5 seconds before (MSG-29),
  and the watched rows were still for 200 ms. The typist then asks the CLI's driver whether the current frame shows
  that typing can begin. The driver can specify bytes that the CLI needs from its terminal first. The typist writes
  those bytes once and asks again. It writes the bytes again only if the driver did not request them for at least one
  intervening frame. If the driver keeps requesting the bytes until the deadline, delivery fails and no part of the
  message is typed. Only Qwen Code's driver requests bytes. When its terminal loses focus, Qwen Code hides the cursor.
  The screen no longer shows where the message would go. The driver requests a report that tells Qwen Code its
  terminal has focus. Qwen Code then shows the cursor in the input box. The watched rows are the stored box's rows, or
  the cursor's row where no box shows or none is stored. After the symbol they are its row and the box. After the rest
  of the message they are the
  box the symbol showed in, or every row down to the cursor where the message pushed the box's top off the screen. The
  rows right above and below a box are not watched, as a CLI can animate them. The typist measures stillness from the
  last key it wrote. It checks the watched rows only at the end of each read of the CLI's output. A read can end midway
  through a redraw, making the input box briefly disappear. When the watched rows return to their previous contents, the
  typist counts them as unchanged if they differed for less than 100 ms in total during the last 200 ms and no dialog or
  native wait intervened. A complete frame is required, an open synchronized update holds every write, and once
  bracketed paste was requested and then turned off, delivery waits for it to return. The box of the last message
  delivered is stored (MSG-35): the text left of the symbol in its row, and the rows right above and below that row. The
  reader works in the pane containing the cursor. A full-height vertical divider can separate a sidebar to its left.
  Locate the stored prompt and its surrounding rows near the bottom of the pane. A matching row below the input must
  be within five rows of the last text. Use the first match after the prompt to keep the footer out. When the
  same rows of padding surround the input, use the first and last such rows in the block so that blank lines
  within a draft stay in the box. Ignore whitespace when comparing rows. The rows match if their longest common
  subsequence covers at least half their average length.
  A visible cursor past the prompt or on a later input row shows a draft, even if the person typed only spaces.
  Otherwise the input reads empty when it shows no text. Any text may be a hint. A hidden cursor cannot reveal
  spaces alone. If no stored box is visible, check the visible cursor's row before probing. Once the new symbol
  appears, check its row even if the cursor is hidden. An empty line can continue text after a prompt on the
  previous row. Count that text as a draft when it lines up with the cursor. In a padded input box, look for
  text aligned with the row being checked. Ignore the area to the right of a change in background color. Aligned text above the row counts
  as a draft. Below the row, count only text above the last row of padding. Ignore those lower rows if text
  already follows the cursor or symbol on the row being checked. A hint can wrap onto the next row.
  If a stored box reads empty, the typist writes the symbol. If the box
  reads as text, the message waits. If the stored box shows a possible hint, if the stored box is not visible or if no
  box has been stored, the typist may write the symbol as a probe once per message, regardless of which keys the person
  pressed. The typist may probe again only if the previous probe for that message landed beside text and the same box
  now reads empty. The symbol is the first character of the message's heading. The typist writes it according to the
  terminal's bracketed paste mode. The daemon records the start of the paste before offering the symbol to the terminal.
  Until the terminal accepts the symbol, the typist rechecks the input on each new frame and after each keystroke that
  reaches the CLI. If the input now blocks delivery, the daemon clears the record that the paste has started. The typist
  then returns the message to the queue. The message keeps its original deadline. Offering the symbol does not count as
  a probe unless the terminal accepts it. To find the new symbol, the typist compares the screen with the frame just
  before the write. A CLI can draw a frame in two parts, with the input box in the second. On a busy computer, the
  typist may count the watched rows as still and write the symbol before the box appears. The typist looks for an
  earlier frame only if the cursor's row and every row below it are blank just before the write. It uses the most recent
  frame, if any, that showed text on or below the cursor's row in the 200 ms before the watched rows last changed. For
  this search, the typist keeps only the last frame from each period during which the watched rows remain unchanged.
  Because output can scroll, the typist skips any row whose text appeared anywhere in the frame it uses for comparison.
  Among the remaining rows, it first looks for a symbol immediately before the visible cursor. This match counts only if
  the visible cursor did not already follow a symbol at that row and column in that frame. Otherwise, the typist
  searches from bottom to top and from right to left for a symbol that cannot be an old one. A symbol in the same row
  and column may be the old one unless a letter or digit appeared to its right before and none does now. At different
  positions, the typist treats two symbols as a possible match if the text to their right contains a letter or digit in
  each frame and passes the same comparison used for rows. If the typist finds no new symbol, it sends no Backspace.
  Once the symbol shows and the watched rows were still for 200 ms, the screen tells where it landed. In the stored box,
  the symbol must stand right after the box's left text, where the cursor of an empty box stands, and nothing after it
  in the box may have a letter or digit. When no stored box is visible, the typist checks whether the symbol landed in
  an empty box. The symbol's row must contain no letters or digits. The symbol must be at the start of the row or
  immediately after a blank. The check for draft text on other rows must find none. The rows immediately above and below
  the symbol must each match the corresponding row above or below the cursor before the write, using the same comparison
  as for the stored box. For this check, the reader also ignores braille characters. A CLI can draw moving dots around
  an empty box and clear them on the first keystroke. A box that output pushed down keeps the rows beside it. A wrapped
  hint changes which rows can match below the symbol. In a narrow terminal, the box can shrink when the symbol replaces
  the hint. The typist looks at the cursor's row before the write. If the text at or to the right of the cursor contains
  a letter or digit, the typist counts consecutive rows immediately below the cursor's row as part of the hint. Each row
  must contain text. The row immediately below the symbol must match one of the counted rows or the first row after
  them. A status line can look like part of the hint but stay on the screen. The whole hint can also wrap below the
  prompt, with the cursor in its first row. If the row above the cursor held only the prompt, the typist also checks
  whether the symbol took the place of that row. Then the row above the symbol must match the row above the prompt, and
  the row below the symbol must match the first row after the hint. Before comparing these rows, the typist
  checks whether the symbol pushed draft text onto the next row. If the text from the cursor to the end of its row
  contained a letter or digit and now appears by itself on the row immediately below the symbol, the typist treats the
  symbol as beside a draft. This check ignores spaces and border characters. The first box may appear high on the
  screen, for example when the CLI starts. If the typist has stored a box but cannot find it, one additional check
  applies. The row immediately below the symbol must be no more than five rows above the last row with text. The prompt
  need not match the one in the stored box. For example, Codex shows `»` instead of `›` when the effort level is Ultra.
  If the symbol lands in an empty box, the typist writes the rest of the message and uses that box for the rest of the
  delivery. If the symbol appears beside text or outside a box, the typist retracts it with one Backspace. The typist
  normally waits for the symbol's row to show its previous contents. If the symbol landed beside a draft and the person
  sends or clears the draft during the retraction, the typist can instead check that the same box reads empty. In either
  case, the retraction is complete only when no new symbol is visible anywhere on the screen and the watched rows have
  been still for 200 ms. Until then, the write counts as partial. If the deadline passes first, the typist reports a
  partial write (MSG-37). Once the retraction is complete, the typist treats the message as unwritten and keeps its
  original deadline. Before writing the symbol again, the typist checks that the box reads empty and the watched rows
  have changed. If the draft disappears during the retraction, that counts as the required change. Otherwise, the
  watched rows must change after the retraction is complete. Before another probe, the typist checks whether the same
  input now reads empty. Find the earlier prompt even across blank lines, stopping at the top of the input.
  Without a prompt, require horizontal borders of equal width above and below the empty input box. Allow a
  faint or colored hint and skip its continuation rows. A hint in the default color can also identify an
  empty box. The prompt, cursor column and every row of the hint must match those in the complete frame
  just before the person's first keystroke on this line. A draft on an adjacent row or an unchanged empty
  input prevents another probe. A symbol that does not show is never written again. The message waits
  for it until the deadline, then fails with
  `submission_unconfirmed`. The rest of the message goes as one paste. Hand off a large paste in order, in chunks of a
  few KiB. Keep one pair of paste markers around the entire body. Each further chunk waits for a receipt and a fresh
  check (MSG-38). Use carriage returns for line breaks (on Windows, CLIs with a console rule get key presses instead),
  plus one trailing space when it ends in a visible character. The rules for Codex, Grok Build, Muse Code and OpenCode
  set `typing.windows.drop_final_breaks` to `true`. On Windows, if a message to one of these CLIs ends in whitespace
  that includes a line break, the typist removes all that whitespace before adding the usual space after the last
  visible character. On Windows, Oh My Pi's rule asks for key records: its whole paste, brackets and line breaks too,
  goes as key-down records. The typist still sends the Enter that follows the paste as a carriage return. Oh My Pi
  turns on win32-input-mode itself and keeps a paste's content as it arrives, and the console host makes each
  carriage return of a plain paste an Enter record, which would stay in the message as text. CLIs draw their input
  boxes in too many ways to describe them all. The typist learns the shape of the box from the screen when the
  message symbol appears alone in it.
- **MSG-34** Press Enter once the rows of the box changed after the paste and were then still for 200 ms, no dialog or
  native wait shows, a CLI that reads console input records had the transfer estimate for the text (MSG-55), and the box
  the symbol showed in has not lost the message (MSG-36). Some CLIs ignore Enter for a moment after a paste. A CLI's
  rule can lengthen the 200 ms with `typing.enter_ms`. Except when MSG-39 requires a check of the entire message, Enter
  does not wait for the message's content or for any mark on the screen. Enter goes to the cursor, and a question that
  no list knows can take it.
- **MSG-35** After Enter, the typist confirms delivery in either of two ways. The CLI, which was not reporting work when
  the typist sent Enter, starts reporting work, or a frame read after Enter shows that the message has left the box
  where its first symbol appeared. A work report already in the PTY when the typist sent Enter belongs to the previous
  turn, even if the typist reads it later.

  The box must be visible and read as empty or as a possible hint. If the box text exactly matches what the box
  displayed before the first symbol, including any hint, the typist treats the box as clear. Otherwise the box must
  contain neither the symbol nor any sequence of eight consecutive visible characters from the message. For this second
  check, ignore whitespace and the text and emoji variation selectors in both strings.

  On confirmation, the daemon saves the box for the next message. If the deadline passes without confirmation, the
  delivery fails with `submission_unconfirmed`. A new run in the same terminal starts with no stored box. A CLI can drop
  Enter, add a line break or put the message in its own queue, so neither a still screen nor a complete paste confirms
  delivery. The CLI decides when to pass a queued message to its model.
- **MSG-36** The typist sends Enter at most once per delivery and never repeats the body of the message. When Enter is
  due, the typist first checks whether the message has already left the box (MSG-35). If it has, the typist skips Enter
  for the rest of this delivery, even if the text reappears. A question may have taken the message, and the person may
  now be editing the input.
- **MSG-37** Report the actual writes, including a partial write if only the symbol or part of the body went through. Do
  not resume a partial write after a wait, takeover or expiry. Finish a partially written UTF-8 character immediately
  before the closing paste marker. Close an open bracketed paste when safe to do so, before releasing queued keys.
  Report an outstanding write with no receipt as unknown. A tool call can type an answer while a pasted message waits
  for Enter. The answer has its own write receipt. Settling the message does not settle the call. The call fails if the
  terminal does not accept the answer. Only the symbol in MSG-33 may be removed. What a failed delivery wrote stays in
  the box, where the next message reads it as text and waits (MSG-29). After a completed Enter, release the next message
  even if submission was not confirmed.
- **MSG-38** Working does not hold delivery. Starting holds it (MSG-28), and a native wait or a recognized dialog does
  (MSG-30). A known authentication, permission or question prompt holds delivery even without a native report, and also
  while the CLI's reports say something else. Before each write, the daemon reads all the output that was available when
  it first attempted that write. It then checks the input box again. If the box can still accept the write, the daemon
  proceeds without waiting for later output. If the output ends partway through a frame, the daemon still waits for the
  frame to finish. Just finished, Idle, Error and Unknown do not by themselves delay delivery. During startup, a CLI can
  display the message symbol before it is ready to accept Enter.
- **MSG-39** Use the same keys for attached input, `type_text` and `press_keys`. Ignore terminal reports. Every
  other key counts for MSG-29 when it reaches the CLI, including a key that answers a dialog or a native prompt.
  Outside a paste, an Escape byte from an attached terminal can represent the Escape key or start a longer
  sequence. Allow up to 50 ms for the next byte to arrive. Once the Windows console host has read a key record,
  it holds a lone Escape byte until another key arrives. On Windows, if `typing.windows.mode` is `console` or
  `key_records` and no further byte arrives within 50 ms, send Escape as a key-down record followed by a key-up
  record. If a call names the Escape key, send the same records without waiting for another byte. Preserve the
  original bytes of key sequences and pasted text. If a longer key sequence is still incomplete after 2.5
  seconds, treat the bytes received so far as a single key. After an automatic paste begins, buffer attached keys in
  order for at most the transfer estimate plus 2.7 seconds, bounded by the delivery deadline. A question takes them
  at once (MSG-30). A key of the person's that goes on to the CLI while a message is in the box, other than an
  answer to a question, stops its automatic submission. Leave any text in the terminal and report the outcome. To
  decide whether a key answered a question, the daemon checks all CLI output
  available when it wrote the key, including output it had yet to read. The key counts as an answer only if the question
  was still open at that point. A key that reaches the CLI after the question closes stops automatic submission.
  Answering a question, even with Enter, neither confirms delivery nor replaces the typist's Enter (MSG-34, MSG-35). If
  the CLI displays or reports the question again after a key, the daemon treats that key as an answer. When the question
  closes, the daemon checks how many keys it has sent since the CLI last displayed or reported it. If it sent two or
  more, the first key may have closed the question and a later key may have changed the message. In that case, the
  typist presses Enter only if the box shows the entire message and nothing else. The comparison ignores whitespace and
  the text and emoji variation selectors.
- **MSG-41** After a restart, resume only messages whose paste has not begun, using their remaining time. For a running
  recipient, settle a recorded paste without an outcome as `submission_unconfirmed`. Its write progress and Enter are
  unknown. Send no keys for it, even if the entire message is visible. The replay contains no input history, so Enter
  might submit someone's unfinished text. The box the replaced daemon stored for the run is the next message's stored
  box (MSG-33). A missing or damaged box counts as none.
- **MSG-42** During a takeover, a paste in progress is settled first and no new paste starts; waiting messages are typed
  by the next daemon. The outgoing daemon immediately sends the closing marker for a partially written paste before
  forwarding the person's keys, even if a question is open. Neither daemon sends the rest of the message (MSG-37).
- **MSG-43** A recovered run goes by the screen its log replays, also where the log is not whole: what Facade Framework
  types next makes the CLI draw that part again. If the log ends partway through a frame and the terminal has no unread
  output, the daemon closes the frame at the end of the log. The CLI does not resend output that the previous daemon
  read but did not log. A recovered run whose state is not known yet is not starting.
- **MSG-48** The state is decided in a fixed order: Ended; a blocked or error report; a question or menu; lost tools;
  Just finished; Working (held two seconds after it stops); Starting; Idle; Error (showed nothing); Unknown.
  For a CLI whose state depends on the area around its message input, the reader can determine that state at any
  terminal height. Measure indentation from the left edge of the pane containing the cursor. The reader starts on the
  cursor's line, even if the cursor is hidden. If the cursor is on a blank, indented or border line, look above it for
  the start of the input. The reader looks for a prompt sign or the left border of the input box at the start of a line,
  to the left of the cursor column. That line is the input's edge. The reader treats the input box as absent if a menu
  or startup cue appears anywhere, or if a dialog control appears below the input's edge. A working line counts on the
  edge or anywhere above it. Where no input shows, a sign-in or approval cue counts anywhere on the screen, and no
  working line does. Reading an input this way cannot authorize typing into it. When the output of a custom program
  contains a shell prompt marker (`OSC 133 ; A`), Facade Framework clears the Working or Waiting for you state. The
  custom program may be a shell that has just regained control from a CLI. If Facade Framework started a CLI using that
  CLI's rule, it ignores the marker because the CLI itself may emit it. Devin emits the marker for every message it
  displays in the conversation. If a person starts Devin from a shell running as a custom program, a message that
  arrives while Devin is working still causes the agent's card to show Unknown until Devin reports its state again. When
  the state falls from Idle or Just finished to Unknown, as when a CLI clears its screen to exit, clients keep seeing
  the earlier state for up to two seconds. After a person types in an attached terminal, until Facade next types into
  the CLI or a new run starts, this also applies when clients last received Idle or Just finished and a state decided
  since, such as Working reported for an exit command, has not reached them yet. Facade Framework decides as it would
  without that.
- **MSG-54** A message that never went in fails by what the box showed last (MSG-33): text gives `input_draft`, a dialog
  `input_interaction`, a box not recognized `input_unknown`, and an empty box `timeout`. The daemon omits `seen` on new
  deliveries and preserves any value stored by an earlier daemon. The daemon logs the sender, message number, recipient
  and reason for each failure. For a failure reported by the typist, it also logs the input reading, the CLI and, when
  available, the position in the recipient's screen log. If the full text and submission key were written but submission
  remains unconfirmed, Shell reports that it could not confirm delivery and gives the `facade attach` and
  `facade screen` commands. It includes a specific observation after Enter only if an earlier daemon saved one.
- **MSG-55** When the paste begins, allow at least the estimated transfer time plus 29.5 seconds from that point,
  subject to a ceiling of 300 seconds from the start of the paste. Retain a later existing deadline up to that ceiling.
  Redraws do not extend it. A send's `-t` budget controls how long the command waits. If it ends first, the command
  reports that it timed out waiting for the delivery, and the delivery goes on. The deadline a send forwarded from
  another machine carries (DAPI-26) works the same way: the paste's deadline may move past it, the waiting sender sees
  the same timeout as a local `-t` wait, and the cancel its machine then sends withdraws the message only if its paste
  has not begun. A restart takes the message up with the deadline saved for it.
- **MSG-56** The text of a person's line is what the message box shows of it, read as MSG-60 says, never what their keys
  hold: the keys tell only when a line starts and ends. Text outside the box, such as a dialog's controls, is not part
  of the line.
- **MSG-57** A draft that changed after Enter stays as it is: the typist neither erases it nor pastes the message again,
  whether the CLI or a person changed it, and a delivery without proof fails as unconfirmed (MSG-35, MSG-37).
- **MSG-58** A line a person types and submits can appear on their agent card. Only a key of the person's own that
  answers no question starts a line: text a tool or Facade writes into the input starts none. At the person's Enter, in
  any of its encodings, take the line the box shows in the last complete frame (MSG-56). Take none where no key of
  theirs went on since their last Enter outside a dialog or menu, where in that frame the box shows what it showed
  before the line's first key, reads empty or is not found, or where a recognized dialog or menu shows. The card ignores
  Enter when the person answers a question or submits a message that an automatic paste left in the box. A message's
  paste, a tool's or a start's write into the input, the end of the person's input and a new run end the line so far
  unsaid. Terminal reports, including focus changes and key releases, do not count as keystrokes. If the CLI has not
  drawn a complete frame since the person's last keystroke, use only the text it draws in the input box after Enter. If
  it draws none, record no text. The first frame after the Enter that shows the box empty ends the line and says what
  the box showed of it; a question gives the line no text, and a frame that shows no box, or still shows the line, as
  where only another row changed, does not end it. Any key after the Enter, the person's or a tool's, ends that Enter's
  line, said only where a frame before the key showed the box empty; a key of the person's starts another. With no
  intervening key, another Enter retries a line the CLI has not taken. A display timeout does not end a synchronized
  update for this check. Keep the existing bound on how long the person's Enter can wait for a frame. Allow up to four
  seconds to attribute the submitted line. Omit uncertain text. Use MSG-29 independently for delivery. A change of hint
  after submission cannot change the recorded text. While the line waits, the person has pressed no key since the Enter.
  If the cursor, shown or hidden, then stands right after the box's left text and the box shows text that does not start
  with the line, the card takes that text for a hint of the CLI's, in whatever color. For the card the box is then
  empty, and the line is said. If the card does not know the line's text yet, it takes none from such a frame and keeps
  waiting. This reading cannot confirm delivery. A message from another agent appears only on delivery (MSG-35).
- **MSG-59** A CLI rule's dialog list contains only patterns for visible text. A match identifies a menu, a command
  prompt, a running shell command that receives keyboard input, a separate answer field or a search field that accepts
  text outside the conversation. If a menu rule requires both a selected item and a hint, they must appear in
  the same frame. Quoting the hint alone does not identify the menu.
  Look anywhere on the screen for complete multi-key instructions for a list that accepts a query. Results can push
  these instructions far up the screen. Also check every row for patterns in `lists` that identify a running shell
  command. If a list's keyboard instructions wrap across rows, they count only if they end in one of the last six
  nonblank rows. Check the last six nonblank rows for ordinary controls and for search and sign-in hints. A driver can
  also recognize a fixed sign-in notice or detect that the CLI is waiting at a menu without knowing the reason. If no
  message input is visible, the notice counts anywhere on the screen. If the input is visible, the notice counts only in
  the block of nonblank rows immediately above the input or in the area below the input's frame. A row that shows only a
  scroll bar counts as blank. Quoting the notice in the conversation or in a draft does not count. A control can span
  consecutive rows. Extend a match above those six rows only if the first word on the next row would not fit on the
  preceding row. Do not join rows across a visible input cursor. When matching sign-in and approval cues, menu lines and
  notices, also try joining consecutive rows. Join each additional row only if its first word, preceded by a space,
  would not fit at the end of the previous row. For both checks, assume that the previous row has a right margin as wide
  as its left indent. A specific wait kind from the CLI or its rules takes priority. The list cannot authorize typing,
  choose a response or send a key.
- **MSG-60** Read the person's line in each complete frame that no synchronized update may still change, from the box a
  message stored, else from one learned as MSG-61 says. Locate the box as for delivery (MSG-29). Keep the entire draft
  when the cursor moves up within it. If a box learned on the last row moves up, the same prompt may appear
  below it in a status line. Prefer the matching input containing the visible cursor.
  If the start of the box has scrolled off the screen, the cursor must be visible and the row below it must
  match the nonblank row learned below the input. Read through the cursor's row, starting below the matching
  upper row or at the top of the screen. If the first row lacks the prompt, the line begins with `…`.
  Leave out the box's left text and edges and text drawn dim. Text in color can be the person's or the CLI's:
  - Where the cursor shows in the box past its left text, or the start of the box is off the screen, the text after the
    cursor is a completion if the box shows text before the cursor and all text after it, to the end of the box, has
    colors that no text before it has. Leave it out. If any of it has the default color or a color from before the
    cursor, or only spaces stand before the cursor, keep all of it: the person moved the cursor back, perhaps to a word
    the CLI gives a color of its own. Text drawn dim and the box's edges do not count on either side of the cursor.
  - Elsewhere, leave out all text in color, with one exception. Just before a line's first key, the cursor can stand
    before a hint. Remember the color of the hint's first word, whether a message stored the box or not, and keep the
    last color known. While the cursor is hidden and a color is known, leave out only text in that color.

  A row the terminal wrapped goes on from the next row's first column, with the spaces where it wrapped.
  Below the first row, leave out spaces and the box's edges up to the column where the first row's text starts, and
  nothing where other text comes first. Where the first row read does not start like the box's first row, leave out
  instead the spaces and the box's edges that start each row. Join a row whose text, dim text left out, reaches the
  box's right edge, or the screen's last column where the box has none, to the next with nothing between them, and other
  rows with a space. Count characters as Unicode code points. Follow the box while its start shows. Where it shows more
  than 256, keep its first 256 and end the line with `…`, which does not count among them. Once its start is off the
  screen, keep what it showed last with its start, at most those 256, and end the line with `…`; start over only where
  the box shows its start with 256 or fewer, or empties. A frame that shows no box leaves what the box showed last as it
  was.
- **MSG-61** Until a message stores the box, compare the complete frame just before the person's first keystroke
  on a line with later complete frames for up to four seconds. Stop when the line ends or the person answers a
  question or menu. Look below the top row. If the cursor is visible, use its row only if that row changed.
  A prompt containing no letters or digits can identify the input if blank space or a faint or colored hint
  follows it. With a hidden cursor, this method requires just one changed row.
  The actor can also use the previous cursor position when the cursor advances on the same row and text appears
  at that position. In this case, the unchanged prefix may be empty and a hint may use the default color. If the
  cursor is hidden, other rows may change too in two cases only: the frame before the key showed a hint at the cursor,
  or every other change is a faint or colored hint disappearing below that row.
  Keep the first box learned this way until a delivery stores one or a new run starts.

## Delivery outcomes

`DeliveryFailure` in `framework/crates/base/src/model/message.rs` lists the reasons for a failure. `withdraws()` in
`framework/crates/daemon/src/bus/messages/settle.rs` determines which messages the daemon withdraws. The daemon never
withdraws a notice (MSG-22).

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

For a running agent whose input state is unknown, the `Message input` line in `facade status AGENT` explains what the
input reader found (SHELL-18).

## Not done

- No use of a CLI's own key for queueing a message, such as Tab in Codex or Ctrl+S in Kiro. The typist uses Enter to
  submit messages. In a run on 2026-12-07, Codex 0.174.0 cut a model request short 29 times after a message reached it.
  Each affected turn continued with the new message.
- The typist probes the input box only with the message symbol. It never types a space to test whether text is a hint or
  unfolds a paste that the CLI has folded. A delay alone never triggers Enter (MSG-33, MSG-34).
- No retry of a failed delivery. The sender decides whether to send the message again.
- No failure notice if delivery fails after a plain `facade send` returns. Use `-w` to wait for the outcome.
- No connection kept open for replies and notices. The session closes after ten idle minutes (NET-18). If only one
  machine can reopen it, a later reply from the other machine fails and a notice from that machine is lost (NET-32).
- No agent name in `read_messages`. `from` gives the agent's address. `from_name` labels only messages from the command
  line and from Facade Framework.
- No exception to SEC-8 for replies. An agent with YOLO off cannot answer an agent outside its creation tree.

Known limits of reporting a failed message (MSG-23). We found them by reading the code and have not seen any in use.

- The daemon saves a failure and then the notice about it. If the daemon stops between the two, the sender gets no
  notice.
- A starting daemon reports the messages that failed while none was running before it restores its saved connections. A
  notice for a sender on another machine can be lost then. The daemon log records it.
- If the actor of an agent crashes while its CLI keeps running, a message to that agent is not reported as failed until
  the CLI ends.
- If a question opens just as a message is about to be typed and stays open, the agent's creator can get two notices: one
  that the message was not delivered and one that the agent is blocked (LIFE-31).
- If an agent on a machine with 0.1.0 or 0.1.1 ends before a later message from its creator is delivered, the creator
  gets two notices: one about the message and one about the end. Those versions send both.
- The title gives only the address of a recipient on another machine if the sender's machine does not have that
  machine's agent list, or if the recipient is no longer on the list, as a Guest that has left.

Known limits of reading the message box (MSG-28, MSG-29, MSG-30, MSG-33 to MSG-37, MSG-39, MSG-42, MSG-54):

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
  the list shrinks when the symbol appears. This also holds for a search field without a hint, if the cursor stands in
  the first row of the list below it and the whole list disappears.
- A box on the screen's first row, with no row above it, is not recognized: a message's symbol is taken back, and the
  message fails as `input_unknown` at its deadline.
- If no box is stored or the stored box is not visible, delivery can fail in two more cases. In one, a menu below the
  input closes, leaving the input on the last row of text, and the next frame stays partly drawn for 200 ms. In the
  other, the CLI leaves its empty input row completely blank, with nothing below it, and the person types and submits a
  line while the message waits. In both cases, the typist retracts the symbol. The message fails with `input_unknown` at
  its deadline and is neither delivered nor reported as delivered. No recording shows either case.
- With no box stored, a message can follow a draft on an empty new line, as after Alt+Enter, and Enter can
  send both. The typist can detect a draft aligned with the cursor after a prompt on the preceding row or on
  other rows with matching padding. It can miss text farther up or in a partially drawn frame.
- With the cursor on an empty first line and the person's draft below it, the message goes in on that line, and Enter
  sends both: with no box stored, or where blank rows border the box, as in Kiro and some Codex versions, and a blank
  line comes between them. In OpenCode, the message waits instead.
- Kiro: a menu that no list knows, whose selected row is an empty `› ` search field, takes the message. Not seen.
- Facade Framework relies on each CLI's dialog rules to recognize shell mode (MSG-59). The rules now recognize it in all
  fourteen built-in CLIs. If the rules fail to recognize shell mode, the typist may mistake the shell prompt for an empty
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
- If an answer or a message in Muse Code quotes a whole choice box, with the selected choice and the hint, the reader
  can take it for an open one. Messages then wait until the quote leaves the screen, and a message that holds the quote
  gets no Enter and fails as `submission_unconfirmed` at its deadline. We found this by reading the code and have not
  seen it in use.
- A question the CLI does not report, drawn above a box that holds a message of several rows, can stand more than six
  nonblank rows from the bottom and not hold Enter.
- Where a question took the message and, once it closes, other text, such as a status word, takes the place of the box's
  top edge for 200 ms or more before the edge returns, Enter goes into the emptied box and the delivery is reported as
  done.
- Keys held for a paste go to a question that opens meanwhile, and a question that no list knows can open while a
  message is typed.
- When a question opens between the parts of a message written in parts, as one of over 4 KiB is, the message stops with
  what went, but as `submission_unconfirmed` rather than `interaction_after_write`.
- On Windows, a message to Oh My Pi, Codex, Grok or Muse goes in parts where it takes over 4 KiB to write or the
  terminal takes a write only in part. Where it then stops before the rest goes, as when a question opens, the person's
  keys held meanwhile go on or its deadline passes, the key records of a character cut where the writing stopped are not
  finished: the closing paste marker follows them, and the CLI may drop or misread that character. Codex, Grok and Muse
  write only line breaks and characters beyond U+FFFF, such as most emoji, as key records.
- A CLI that neither reports its state nor shows one its rule recognizes counts as starting until its start window
  ends (START-44): a message that comes meanwhile waits that long and can miss its deadline. In recorded runs,
  each supported CLI reported its state within 1.2 seconds of starting.
- If the window is so short that GitHub Copilot CLI shows only one row with text, the typist treats the CLI as still
  starting (MSG-28). Messages wait until the window is taller or until they expire. We found this by reading the code
  and have not seen it in use.
- If a probe finds the person's draft, the message waits. After the person sends or clears the draft, delivery can
  resume only if the screen shows that the same box is empty. If the stored box reads empty, the cursor can be outside
  it. Otherwise, the cursor must be at the start of the input. Any text after the cursor must be a faint or
  colored hint or match the hint seen just before the person's first keystroke on this line (MSG-33).
  The typist may lose track of the box if the start of a long draft has scrolled off the screen or the prompt
  has changed. If the message expires before the typist can tell that the draft is gone, Facade Framework
  reports that a draft blocked delivery. A later message that expires before its own probe gets the same
  result. Once the draft is gone, the next message can go through as usual.
- When `NO_COLOR` is set, the hint in an empty box can look just like text the person typed. If the typist
  did not see the same hint just before the person's first keystroke on this line, a message can still
  expire with `input_draft` after the person clears a draft (MSG-33).
- Where Enter goes while the CLI reports work, no later report of work confirms the message, even after a report of
  idle: it fails as `submission_unconfirmed` at its deadline unless its box shows without it.
- Where our Enter does not send the message, the delivery is reported as done if, before its deadline, the box shows
  without the message, as after the person removes it, or the CLI, which reported no work at our Enter, reports work, as
  for a line the person sends instead.
- A person who stopped in an external editor gets one probe when a message comes: its symbol may go in and be erased,
  and Vim's normal mode does not show it.
- A message whose symbol was taken back gets one more probe when a newer daemon takes over before its deadline: its
  symbol may go in beside the draft again and be erased.
- A newer daemon does not know when the person's last key came before it took over. With a message waiting, it can probe
  before the 2.5 seconds are over (MSG-29, MSG-33): the symbol may show for a moment in the draft of a person who is
  typing and be erased. Keys pressed meanwhile go in after it (MSG-39).
- A terminal that asks for a password before the person types takes the symbol unseen, and the password the person
  types then is wrong.
- Where blank rows border the box, as in Kiro and some Codex versions, a message with a blank line followed by more than
  five rows hides the box once pasted: Enter then waits for the whole screen above the cursor to stand still for 200 ms,
  so steady output holds the message until its deadline.
- Pi: in a window too short for a question to show its keys row, the answer field looks like the box, and a message can
  go in as the answer. Only a question whose top border follows another rule is recognized.

Known limits of reading the person's line from the box (MSG-56, MSG-58, MSG-60, MSG-61):

- When the cursor is hidden and several rows change at once, the card can tell where the person's first key went only if
  the cursor's position follows the text and either the key replaced a hint at the cursor or the other rows only lost a
  faint or colored hint below the input. Otherwise it keeps its last line until a later request identifies the input or
  a delivery stores it. If the hidden cursor stands before text outside the input, such as a progress row, and that text
  changes and moves the cursor on as the person types, the card can take that row for the input.
- If the first keystroke of a line reaches the CLI after the terminal changes size but before the CLI redraws the
  screen, the card may fail to learn the box from that line. This can happen when the person attaches from a terminal of
  a different size and starts typing immediately. The card then keeps showing the previous line and can learn the box
  from a later line.
- If a line starts with a space, the card may be unable to learn the box from it, for instance when the hint that the
  space replaces has the default color. The card then keeps showing the previous line and can learn the box from a
  later line. We have one recording of this, from Devin on Windows.
- The line leaves out text drawn dim, such as Codex's `Ask Codex to do anything`. It leaves out text in color where the
  cursor shows outside the box or right after its left text, such as the hint in Devin's empty box. It does so too where
  the cursor is hidden and the card has not yet seen a colored hint at the cursor just before a line's first key. Once
  it has, it leaves out only text in the hint's color. The person's own words drawn in a way that is left out are
  missing from the line, and where nothing is left, the card keeps its last line.
- With the cursor hidden and a hint's color known, text the CLI adds to the box in another color goes into the line.
  For example, once the card knows the color of Kiro CLI's hint, it shows the paste marker `61 lines ▸` as part of the
  line. It leaves out the `Press Tab to expand` that Kiro CLI draws after the marker only if that text has the hint's
  color. We could not confirm that it does: our recordings show that the text is colored, but not which color it has.
- After the Enter, a hint in the default color, as under `NO_COLOR`, says the line only while the cursor stands right
  after the box's left text. With the cursor hidden, the same is true of a hint in another color than the one the card
  remembers. If the hint starts with the person's line, or the cursor stands elsewhere, the card keeps showing the
  previous line. If no complete frame was drawn between the person's last key and the Enter, the card takes the line
  only from a later frame that shows text with the cursor past the box's left text. If that text is a hint of the CLI's,
  the card can show the hint as the person's line. If the person moved the cursor to the start and pressed Enter at
  once, no such frame comes, and the card keeps showing the previous line.
- After the Enter, if the cursor stands right after the box's left text, any text in the box that does not start with
  the person's line counts as a hint. If the CLI did not take the line, the card can still show it, for instance from a
  frame halfway through drawing a line of several rows again, or if Enter picks an entry from a list and leaves the
  cursor at the start.
- If the person deletes what they typed and the CLI then shows a different hint, pressing Enter can make the card take
  that hint for the person's line. This needs a hint that the card does not leave out, such as one in the default color.
  The card shows it if the box then reads empty or shows another hint within four seconds. We found this by reading the
  code.
- Where the cursor shows in the box past its left text, a completion after it is left out only if it runs to the end of
  the box in colors that no text before the cursor has. A completion in the default color or in a color of the typed
  text goes into the line, as does one with no text before the cursor. If the person moves the cursor back and all text
  after it has colors that no text before it has, all of that text is left out, such as a file name or a paste's
  placeholder at the end of the line. The same can happen if the person presses Enter while a frame shows the line half
  drawn, with the cursor before such text.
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
  color beside the line, text the CLI adds and a paste's placeholder like `[Pasted text #1 +20 lines]`; input the CLI
  does not show is not recorded.
- If another key reaches the CLI after the person presses Enter but before a frame shows the box empty, the card skips
  the submitted line and keeps showing the previous one. This can happen when the person keeps typing or selects an item
  from a menu that a slash command opens in place of the box. If the box still shows the same draft and no other key
  intervenes, pressing Enter again retries that draft. The card also skips a pending line if another agent or Facade
  Framework writes to the input after the person's last keystroke. If the key after Enter starts a new line, the card
  can miss that line too. It skips the new line if the box shows the same content at the next Enter as it did just
  before the first key of that line. If Enter arrives before a complete frame shows the last keystrokes, the card uses
  the frames after Enter for this comparison.

Known limits when a menu or question opens just before a key (MSG-30, MSG-38):

- Before each write, the daemon measures how much CLI output is waiting, reads only that much and then checks the
  screen. If a menu arrives after that measurement but before the daemon presses Enter, the menu receives the Enter,
  which can select its default option. In four trials on one Mac, the time between measuring the output and pressing
  Enter ranged from 0.2 to 0.9 milliseconds. It can be longer on a busy machine. A menu can receive the Backspace that
  retracts the symbol in the same way. What it does with a Backspace depends on the CLI and has not been tested.
- In any CLI, a question that appears just as a redraw begins can prevent the daemon from sending Enter to
  submit a message. If that question closes before the redraw finishes and a second question opens before
  the daemon tries again, Enter can go to the second question. We reproduced this with a test CLI. We have
  not measured how often it happens in use.

Known limits when Qwen Code needs a focus report before a message (MSG-33, MSG-38, MSG-54):

- If the daemon tries to send a focus report partway through a redraw that spans several reads, it waits
  for the redraw to finish and checks for more output. If new output interrupts every retry until the
  deadline, the message expires.
- If a message expires while its focus report is still pending, the daemon can reuse the expired deadline
  for the next message's focus report. This can happen only if the next message is already queued and the
  cursor is still hidden when the first message expires. If the daemon has already sent the first report,
  this cannot happen.

If either problem causes a message to time out, the sender receives a failure notice. The typist never
starts typing that message.

Known limit when a CLI stops reporting its state (MSG-48):

- If a CLI stops reporting its state during a run, the agent can keep the last state the CLI reported. After the first
  report, Facade Framework no longer uses `reading.composer` to decide whether the CLI is working or idle. It still
  checks the screen for dialogs, sign-in prompts and permission requests (MSG-30). We found this by reading the code.

Known limits that depend on the order or timing of events (MSG-29, MSG-30, MSG-33 to MSG-37, MSG-39, MSG-42,
MSG-54, MSG-56, MSG-58, MSG-60)

The usual delivery checks apply in every case below. Facade Framework must never report an undelivered
message as delivered. Text in the input box alone does not confirm delivery.

Delivery may fail, a message may remain in the input box, keys may reach the CLI out of order, or the
agent's card may show the wrong line. We have seen none of these failures in recordings, stress tests
or user reports.

1. The person types just before or while Facade Framework types a message into the input box. At the same
   time the CLI is slow to redraw or exits, the window changes size, a question opens or an upgrade begins.
   The person may also press Enter on a message left in the box just as the CLI exits.
2. A question or menu interrupts delivery. The answer arrives in pieces, takes several keystrokes, reaches
   the CLI as the question closes, fails to reach the CLI or overlaps delivery of another message. The
   deadline can pass while the person answers, even before Facade Framework types 📨. The CLI may drop the
   message or show a hint after the answer. The question may also open as Facade Framework erases 📨 or
   disappear within a single terminal read. If the CLI draws the screen in stages, the question may start
   to appear just as Facade Framework is about to send Enter or just after Enter reaches the CLI.
3. The CLI ignores Enter on a folded shell command or ignores two presses of Enter without drawing the line.
   After the CLI ignores Enter, the person may paste again, even seconds later or at the start of the line.
   The person may also press Ctrl+C and submit a new line before the CLI redraws.
4. While an escape sequence, a paste marker or a report is incomplete, a message arrives, a draft changes,
   a line appears late, the CLI queries the terminal or an upgrade begins.
5. A message is stuck in the box. A menu opens or redraws as the person presses Escape, a focus report
   arrives in pieces or an escape sequence is still incomplete at the deadline.
6. A synchronized update can time out while an escape sequence is incomplete. It can also time out after
   the person presses Enter on a line the CLI has yet to draw. An update left open after Enter can also
   close in the last 0.3 seconds before the message's deadline.
7. The person presses Enter before the CLI draws the line and a suggestion or question appears instead.
   A message may also be ready for delivery before the CLI draws a line the person has recalled.
8. A new daemon takes over after the terminal has accepted only part of a message. It can also take over
   during a synchronized update while Muse Code is asking a question.
9. Within a single terminal read, a question appears and disappears while the screen is unreadable, or
   the box empties and fills again as a menu opens.
10. A terminal read fails after the box empties but before delivery is confirmed, or the message store fails
    as a draft appears. The deadline can also pass while an Oh My Pi key record is only partly written or
    before Facade Framework can confirm that Enter was written.
11. A draft disappears in the last 0.1 seconds before the deadline, or goes undetected while a hint beside it
    changes every second. A row containing an older message can also change without the new 📨 appearing
    in the same frame.

## Change guide

- **Sending, inboxes and notices.** See `framework/crates/daemon/src/bus/` and
  `framework/crates/daemon/src/records/store/messages.rs`. Run the `facade-daemon` unit tests and the scenarios
  `messages`, `messages_restart`, `guests`, `prompts`, `notices`, `reliability` and `takeover_messages`.
- **Commands and tools.** See `framework/crates/facade/src/commands.rs`, `framework/crates/facade/src/errors.rs`,
  `framework/crates/daemon/src/access/mcp/` and the texts in `framework/crates/base/src/texts/`. Run the `facade` and
  `facade-daemon` unit tests and the scenarios `messages` and `mcp`.
- **Typing and the input box.** See `framework/crates/kernel/src/runtime/agent/typist/`,
  `framework/crates/kernel/src/runtime/agent/actor/` and `framework/crates/kernel/src/interface/`. In
  `framework/crates/drivers/src/<cli>/<cli>.json`, `reading.dialogs` defines how to recognize the CLI's dialogs. If the
  dialogs change, add a [recording](../drivers/README.md#adding-a-cli). Run the `facade-kernel` unit tests, the
  `facade-drivers` tests and the scenarios `messages` and `takeover_messages`.
- **An agent's state and the line on its card.** See `state.rs`, `card.rs`, `person.rs` and `enter.rs` in
  `framework/crates/kernel/src/runtime/agent/` and `framework/crates/kernel/src/interface/reading.rs`. Run the
  `facade-kernel` unit tests, the `facade-drivers` tests and the scenario `states`.
- **Messages to other machines.** See `framework/crates/daemon/src/network/` and
  `framework/crates/daemon/src/bus/notices/`. Run the `facade-daemon` unit tests and the scenarios `machines_messages`,
  `machines_sessions` and `machines_agents`. Most scenarios use a shorter idle timeout. A unit test checks the ten-minute
  timeout in NET-18.
