//! Tests when an unfinished escape sequence delays a reply and how Esc affects a pasted message.

use super::*;

#[tokio::test]
async fn the_actor_releases_an_expired_escape_reply_without_other_activity() {
    let home = facade_base::test_support::TestFolder::new("actor-idle-query-after-expired-escape");
    let (messages, _) = messages();
    let (mut actor, mut cli) = test_actor_unstarted(&home, &messages, "claude", 80, 24);
    let room = Arc::clone(&actor.links.room);
    let (send, commands) = mpsc::channel(4);
    let actor = tokio::spawn(async move {
        let begins = Begins::New {
            allow_auto_trust: false,
        };
        actor.run(commands, begins, TerminalColors::default()).await;
        actor
    });
    let prefix_written = room.notified();
    tokio::pin!(prefix_written);
    prefix_written.as_mut().enable();
    let (reply, accepted) = oneshot::channel();
    let sent_at = Instant::now();
    send.send(AgentCommand::WriteInput {
        input: Input::Raw(b"\x1b[".to_vec()),
        run: FIRST_RUN,
        reply,
    })
    .await
    .unwrap();
    accepted.await.unwrap().unwrap();
    tokio::time::timeout(Duration::from_secs(5), prefix_written)
        .await
        .unwrap();
    expect_cli_input(&mut cli, b"\x1b[");

    let response_written = room.notified();
    tokio::pin!(response_written);
    response_written.as_mut().enable();
    cli.write_output(b"\x1b[6n").unwrap();
    tokio::time::timeout(Duration::from_secs(10), response_written)
        .await
        .unwrap();
    expect_cli_input(&mut cli, b"\x1b[1;1R");
    assert!(sent_at.elapsed() >= crate::runtime::agent::SLOWEST_DRAW);
    eprintln!(
        "idle reply after {:?}: ESC[, ESC[1;1R; 8 bytes",
        sent_at.elapsed()
    );

    let (reply, quiet) = oneshot::channel();
    send.send(AgentCommand::Quiesce { reply }).await.unwrap();
    quiet.await.unwrap();
    drop(send);
    let actor = actor.await.unwrap();
    assert!(actor.deferred_replies.is_empty());
    assert!(actor.pending_delivery.is_none());
    assert_eq!(actor.terminal.written(), 8);
}

async fn pending_reply_at_quiesce(home: &Path, messages: &Messages) -> (Actor, TestCli, Instant) {
    let (mut actor, mut cli) = test_actor(home, messages).await;
    write_person_bytes(&mut actor, &mut cli, b"\x1b[").await;
    let due = actor.person.partial_until(Instant::now()).unwrap();
    read_output(&mut actor, &mut cli, b"\x1b[6n").await;
    assert_eq!(actor.terminal.written(), 2);
    assert_eq!(actor.terminal.queued(), 0);
    assert_eq!(actor.deferred_replies, b"\x1b[1;1R");
    assert_eq!(actor.person.pending_escape_deadline(), Some(due));
    (actor, cli, due)
}

async fn begin_quiet_command(
    actor: &mut Actor,
    send: &mpsc::Sender<AgentCommand>,
    commands: &mut mpsc::Receiver<AgentCommand>,
) -> (oneshot::Receiver<()>, Instant) {
    let (reply, received) = oneshot::channel();
    let deadline = Instant::now() + facade_base::api_v1::daemon::QUIET_TIMEOUT;
    send.send(AgentCommand::Quiesce { reply }).await.unwrap();
    assert!(actor.take_command(commands.recv().await.unwrap()).await);
    (received, deadline)
}

