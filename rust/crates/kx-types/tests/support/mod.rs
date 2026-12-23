//! Loads the contract in `api/` and validates JSON
//! against the OpenAPI components and the JSON Schemas.

use std::path::PathBuf;
use std::sync::OnceLock;

use jsonschema::{OpenApi, Registry};
use serde_json::Value;

pub const OPENAPI_URI: &str = "https://kx-bridge.local/openapi.yaml";
pub const SCHEMAS_URI: &str = "https://kx-bridge.local/schemas/";
const SCHEMA_FILES: [&str; 5] =
    ["common.json", "event.json", "events-page.json", "print-job-event.json", "printer-error-event.json"];

pub fn contract_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../api")
}

pub fn read(relative: &str) -> String {
    let path = contract_dir().join(relative);
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()))
}

pub fn openapi_text() -> &'static str {
    static TEXT: OnceLock<String> = OnceLock::new();
    TEXT.get_or_init(|| read("openapi.yaml"))
}

pub fn openapi() -> &'static Value {
    static DOC: OnceLock<Value> = OnceLock::new();
    DOC.get_or_init(|| {
        // OpenAPI 3.1 documents are YAML 1.2: `on`/`yes`/`no` are strings, not
        // booleans. The contract relies on this (`required: [on]` in setLight).
        let mut options = serde_saphyr::Options::default();
        options.strict_booleans = true;
        serde_saphyr::from_str_with_options(openapi_text(), options).expect("openapi.yaml parses")
    })
}

fn schema(name: &str) -> Value {
    serde_json::from_str(&read(&format!("schemas/{name}"))).expect("schema parses")
}

fn registry() -> &'static Registry<'static> {
    static REGISTRY: OnceLock<Registry<'static>> = OnceLock::new();
    REGISTRY.get_or_init(|| {
        let mut builder = Registry::new().add(OPENAPI_URI, OpenApi::document(openapi())).expect("openapi resource");
        for name in SCHEMA_FILES {
            builder = builder.add(format!("{SCHEMAS_URI}{name}"), schema(name)).expect("schema resource");
        }
        builder.prepare().expect("registry resolves every $ref offline")
    })
}

/// Validation errors of `instance` against the OpenAPI schema at JSON
/// `pointer` (for example `/components/schemas/Job`), as readable lines.
pub fn openapi_errors(pointer: &str, instance: &Value) -> Vec<String> {
    let validator = options()
        .build_at(OPENAPI_URI, pointer)
        .unwrap_or_else(|e| panic!("build validator for openapi.yaml#{pointer}: {e}"));
    validator.iter_errors(instance).map(|e| format!("{} at {}", e, e.instance_path())).collect()
}

/// Validation errors of `instance` against `schemas/<name>`.
pub fn schema_file_errors(name: &str, instance: &Value) -> Vec<String> {
    let validator = options()
        .build(&serde_json::json!({ "$ref": format!("{SCHEMAS_URI}{name}") }))
        .unwrap_or_else(|e| panic!("build validator for {name}: {e}"));
    validator.iter_errors(instance).map(|e| format!("{} at {}", e, e.instance_path())).collect()
}

fn options() -> jsonschema::ValidationOptions<'static> {
    jsonschema::options().with_registry(registry()).should_validate_formats(true).offline()
}

/// The `enum` list at a JSON pointer, without `null`.
pub fn enum_at(document: &Value, pointer: &str) -> Vec<String> {
    let list = document.pointer(pointer).unwrap_or_else(|| panic!("no enum at {pointer}"));
    list.as_array()
        .unwrap_or_else(|| panic!("{pointer} is not an array"))
        .iter()
        .filter_map(|v| v.as_str().map(str::to_owned))
        .collect()
}

pub fn common_schema() -> Value {
    schema("common.json")
}
