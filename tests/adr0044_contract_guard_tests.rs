// ADR 0044 task 003: each route of the router is in the document.
//
// axum gives no list of the routes of a `Router`, so this test reads the
// router functions from the source. It takes the whole body of each function
// by brace matching, and the path and the methods of each `.route(...)` call
// by parenthesis matching, so a call on more than one line counts. A
// self-check makes sure that the test reads each `.route(` call of each body.
//
// The document is read in-process. A test must not run `cargo` itself: a
// nested build waits on the build lock of the outer `cargo test`.

#[path = "support/route_source.rs"]
mod route_source;

use std::collections::BTreeSet;

use route_source::{Route, function_body, read_routes, routes_in};
use serde_json::Value;

/// Routes in a router that the document does not describe, with the reason.
const UNDOCUMENTED_ROUTES: &[(&str, &str, &str)] = &[
    ("get", "/health", "liveness probe that answers plain text"),
    ("get", "/api", "static HTML explorer page"),
    ("get", "/api.html", "static HTML explorer page"),
    ("get", "/openapi.json", "the document itself"),
];

fn documented(doc: &Value) -> BTreeSet<Route> {
    let mut out = BTreeSet::new();
    for (path, item) in doc["paths"].as_object().expect("paths") {
        for (method, op) in item.as_object().expect("path item") {
            if op.get("responses").is_some() {
                out.insert((method.clone(), path.clone()));
            }
        }
    }
    out
}

fn assert_routes_documented(router_fn: &str, routes: &[Route], document: &Value) {
    let in_document = documented(document);
    for (method, path) in routes {
        if UNDOCUMENTED_ROUTES
            .iter()
            .any(|(m, p, _)| m == method && p == path)
        {
            continue;
        }
        assert!(
            in_document.contains(&(method.clone(), path.clone())),
            "ADR 0044: {} {path} is in {router_fn} but not in the OpenAPI document.\n\
             Add the path to spec_value() in src/openapi.rs, with the $ref of its type.",
            method.to_uppercase()
        );
    }
}

#[test]
fn each_router_route_is_in_primary_document() {
    let mut routes = routes_in(&function_body("src/api.rs", "pub fn build_router("));
    let query = read_routes();
    assert!(
        routes.len() >= 17 && query.len() >= 15,
        "the test read {} router routes and {} query routes, fewer than the source holds",
        routes.len(),
        query.len()
    );
    routes.extend(query);
    let doc = serde_json::to_value(stophammer::openapi::primary_document()).expect("document");
    assert_routes_documented("build_router", &routes, &doc);
}

#[test]
fn each_readonly_router_route_is_in_readonly_document() {
    let body = function_body("src/api.rs", "pub fn build_readonly_router(");
    let mut routes = routes_in(&body);
    if body.contains("query::read_routes(") {
        routes.extend(read_routes());
    }
    assert!(!routes.is_empty(), "the readonly router has no route");
    let doc = serde_json::to_value(stophammer::openapi::readonly_document()).expect("document");
    assert_routes_documented("build_readonly_router", &routes, &doc);
}