#[tokio::test]
async fn quiesce_after_terminal_eof_drops_the_reply_waiting_on_an_escape() {
    let home = facade_base::test_support::TestFolder::new("actor-quiet-closed-escape");
    let (messages, _) = messages();
    let (mut actor, cli, due) = pending_reply_at_quiesce(&home, &messages).await;
    let (send, mut commands) = mpsc::channel(2);

    drop(cli);
    let event = next_input_or_output(&mut actor, TerminalWait::ReadAndWrite).await;
    assert!(matches!(event, TerminalEvent::Closed { .. }));
    actor.take_terminal(event);
    assert!(actor.terminal.is_closed());
    assert!(actor.exit.is_none());

    let before = Instant::now();
    let (mut quiet, deadline) = begin_quiet_command(&mut actor, &send, &mut commands).await;
    let pending = actor.deferred_replies.len();
    let queued = actor.terminal.queued();
    let received = tokio::time::timeout_at(deadline, &mut quiet).await;
    actor.finish_escape(due);
    let after_quiet = quiet.try_recv();
    eprintln!(
        "closed before ProcessExited, quiet={received:?} after {:?}, deferred={pending}, queued={queued}, after_expiry_queued={}, after_expiry_quiet={after_quiet:?}, written={}",
        before.elapsed(),
        actor.terminal.queued(),
        actor.terminal.written()
    );
    assert_eq!(actor.terminal.queued(), 0, "no reply is queued after EOF");
    actor.queue_replies(b"\x1b[1;1R".to_vec());
    assert_eq!(actor.terminal.queued(), 0);
    assert!(actor.deferred_replies.is_empty());
    assert!(
        matches!(received, Ok(Ok(()))),
        "closed PTY quiesces within its budget"
    );
    assert_eq!(actor.terminal.written(), 2);
    assert!(actor.exit.is_none());
}

#[tokio::test]
async fn quiesce_of_an_open_terminal_does_not_wait_for_an_unclassified_escape() {
    let home = facade_base::test_support::TestFolder::new("actor-quiet-pending-escape");
    let (messages, _) = messages();
    let (mut actor, _cli, due) = pending_reply_at_quiesce(&home, &messages).await;
    let (send, mut commands) = mpsc::channel(2);
    let before = Instant::now();
    let (quiet, deadline) = begin_quiet_command(&mut actor, &send, &mut commands).await;
    assert!(deadline < due);
    let received = tokio::time::timeout_at(deadline, quiet).await;
    eprintln!(
        "open and no tail: quiet={received:?} after {:?}, deadline_remaining={:?}, deferred={}, written={}",
        before.elapsed(),
        due.saturating_duration_since(Instant::now()),
        actor.deferred_replies.len(),
        actor.terminal.written()
    );
    assert!(actor.terminal.is_open());
    assert_eq!(actor.terminal.written(), 2);
    assert_eq!(actor.terminal.queued(), 0);
    assert!(
        matches!(received, Ok(Ok(()))),
        "nothing issued waits for the escape tail"
    );
}

#[tokio::test]
async fn quiet_actor_writes_a_timely_escape_tail_before_its_reply() {
    let home = facade_base::test_support::TestFolder::new("actor-quiet-resolved-escape");
    let (messages, _) = messages();
    let (mut actor, mut cli, due) = pending_reply_at_quiesce(&home, &messages).await;
    let (send, mut commands) = mpsc::channel(2);
    let before = Instant::now();
    let (mut first, deadline) = begin_quiet_command(&mut actor, &send, &mut commands).await;
    assert!(deadline < due);
    assert_eq!(first.try_recv(), Ok(()));
    let (reply, accepted) = oneshot::channel();
    send.send(AgentCommand::WriteInput {
        input: Input::Raw(b"I".to_vec()),
        run: FIRST_RUN,
        reply,
    })
    .await
    .unwrap();
    assert!(actor.take_command(commands.recv().await.unwrap()).await);
    accepted.await.unwrap().unwrap();
    assert!(actor.quiet);
    assert!(actor.deferred_replies.is_empty());
    assert_eq!(actor.terminal.written(), 2);
    assert_eq!(actor.terminal.queued(), 7);

    let (mut quiet, deadline) = begin_quiet_command(&mut actor, &send, &mut commands).await;
    assert_eq!(quiet.try_recv(), Err(oneshot::error::TryRecvError::Empty));
    write_input(&mut actor).await;
    actor.take_terminal(TerminalEvent::Wrote);
    expect_cli_input(&mut cli, b"I\x1b[1;1R");
    let received = tokio::time::timeout_at(deadline, quiet).await;
    eprintln!(
        "open with a tail: quiet={received:?} after {:?}, written={}, queued={}",
        before.elapsed(),
        actor.terminal.written(),
        actor.terminal.queued()
    );
    assert!(matches!(received, Ok(Ok(()))));
    assert_eq!(actor.terminal.written(), 9);
    assert_eq!(actor.terminal.queued(), 0);
}

