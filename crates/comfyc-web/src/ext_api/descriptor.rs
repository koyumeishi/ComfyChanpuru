//! descriptor 投影と recipe 参照の解決 (issue #40: recipe.json / library: 廃止)。

use super::*;

// ---------------------------------------------------------------------------
// descriptor 投影
// ---------------------------------------------------------------------------

pub(super) fn project_outputs(descriptor: &Value) -> Vec<Value> {
    let mut out = Vec::new();
    if let Some(arr) = descriptor.get("outputs").and_then(Value::as_array) {
        for entry in arr {
            let node = entry
                .get("node")
                .and_then(Value::as_str)
                .or_else(|| entry.get("json_id").and_then(Value::as_str))
                .unwrap_or("")
                .to_owned();
            let (sink, persistent) = if let Some(sink) = entry.get("sink").and_then(Value::as_str) {
                (
                    sink.to_owned(),
                    entry
                        .get("persistent")
                        .and_then(Value::as_bool)
                        .unwrap_or(false),
                )
            } else if node.contains("Preview") {
                ("preview".to_owned(), false)
            } else if node.contains("Save") {
                ("save".to_owned(), true)
            } else {
                ("other".to_owned(), false)
            };
            out.push(json!({
                "node": node,
                "kind": entry.get("kind").cloned().unwrap_or(json!("image")),
                "sink": sink,
                "persistent": persistent,
            }));
        }
    }
    out
}

pub(super) fn project_params(params: &[Value]) -> Vec<Value> {
    params
        .iter()
        .map(|p| {
            let ty = param_type(p);
            let flat = |key: &str| ty.get(key).cloned().unwrap_or(Value::Null);
            let mut obj = json!({
                "name": p.get("name").cloned().unwrap_or(Value::Null),
                "kind": flat("kind"),
                "widget": flat("widget"),
                "default": p.get("default").cloned().unwrap_or(Value::Null),
                "required": p.get("default").is_none() && p.get("control").is_none(),
            });
            for key in [
                "control",
                "media",
                "on",
                "off",
                "format",
                "options",
                "min",
                "max",
                "max_exclusive",
                "step",
                "element_widget",
                "element_kind",
            ] {
                if let Some(v) = ty.get(key).or_else(|| p.get(key)) {
                    obj[key] = v.clone();
                }
            }
            obj
        })
        .collect()
}

pub(super) fn input_schema_for(params: &[Value]) -> Value {
    let mut properties = Map::new();
    let mut required: Vec<Value> = Vec::new();
    for p in params {
        let name = p
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        if name.is_empty() {
            continue;
        }
        let kind = p.get("kind").and_then(Value::as_str).unwrap_or("str");
        let is_file =
            p.get("widget").and_then(Value::as_str) == Some("file") || p.get("media").is_some();
        let schema = if is_file {
            json!({"type": "string", "description": "file reference (filename or uploadId via inputs)"})
        } else {
            match kind {
                "int" | "seed" => {
                    let mut s = json!({"type": "integer"});
                    if let Some(v) = p.get("min") {
                        s["minimum"] = v.clone();
                    }
                    if let Some(v) = p.get("max") {
                        s["maximum"] = v.clone();
                    }
                    s
                }
                "float" => {
                    let mut s = json!({"type": "number"});
                    if let Some(v) = p.get("min") {
                        s["minimum"] = v.clone();
                    }
                    if let Some(v) = p.get("max") {
                        s["maximum"] = v.clone();
                    }
                    s
                }
                "bool" => json!({"type": "boolean"}),
                "color" => json!({"type": "string", "format": "color-hex"}),
                "enum" => {
                    let mut s = json!({"type": "string"});
                    if let Some(opts) = p.get("options") {
                        s["enum"] = opts.clone();
                    }
                    s
                }
                "list" => json!({"type": "array"}),
                _ => json!({"type": "string"}),
            }
        };
        if p.get("required").and_then(Value::as_bool).unwrap_or(false) && !is_file {
            required.push(json!(name));
        }
        properties.insert(name, schema);
    }
    json!({
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "type": "object",
        "properties": properties,
        "required": required,
        "additionalProperties": false,
    })
}

pub(super) fn make_descriptor(recipe_ref: &str, name: &str, src: &Value) -> Value {
    let params_arr: Vec<Value> = src
        .get("params")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let params = project_params(&params_arr);
    json!({
        "ref": recipe_ref,
        "name": name,
        "description": src.pointer("/meta/description").and_then(Value::as_str).unwrap_or(""),
        "params": params,
        "outputs": project_outputs(src),
        "inputSchema": input_schema_for(&params),
        "meta": {
            "source_sha256": src.pointer("/meta/source_sha256").cloned().unwrap_or(Value::Null),
            "schema_fingerprint": src.get("schema_fingerprint").cloned().unwrap_or(Value::Null),
        },
    })
}

pub(super) fn descriptor_etag(recipe_ref: &str, src: &Value) -> String {
    let material = format!(
        "{recipe_ref}:{}:{}",
        src.pointer("/meta/source_sha256")
            .and_then(Value::as_str)
            .unwrap_or(""),
        src.get("schema_fingerprint")
            .and_then(Value::as_str)
            .unwrap_or("")
    );
    format!("\"{}\"", sha256_hex(material.as_bytes()))
}

// ---------------------------------------------------------------------------
// recipe 解決 (tree: のみ)
// ---------------------------------------------------------------------------

pub(super) fn resolve_tree_recipe(
    state: &State,
    recipe_id: &str,
) -> Result<(String, Value), ProblemTuple> {
    let segs: Vec<&str> = recipe_id.split('/').collect();
    let Some(stem) = segs.last().and_then(|s| sanitize_recipe_segment(s)) else {
        return Err(problem_tuple(400, "bad_request", "invalid recipe id"));
    };
    let container_rel = segs[..segs.len().saturating_sub(1)].join("/");
    let Some(recipe_dir) = find_recipe_dir(state, &container_rel) else {
        return Err(problem_tuple(404, "not_found", "recipe not found"));
    };
    let Some(schema) = current_schema(state) else {
        return Err(problem_tuple(
            409,
            "schema_not_loaded",
            "no node schema loaded",
        ));
    };
    let lib_paths = recipe_lib_paths(state);
    compile_recipe_entry_descriptor(&recipe_dir, &stem, &schema, &lib_paths)
        .map_err(|e| problem_tuple(400, "bad_request", e))
}

pub(super) fn resolve_ref(
    state: &State,
    recipe_ref: &str,
) -> Result<(String, Value), ProblemTuple> {
    if let Some(id) = recipe_ref.strip_prefix("tree:") {
        resolve_tree_recipe(state, id)
    } else {
        Err(problem_tuple(
            422,
            "validation_failed",
            "recipeRef must start with `tree:`",
        ))
    }
}
