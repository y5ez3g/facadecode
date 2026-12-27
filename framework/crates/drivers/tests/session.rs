//! The session IDs that the CLIs write.

use facade_kernel::rules::session::registered_id;

const ID: &str = "86da4482-2bae-4a45-b193-a5664c19826a";

/// Reads an ID whose CLI is not known.
fn registered(text: &str) -> Option<String> {
    registered_id(facade_drivers::catalog(), text)
}

#[test]
fn a_session_id_is_a_uuid_written_in_lowercase_or_opencode_s_or_devin_s_as_it_is() {
    assert_eq!(registered(&ID.to_uppercase()).as_deref(), Some(ID));
    assert_eq!(registered("ses_1F2e3D").as_deref(), Some("ses_1F2e3D"));
    let longest = format!("ses_{}", "a".repeat(64));
    assert_eq!(registered(&longest), Some(longest.clone()));
    assert_eq!(
        registered("pickled-fighter").as_deref(),
        Some("pickled-fighter")
    );
    let longest_name = format!("{}-{}", "a".repeat(31), "b".repeat(32));
    assert_eq!(registered(&longest_name), Some(longest_name.clone()));
    for wrong in [
        "",
        "86da4482",
        "86da4482-2bae-4a45-b193-a5664c19826",
        "86da4482-2bae-4a45-b193-a5664c19826g",
        " 86da4482-2bae-4a45-b193-a5664c19826a",
        "ses_",
        "ses_a-b",
        "SES_abc",
        &format!("{longest}a"),
        "pickled",
        "Pickled-fighter",
        "pickled--fighter",
        "-pickled",
        "pickled-",
        "pickled_fighter",
        "pickled-fighter-2",
        &format!("{longest_name}a"),
    ] {
        assert!(registered(wrong).is_none(), "{wrong:?}");
    }
}