#[tokio::test]
async fn quiesce_cancels_a_waiting_screen_checkpoint() {
    let home = facade_base::test_support::TestFolder::new("quiesce-checkpoint");
    let (messages, _) = messages();
    let (mut actor, _cli) = test_actor(&home, &messages).await;
    let occupied = actor.screen_mut().queue_checkpoint_for_test();
    assert!(actor.screen().checkpoint_waiting());

    let (reply, quiet) = oneshot::channel();
    assert!(actor.take_command(AgentCommand::Quiesce { reply }).await);
    quiet.await.unwrap();
    drop(occupied);
    assert!(
        !actor.screen().checkpoint_waiting(),
        "TERM-48: quiesce drops its ticket"
    );

    actor.screen_mut().checkpoint_if_due();
    assert!(!actor.screen().checkpoint_waiting());
    assert!(
        !actor.screen().checkpoint_running(),
        "TERM-48: a quiet screen stays out of the queue"
    );
}

#[tokio::test]
async fn a_standalone_escape_invalidates_automatic_cleanup_without_an_enter() {
    let home = facade_base::test_support::TestFolder::new("actor-escape-disowns-draft");
    let (mut actor, mut cli, settled) = draft_after_its_hold(&home).await;
    let deadline = actor
        .typist
        .draft_deadline()
        .expect("the paste has a deadline");
    write_raw_escape(&mut actor, &mut cli).await;
    // The CLI leaves the draft visible and the person sends no more input.
    tokio::time::pause();
    tokio::time::advance(deadline.saturating_duration_since(Instant::now())).await;
    actor.type_next();
    assert_eq!(
        actor.terminal.queued(),
        0,
        "an Escape that reached the CLI must invalidate automatic cleanup"
    );
    let result = settled.borrow();
    let Some(Settled::Kept(message)) = result.as_ref() else {
        panic!("the deadline settles delivery: {result:?}");
    };
    assert_eq!(
        message.delivery.reason,
        Some(DeliveryFailure::SubmissionUnconfirmed)
    );
}

async fn escape_around_a_menu(
    home: &Path,
    menu_first: bool,
) -> (Actor, watch::Receiver<Option<Settled>>) {
    let (mut actor, mut cli, settled) = draft_after_its_hold(home).await;
    let menu = synchronized(&claude_trust_frame(false));
    if menu_first {
        read_output(&mut actor, &mut cli, menu.as_bytes()).await;
        assert_eq!(
            actor.read_screen_input().info.state,
            InputState::Interaction
        );
    }
    write_raw_escape(&mut actor, &mut cli).await;
    assert!(actor.person.lone_escape());
    // A complete repaint after the key's write provides the menu-side evidence.
    read_output(&mut actor, &mut cli, menu.as_bytes()).await;
    assert_eq!(
        actor.read_screen_input().info.state,
        InputState::Interaction
    );

    // The CLI shows a menu when the Escape is classified, then redraws the same draft.
    tokio::time::pause();
    let now = Instant::now();
    if let Some(until) = actor.person.partial_until(now) {
        tokio::time::advance(until - now).await;
    }
    actor.type_next();
    assert!(!actor.person.lone_escape());
    if menu_first {
        assert!(settled.borrow().is_none(), "Escape answered the menu");
    } else {
        // MSG-39. The Escape edited the draft: the message stops, unconfirmed.
        assert_unconfirmed_paste(&settled, false);
    }
    let draft = format!("\x1b[?25h{}", plain_claude_frame("a message", ""));
    read_output(&mut actor, &mut cli, draft.as_bytes()).await;
    assert!(shown(&actor).contains("a message"));
    actor.type_next();
    (actor, settled)
}

