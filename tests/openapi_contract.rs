use std::collections::{BTreeMap, BTreeSet};

const ROUTER_SOURCE: &str = include_str!("../crates/rdrive-http/src/lib.rs");
const OPENAPI: &str = include_str!("../docs/openapi.yaml");
const METHODS: [&str; 7] = ["get", "post", "put", "patch", "delete", "head", "options"];

fn parse_route_args(args: &str) -> Option<(String, Vec<String>)> {
    let trimmed = args.trim_start();
    let mut chars = trimmed.char_indices();
    if chars.next()?.1 != '"' {
        return None;
    }
    let mut path = String::new();
    let mut escaped = false;
    let mut end = 0;
    for (index, character) in chars {
        if escaped {
            path.push(character);
            escaped = false;
        } else if character == '\\' {
            escaped = true;
        } else if character == '"' {
            end = index + 1;
            break;
        } else {
            path.push(character);
        }
    }
    if end == 0 {
        return None;
    }
    let rest = &trimmed[end..];
    let mut methods = Vec::new();
    for method in METHODS {
        let needle = format!("{method}(");
        for (index, _) in rest.match_indices(&needle) {
            let previous = rest[..index].chars().next_back();
            if previous.is_none_or(|value| !(value.is_ascii_alphanumeric() || value == '_')) {
                methods.push(method.to_string());
            }
        }
    }
    Some((path, methods))
}

fn router_routes() -> BTreeSet<(String, String)> {
    let start = ROUTER_SOURCE
        .find("pub fn build_router")
        .expect("build_router must exist");
    let source = &ROUTER_SOURCE[start..];
    let mut routes = BTreeSet::new();
    let mut search = 0;
    while let Some(relative) = source[search..].find(".route(") {
        let open = search + relative + ".route".len();
        let bytes = source.as_bytes();
        let mut depth = 0_i32;
        let mut in_string = false;
        let mut escaped = false;
        let mut close = None;
        for (offset, byte) in bytes[open..].iter().enumerate() {
            let index = open + offset;
            if in_string {
                if escaped {
                    escaped = false;
                } else if *byte == b'\\' {
                    escaped = true;
                } else if *byte == b'"' {
                    in_string = false;
                }
                continue;
            }
            match byte {
                b'"' => in_string = true,
                b'(' => depth += 1,
                b')' => {
                    depth -= 1;
                    if depth == 0 {
                        close = Some(index);
                        break;
                    }
                }
                _ => {}
            }
        }
        let close = close.expect("unbalanced .route(...) call");
        if let Some((path, methods)) = parse_route_args(&source[open + 1..close]) {
            for method in methods {
                routes.insert((path.clone(), method));
            }
        }
        search = close + 1;
    }
    routes
}

fn documented_routes() -> BTreeSet<(String, String)> {
    let mut routes = BTreeSet::new();
    let mut in_paths = false;
    let mut current_path: Option<String> = None;
    for line in OPENAPI.lines() {
        if line == "paths:" {
            in_paths = true;
            continue;
        }
        if !in_paths {
            continue;
        }
        if !line.is_empty() && !line.starts_with(' ') {
            break;
        }
        let indent = line.len() - line.trim_start().len();
        let trimmed = line.trim();
        if indent == 2
            && let Some(value) = trimmed.strip_suffix(':')
            && value.starts_with('/')
        {
            current_path = Some(value.to_string());
        } else if indent == 4
            && let Some(path) = current_path.as_ref()
            && let Some(method) = trimmed.strip_suffix(':')
            && METHODS.contains(&method)
        {
            routes.insert((path.clone(), method.to_string()));
        }
    }
    routes
}

fn component_names() -> BTreeMap<String, BTreeSet<String>> {
    let mut sections: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut in_components = false;
    let mut current_section: Option<String> = None;
    for line in OPENAPI.lines() {
        if line == "components:" {
            in_components = true;
            continue;
        }
        if !in_components {
            continue;
        }
        if !line.is_empty() && !line.starts_with(' ') {
            break;
        }
        let indent = line.len() - line.trim_start().len();
        let trimmed = line.trim();
        if indent == 2
            && let Some(section) = trimmed.strip_suffix(':')
        {
            current_section = Some(section.to_string());
            sections.entry(section.to_string()).or_default();
        } else if indent == 4
            && let Some(section) = current_section.as_ref()
            && let Some(name) = trimmed.strip_suffix(':')
        {
            sections
                .entry(section.clone())
                .or_default()
                .insert(name.to_string());
        }
    }
    sections
}

fn component_references() -> BTreeSet<(String, String)> {
    let mut references = BTreeSet::new();
    let mut search = 0;
    while let Some(relative) = OPENAPI[search..].find("\"#/components/") {
        let start = search + relative + "\"#/components/".len();
        let Some(end) = OPENAPI[start..].find('"') else {
            break;
        };
        let raw = &OPENAPI[start..start + end];
        if let Some((section, name)) = raw.split_once('/') {
            references.insert((section.to_string(), name.to_string()));
        }
        search = start + end + 1;
    }
    references
}

#[test]
fn every_http_route_is_documented_in_openapi() {
    let actual = router_routes();
    let documented = documented_routes();
    let missing: Vec<_> = actual.difference(&documented).cloned().collect();
    let extra: Vec<_> = documented.difference(&actual).cloned().collect();
    assert!(
        missing.is_empty() && extra.is_empty(),
        "OpenAPI contract mismatch\nmissing documentation: {missing:#?}\ndocumented without route: {extra:#?}"
    );
}

#[test]
fn every_openapi_component_reference_resolves() {
    let components = component_names();
    let unresolved: Vec<_> = component_references()
        .into_iter()
        .filter(|(section, name)| {
            !components
                .get(section)
                .is_some_and(|names| names.contains(name))
        })
        .collect();
    assert!(
        unresolved.is_empty(),
        "OpenAPI references point to missing components: {unresolved:#?}"
    );
}
