//! What every CLI's launch does with the person's start prompt.

use std::collections::BTreeMap;

use crate::composed::{resume, start};
use crate::launches::{PERSON, report, words};
use facade_kernel::arguments::replayable;

/// START-64: each CLI gets its start prompt at the start, in the form its rule's `session.prompt`
/// says, and a resume leaves it out, also from saved words that still hold it, as an earlier
/// version saved them.
#[test]
fn a_resume_leaves_out_the_start_prompt_the_saved_words_hold() {
    use facade_kernel::session::PromptWords;
    let prompt = "Fix the bug";
    let session = "96da4482-2bae-4a45-b193-a5664c19826b";
    for rule in facade_drivers::catalog().clis() {
        if rule.profile().session.resume.is_none() {
            continue;
        }
        let input = &rule.profile().session.prompt;
        let given = match (input.words, input.options.first()) {
            (PromptWords::All, _) => words(&[prompt]),
            (PromptWords::AfterEnd, _) => words(&["--", prompt]),
            (PromptWords::None, Some(option)) => words(&[option, prompt]),
            (PromptWords::None, None) => continue,
        };
        let start = start(
            rule,
            &given,
            Some(&report()),
            None,
            &BTreeMap::new(),
            PERSON,
        );
        let cli = rule.name();
        assert!(
            start.command.iter().any(|word| word == prompt),
            "{cli}: {:?}",
            start.command
        );
        assert!(replayable(rule, &given).is_empty(), "{cli}");
        let resume = resume(
            rule,
            session,
            &given,
            Some(&report()),
            None,
            &BTreeMap::new(),
            PERSON,
        )
        .unwrap();
        assert!(
            !resume.command.iter().any(|word| word.contains(prompt)),
            "{cli}: {:?}",
            resume.command
        );
    }
}
