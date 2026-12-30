//! Messages beside a person's own line in Kiro, over its recorded screens. The kernel runs these
//! tests where it takes a person's keys.

#![cfg(test)]

use super::*;

/// MSG-29, MSG-33. In this macOS recording of Kiro CLI V3, the hint spans two rows. Each folder name has
/// been replaced with text of the same width.
#[tokio::test]
async fn msg_33_a_message_goes_into_a_box_whose_hint_wraps() {
    let log = include_bytes!("../cases/agent/kiro-20-columns.log");
    let ends = [47, 110, 112, 114, 180, 183, 185];
    a_message_goes_into_a_box_whose_hint_wraps("kiro-cli", log, ends).await;
}
