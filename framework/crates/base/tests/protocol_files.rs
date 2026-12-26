//! Checks the published schemas, TypeScript and the generated regions of the interface documents
//! against the typed registries. The documents in `docs/framework/spec/interfaces/` are written by
//! hand around their regions, each between `<!-- generated: NAME -->` and
//! `<!-- end generated: NAME -->`.
//! Regenerate with FACADE_REGENERATE=1 cargo test -p facade-base --test protocol_files.

use serde_json::json;

#[path = "support/codegen.rs"]
mod codegen;

#[test]
fn generated_protocol_files_match_rust_definitions() {
    let root = codegen::repository();
    let extension_ts = root.join("extension/vscode/src/base/frameworkProtocol.ts");
    let files = codegen::generate_daemon_files()
        .into_iter()
        .chain(codegen::generate_keeper_files());
    let regenerate = std::env::var_os("FACADE_REGENERATE").is_some();
    for (name, text) in files {
        let expected = text.replace("\r\n", "\n");
        if regenerate {
            std::fs::write(root.join(name), &expected).unwrap();
            if name == codegen::PROTOCOL_TS {
                std::fs::write(&extension_ts, &expected).unwrap();
            }
        }
        let kept = std::fs::read(root.join(name)).unwrap_or_default();
        assert!(
            std::str::from_utf8(&kept).unwrap().replace("\r\n", "\n") == expected,
            "{name} differs from the Rust definitions. Run \
             FACADE_REGENERATE=1 cargo test -p facade-base --test protocol_files"
        );
        if name == codegen::PROTOCOL_TS {
            assert_eq!(
                kept,
                std::fs::read(&extension_ts).unwrap(),
                "the generated TypeScript copies must match byte for byte",
            );
        }
    }
}

#[test]
fn typescript_types_match_json_schemas() {
    use codegen::typescript_type;
    assert_eq!(
        typescript_type(&json!({
            "type": "array", "items": { "type": "integer" }, "minItems": 2, "maxItems": 2,
        })),
        "[number, number]"
    );
    assert_eq!(
        typescript_type(&json!({ "type": "object", "additionalProperties": { "type": "string" } })),
        "{ readonly [key: string]: string }"
    );
    assert_eq!(
        typescript_type(&json!({ "type": "object" })),
        "Record<string, never>"
    );
    assert_eq!(
        typescript_type(&json!({ "type": "string", "enum": ["running", "ended"] })),
        "'running' | 'ended'"
    );
    assert_eq!(typescript_type(&json!(true)), "unknown");
    assert!(
        std::panic::catch_unwind(|| typescript_type(&json!({ "not": {} }))).is_err(),
        "unsupported schema syntax must fail"
    );
    assert_eq!(
        typescript_type(&json!({ "type": ["integer", "null"] })),
        "number | null",
        "a required nullable field must retain null"
    );
    assert_eq!(
        typescript_type(&json!({
            "type": "object",
            "properties": { "cols": { "type": "integer" }, "report_activity": { "type": "boolean", "default": false } },
            "required": ["cols"],
            "oneOf": [
                { "type": "object", "properties": { "agent": { "type": "string" }, "reference": false },
                  "required": ["agent"] },
                { "type": "object", "properties": { "agent": false, "reference": { "$ref": "#/$defs/AgentRef" } },
                  "required": ["reference"] }
            ]
        })),
        "{ readonly cols: number; readonly report_activity?: boolean } & ({ readonly agent: string; readonly reference?: never } | \
         { readonly agent?: never; readonly reference: AgentRef })"
    );
}