#[tokio::test]
async fn a_menu_redrawn_after_escape_cannot_hide_a_composer_edit() {
    let home = facade_base::test_support::TestFolder::new("actor-escape-before-menu");
    let (actor, settled) = escape_around_a_menu(&home, false).await;
    assert!(
        !actor.typist.owns_draft(),
        "the earlier Escape touched the draft"
    );
    let result = settled.borrow();
    let Some(Settled::Kept(message)) = result.as_ref() else {
        panic!("the deadline settles delivery: {result:?}");
    };
    assert_eq!(
        message.delivery.reason,
        Some(DeliveryFailure::SubmissionUnconfirmed)
    );
}

#[tokio::test]
async fn an_escape_into_a_visible_menu_keeps_the_paste_under_care() {
    let home = facade_base::test_support::TestFolder::new("actor-menu-before-escape");
    let (actor, _) = escape_around_a_menu(&home, true).await;
    assert_eq!(pending_delivery_bytes(&actor), 0, "nothing is erased");
    assert!(actor.typist.occupies_input(), "the menu took the Escape");
}

async fn draft_after_split_focus(
    home: &Path,
    menu_between: bool,
    tail: &[u8],
) -> (Actor, watch::Receiver<Option<Settled>>) {
    let (mut actor, mut cli, settled) = draft_after_its_hold(home).await;
    let deadline = actor
        .typist
        .draft_deadline()
        .expect("the paste has a deadline");
    // Pause the clock so slow terminal I/O cannot use up the 50 ms the actor allows
    // for the rest of the focus report after Escape.
    let (keep, held) = hold_clock();
    write_raw_escape(&mut actor, &mut cli).await;
    if menu_between {
        actor.person.goes_on(Instant::now());
        let menu = synchronized(&claude_trust_frame(false));
        read_output(&mut actor, &mut cli, menu.as_bytes()).await;
        assert_eq!(
            actor.read_screen_input().info.state,
            InputState::Interaction
        );
    }
    assert!(actor.person.lone_escape());
    // The terminal completes the report within the Escape interval.
    actor.person.goes_on(Instant::now());
    actor
        .take_input(Input::Raw(tail.to_vec()), actor.run)
        .unwrap();
    write_input(&mut actor).await;
    let mut bytes = vec![0; tail.len()];
    let mut read = 0;
    while read < bytes.len() {
        let n = cli.read_input(&mut bytes[read..]).unwrap();
        assert!(n > 0);
        read += n;
    }
    assert_eq!(bytes, tail);
    assert!(!actor.person.lone_escape());

    tokio::time::advance(deadline.saturating_duration_since(Instant::now())).await;
    if menu_between {
        let draft = format!("\x1b[?25h{}", plain_claude_frame("a message", ""));
        read_output(&mut actor, &mut cli, draft.as_bytes()).await;
    }
    assert!(shown(&actor).contains("a message"));
    actor.type_next();
    drop(keep);
    held.await.unwrap();
    (actor, settled)
}

#[tokio::test]
async fn a_fragmented_focus_report_keeps_an_expired_own_draft_under_care() {
    let home = facade_base::test_support::TestFolder::new("actor-focus-and-expired-draft");
    let (actor, _) = draft_after_split_focus(&home, false, b"[I").await;
    assert_eq!(pending_delivery_bytes(&actor), 0, "nothing is erased");
    assert!(
        actor.typist.occupies_input(),
        "the paste is still the typist's"
    );
}

