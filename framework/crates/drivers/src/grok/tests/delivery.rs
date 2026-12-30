//! Messages typed into Grok Build over its recorded screens. The kernel runs these tests where it
//! delivers messages.

#![cfg(test)]

use super::*;

/// MSG-33, MSG-34. On a Windows console in a terminal 60 columns wide, as recorded, a message's
/// last row and the space after it can fill the input's width: Grok Build then draws the caret on
/// the blank row under it, with no terminal wrap or line feed. Enter goes, also for a message that
/// ended in a line break, which is typed without it. The second message fills the row by itself,
/// and Grok leaves its space out.
#[tokio::test(start_paused = true)]
async fn msg_34_a_message_that_fills_its_last_row_is_submitted_on_windows() {
    let (keep_clock, blocked) = hold_clock();
    let grok = recorded_output(include_bytes!("../cases/agent/grok-win32-full-row.log"));
    assert_eq!(grok.len(), 104);
    for (frames, begins, number, letters) in [(&grok[..76], 74, 7, 40), (&grok[..], 103, 8, 41)] {
        for ending in ["", "\n"] {
            let text = format!(
                "📨 Message m{number} from command line\nReply OK {}{ending}",
                "a".repeat(letters)
            );
            let alt_enter = facade_base::terminal::KeyRecord::enter("Alt+Enter").unwrap();
            enter_goes_after_a_full_last_row("grok", alt_enter, frames, begins, text).await;
        }
    }
    drop(keep_clock);
    blocked.await.unwrap();
}
