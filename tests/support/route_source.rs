//! Reads the routes of a router function from its source. The ADR 0044
//! contract guards and the ADR 0110 route class test use it.

pub const METHODS: &[&str] = &["get", "post", "put", "patch", "delete"];

/// One route as (method, path). The method is in lower case.
pub type Route = (String, String);

/// The source of the function `signature` in `file`, from the signature to
/// its matching closing brace.
pub fn function_body(file: &str, signature: &str) -> String {
    let path = format!("{}/{file}", env!("CARGO_MANIFEST_DIR"));
    let src = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {path}: {e}"));
    let start = src
        .find(signature)
        .unwrap_or_else(|| panic!("{file} has no `{signature}`"));
    let open = start + src[start..].find('{').expect("function body");
    let mut depth = 0;
    for (offset, c) in src[open..].char_indices() {
        match c {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return src[start..=open + offset].to_string();
                }
            }
            _ => {}
        }
    }
    panic!("{file}: `{signature}` has no closing brace")
}

/// Each (method, path) of each `.route(...)` call in `body`.
pub fn routes_in(body: &str) -> Vec<Route> {
    let mut routes = Vec::new();
    let mut calls = 0;
    let mut rest = body;
    while let Some(pos) = rest.find(".route(") {
        let args_start = pos + ".route(".len();
        let mut depth = 1;
        let mut end = args_start;
        for (offset, c) in rest[args_start..].char_indices() {
            match c {
                '(' => depth += 1,
                ')' => {
                    depth -= 1;
                    if depth == 0 {
                        end = args_start + offset;
                        break;
                    }
                }
                _ => {}
            }
        }
        let args = &rest[args_start..end];
        let quote_start = args.find('"').expect("a route path literal") + 1;
        let quote_end = quote_start + args[quote_start..].find('"').expect("closing quote");
        let path = &args[quote_start..quote_end];
        let handlers = &args[quote_end..];
        let mut methods = 0;
        for method in METHODS {
            let call = format!("{method}(");
            let starts_call = |i: usize| {
                i == 0
                    || !handlers.as_bytes()[i - 1].is_ascii_alphanumeric()
                        && handlers.as_bytes()[i - 1] != b'_'
            };
            if handlers.match_indices(&call).any(|(i, _)| starts_call(i)) {
                routes.push(((*method).to_string(), path.to_string()));
                methods += 1;
            }
        }
        assert!(
            methods > 0,
            "the route {path} has no method this test knows"
        );
        calls += 1;
        rest = &rest[end..];
    }
    assert_eq!(
        calls,
        body.matches(".route(").count(),
        "the test must read each .route( call of the router function"
    );
    routes
}

/// The routes that `query::read_routes` serves at `/v1`: the `group` routes
/// of `group_routes`, which have no `/v1` prefix in the source (ADR 0110
/// §6.1), the music path routes that `read_routes` adds (ADR 0115 §4), and
/// the `node` routes of `node_routes`.
pub fn read_routes() -> Vec<Route> {
    let group = routes_in(&function_body("src/query.rs", "pub fn group_routes("))
        .into_iter()
        .chain(routes_in(&function_body(
            "src/query.rs",
            "pub fn read_routes(",
        )))
        .map(|(method, path)| (method, format!("/v1{path}")));
    group
        .chain(routes_in(&function_body(
            "src/query.rs",
            "pub fn node_routes(",
        )))
        .collect()
}
