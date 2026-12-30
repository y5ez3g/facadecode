//! Messages beside a person's own line in Qoder, over its recorded screens. The kernel runs these
//! tests where it takes a person's keys.

#![cfg(test)]

use super::*;

/// MSG-29, MSG-33. In this macOS recording of Qoder CLI 1.1.112, the hint spans three rows. Each folder name has
/// been replaced with text of the same width.
#[tokio::test]
async fn msg_33_a_message_goes_into_a_box_whose_hint_wraps() {
    let log = include_bytes!("../cases/agent/qoder-20-columns.log");
    let ends = [26, 46, 47, 48, 79, 81, 84];
    a_message_goes_into_a_box_whose_hint_wraps("qoder", log, ends).await;
}
