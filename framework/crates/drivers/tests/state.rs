//! The state readers against the screens recorded in the JSON files of each CLI's `cases/state`. Each
//! screen's label names the CLI's version, the system it ran on and the screen; it expects
//! `working`, `idle`, `blocked:<kind>`, `error:<the CLI's words>`, or `none` where the screen is no
//! evidence. A CLI's own tests say which of these its recordings must show.

mod recorded;
#[path = "support/states.rs"]
mod states;

use facade_drivers::catalog;
use states::{read_state, written};

#[test]
fn every_recorded_state_screen_reads_as_it_expects() {
    let (mut read, mut wrong) = (0, Vec::new());
    for (name, folder) in recorded::cases() {
        let cli = catalog().get(&name).unwrap().unwrap();
        for path in recorded::json_files(&folder.join("state")) {
            for (screen, view) in recorded::replay(&path) {
                let expect = screen["expect"].as_str().unwrap();
                let shown = written(read_state(cli, &view.into()));
                if shown != expect {
                    let label = &screen["label"];
                    wrong.push(format!("{name}, {label}: {shown}, expected {expect}"));
                }
                read += 1;
            }
        }
    }
    assert!(read > 0, "no recorded state screens");
    assert!(
        wrong.is_empty(),
        "{} of {read} screens produced an unexpected state:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
}
