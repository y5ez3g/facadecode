//! Reads the launcher that a server entry runs.

/// What a server entry's launcher runs, as text: its words, or on Windows the script its encoded
/// PowerShell command holds.
pub(crate) fn launcher_text(server: &serde_json::Value) -> String {
    let args: Vec<&str> = server["args"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(serde_json::Value::as_str)
        .collect();
    let encoded = args
        .iter()
        .position(|arg| *arg == "-EncodedCommand")
        .and_then(|at| args.get(at + 1))
        .and_then(|text| facade_base::base64::decode(text).ok());
    match encoded {
        Some(bytes) => {
            let (pairs, rest) = bytes.as_chunks::<2>();
            assert!(rest.is_empty(), "encoded PowerShell is UTF-16");
            let units: Vec<u16> = pairs.iter().copied().map(u16::from_le_bytes).collect();
            String::from_utf16(&units).expect("encoded PowerShell is UTF-16")
        }
        None => args.join(" "),
    }
}
