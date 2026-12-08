// musicindex ADR 0125 R-API-3: stophammer keeps the read-only OpenAPI
// document in `docs/openapi.json`. musicindex-lib copies the file from a
// pinned stophammer revision and makes its client types from it.
//
// The test makes the document in-process, with the same form as
// `src/bin/gen_openapi.rs --readonly`. A test must not run `cargo` itself,
// because a nested build waits on the build lock of the outer `cargo test`.

#[test]
fn committed_openapi_document_is_current() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/docs/openapi.json");
    let committed = std::fs::read_to_string(path).unwrap_or_default();
    let generated = serde_json::to_string_pretty(&stophammer::openapi::readonly_document())
        .expect("OpenAPI document must serialise")
        + "\n";
    assert!(
        committed == generated,
        "musicindex ADR 0125 R-API-3: docs/openapi.json is not current. \
         Run `cargo run --quiet --bin gen_openapi -- --readonly > docs/openapi.json` \
         and commit the file."
    );
}