#[tokio::test]
async fn a_split_focus_report_with_a_menu_between_its_bytes_keeps_the_paste() {
    let home = facade_base::test_support::TestFolder::new("actor-focus-across-menu");
    let (actor, _) = draft_after_split_focus(&home, true, b"[I").await;
    assert_eq!(pending_delivery_bytes(&actor), 0, "nothing is erased");
    assert!(
        actor.typist.occupies_input(),
        "the paste is still the typist's"
    );
}

#[tokio::test]
async fn a_personal_edit_after_a_split_focus_report_disowns_the_paste() {
    let home = facade_base::test_support::TestFolder::new("actor-edit-after-split-focus");
    let (actor, settled) = draft_after_split_focus(&home, false, b"[Ix").await;
    assert_eq!(actor.terminal.queued(), 0);
    // What the failed paste left stays in the input until the person's Enter takes it over.
    assert!(!actor.typist.owns_draft());
    let result = settled.borrow();
    let Some(Settled::Kept(message)) = result.as_ref() else {
        panic!("the deadline settles delivery: {result:?}");
    };
    assert_eq!(
        message.delivery.reason,
        Some(DeliveryFailure::SubmissionUnconfirmed)
    );
}

#[tokio::test]
async fn an_unclassified_escape_at_the_deadline_keeps_the_paste_under_care() {
    let home = facade_base::test_support::TestFolder::new("actor-focus-pending-at-deadline");
    let (mut actor, mut cli, settled) = draft_after_its_hold(&home).await;
    let deadline = actor
        .typist
        .draft_deadline()
        .expect("the paste has a deadline");
    tokio::time::pause();
    let just_before = deadline - Duration::from_secs(1);
    tokio::time::advance(just_before.saturating_duration_since(Instant::now())).await;
    tokio::time::resume();
    write_raw_escape(&mut actor, &mut cli).await;
    actor.person.goes_on(Instant::now());
    write_person_bytes(&mut actor, &mut cli, b"[").await;
    assert!(actor.person.partial_until(deadline).is_some());

    tokio::time::pause();
    tokio::time::advance(deadline.saturating_duration_since(Instant::now())).await;
    actor.type_next();
    assert_eq!(actor.terminal.queued(), 0);
    assert!(matches!(
        settled.borrow().as_ref(),
        Some(Settled::Kept(message))
            if message.delivery.reason == Some(DeliveryFailure::SubmissionUnconfirmed)
    ));

    tokio::time::resume();
    actor.take_input(Input::Raw(vec![b'I']), actor.run).unwrap();
    write_input(&mut actor).await;
    let mut tail = [0];
    assert_eq!(cli.read_input(&mut tail).unwrap(), 1);
    assert_eq!(tail, [b'I']);
    actor.type_next();
    assert_eq!(pending_delivery_bytes(&actor), 0, "nothing is erased");
    assert!(
        actor.typist.occupies_input(),
        "the paste is still the typist's"
    );
}

#[tokio::test]
async fn an_expired_escape_sequence_disowns_the_old_paste() {
    let home = facade_base::test_support::TestFolder::new("actor-expired-escape-and-draft");
    let (mut actor, mut cli, settled) = draft_after_its_hold(&home).await;
    let deadline = actor.typist.draft_deadline().unwrap();
    write_person_bytes(&mut actor, &mut cli, b"\x1b[").await;

    tokio::time::pause();
    let now = Instant::now();
    let classify_by = actor.person.partial_until(now).unwrap();
    assert!(classify_by < deadline);
    tokio::time::advance(deadline - now).await;
    actor.type_next();
    assert_eq!(actor.terminal.queued(), 0);
    assert!(matches!(
        settled.borrow().as_ref(),
        Some(Settled::Kept(message))
            if message.delivery.reason == Some(DeliveryFailure::SubmissionUnconfirmed)
    ));

    tokio::time::resume();
    write_person_bytes(&mut actor, &mut cli, b"I").await;
    assert_eq!(
        actor.terminal.queued(),
        0,
        "a late tail does not restore ownership"
    );
}
