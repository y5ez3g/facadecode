//! Messages typed into Kiro over its recorded screens. The kernel runs these tests where it
//! delivers messages.

#![cfg(test)]

use super::*;

/// Checks that Kiro's startup redraws on Windows do not trigger an input probe.
mod kiro_windows_probe {
    use super::*;

    /// Kiro's last idle frame before the probe, the probe space's echo, and Kiro's cursor move
    /// after the echo.
    const IDLE: usize = 753;
    const ECHO: usize = 758;
    const CURSOR_MOVE: usize = 759;

    /// The Windows console journal of Kiro CLI V3 (a10, build ae3afa990), from its start at
    /// 120×30 to the two reads after the probe space's echo, each read with its original
    /// boundary. The test folder in its status bar is replaced with equal-width text.
    fn journal() -> Vec<&'static [u8]> {
        let records = recorded_output(include_bytes!("../cases/agent/kiro-windows-probe.log"));
        assert_eq!(records.len(), 761);
        records
    }

    #[tokio::test]
    async fn msg_33_kiro_startup_redraws_do_not_trigger_a_probe() {
        let records = journal();
        let home = facade_base::test_support::TestFolder::new("kiro-windows-probe");
        let (messages, _) = messages();
        let (mut actor, mut cli) = test_actor_sized(&home, &messages, "kiro-cli", 120, 30).await;
        // As for a CLI that Facade Framework started, as it started this one.
        actor.untouched_input = true;
        actor.before_input_box = true;
        for record in &records[..=IDLE] {
            feed(&mut actor, Record::Output(record));
            read_queued_input(&mut actor, &mut cli).await;
        }
        assert!(!records[ECHO].is_empty());
        for record in &records[IDLE + 1..=CURSOR_MOVE] {
            feed(&mut actor, Record::Output(record));
            actor.type_next();
            assert!(actor.pending_delivery.is_none());
            assert_eq!(read_queued_input(&mut actor, &mut cli).await, b"");
        }
        let settled = queue_a_message(
            &mut actor,
            &messages,
            Instant::now() + Duration::from_secs(20),
        );
        // The first character goes once the input was still for 200 ms (MSG-33).
        until_offered(&mut actor).await;
        let header = actor
            .pending_delivery
            .as_ref()
            .expect("first character")
            .write
            .clone();
        assert!(header == b"a" || header == b"\x1b[200~a\x1b[201~");
        issue_delivery(&mut actor).await;
        expect_cli_input(&mut cli, &header);
        assert!(settled.borrow().is_none());
    }
}
