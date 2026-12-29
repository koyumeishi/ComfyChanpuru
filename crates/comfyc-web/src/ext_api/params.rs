//! 生成リクエストの静的検証と入力束縛。

use super::*;

// ---------------------------------------------------------------------------
// 生成: 検証と束縛
// ---------------------------------------------------------------------------

/// descriptor の param は flag 化済み (`type` 入れ子を持たない) ので自身を返す。
/// 互換のため入れ子 `type` を持つ場合も扱う。
pub(super) fn param_type(p: &Value) -> Value {
    p.get("type").cloned().unwrap_or_else(|| p.clone())
}

/// ファイル param か (descriptor の widget / media 指定による)。
pub(super) fn is_file_param(p: &Value) -> bool {
    let ty = param_type(p);
    ty.get("widget").and_then(Value::as_str) == Some("file")
        || (ty.get("media").is_some()
            && matches!(ty.get("kind").and_then(Value::as_str), Some("str" | "enum")))
        || ty.get("element_widget").and_then(Value::as_str) == Some("file")
}

pub(super) fn validate_static(
    descriptor: &Value,
    values: &Map<String, Value>,
    inputs: &Map<String, Value>,
) -> Result<Vec<Value>, Map<String, Value>> {
    let selected: Vec<Value> = descriptor
        .get("params")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let union_names: std::collections::HashSet<String> = selected
        .iter()
        .filter_map(|p| p.get("name").and_then(Value::as_str).map(str::to_owned))
        .collect();
    let selected_by_name: HashMap<String, Value> = selected
        .iter()
        .filter_map(|p| {
            p.get("name")
                .and_then(Value::as_str)
                .map(|n| (n.to_owned(), p.clone()))
        })
        .collect();
    let lookup = |name: &str| -> Option<Value> { selected_by_name.get(name).cloned() };

    let mut errors = Map::new();
    let mut err = |name: &str, msg: &str| {
        errors.insert(name.to_owned(), json!(msg));
    };

    for key in values.keys() {
        if !union_names.contains(key) {
            err(key, "unknown param");
        }
    }
    for key in inputs.keys() {
        match lookup(key) {
            None => err(key, "unknown param"),
            Some(p) => {
                if !is_file_param(&p) {
                    err(key, "not a file param");
                }
            }
        }
    }

    for (name, value) in values {
        let Some(p) = lookup(name) else { continue };
        let ty = param_type(&p);
        let kind = ty.get("kind").and_then(Value::as_str).unwrap_or("str");
        if is_file_param(&p) {
            if !value.is_string() {
                err(name, "file param must be a filename string in `values`");
            }
            continue;
        }
        match kind {
            "bool" => {
                if !value.is_boolean() {
                    err(name, "expected bool");
                }
            }
            "color" => {
                let ok = value
                    .as_str()
                    .is_some_and(|s| comfyc_graph::format_color_value(s, "hex").is_some());
                if !ok {
                    err(name, "invalid color value (expected #rrggbb)");
                }
            }
            "str" => match value.as_str() {
                None => err(name, "expected string"),
                Some(s) if s.chars().count() > 10000 => err(name, "string too long"),
                _ => {}
            },
            "enum" => match value.as_str() {
                None => err(name, "expected string"),
                Some(_) => {
                    if let Some(opts) = ty.get("options").and_then(Value::as_array) {
                        if !opts.is_empty() && !opts.contains(value) {
                            err(name, "value not in options");
                        }
                    }
                }
            },
            "int" | "seed" => {
                let Some(n) = value.as_i64().or_else(|| value.as_u64().map(|u| u as i64)) else {
                    err(name, "expected integer");
                    continue;
                };
                if value.is_f64() {
                    err(name, "expected integer");
                    continue;
                }
                if let Some(min) = ty.get("min").and_then(Value::as_f64) {
                    if (n as f64) < min {
                        err(name, "below minimum");
                    }
                }
                if let Some(max) = ty.get("max").and_then(Value::as_f64) {
                    let exclusive = ty
                        .get("max_exclusive")
                        .and_then(Value::as_bool)
                        .unwrap_or(false);
                    if exclusive {
                        if (n as f64) >= max {
                            err(name, "at or above exclusive maximum");
                        }
                    } else if (n as f64) > max {
                        err(name, "above maximum");
                    }
                }
            }
            "float" => {
                let Some(n) = value.as_f64() else {
                    err(name, "expected number");
                    continue;
                };
                if !n.is_finite() {
                    err(name, "expected finite number");
                    continue;
                }
                if let Some(min) = ty.get("min").and_then(Value::as_f64) {
                    if n < min {
                        err(name, "below minimum");
                    }
                }
                if let Some(max) = ty.get("max").and_then(Value::as_f64) {
                    let exclusive = ty
                        .get("max_exclusive")
                        .and_then(Value::as_bool)
                        .unwrap_or(false);
                    if exclusive {
                        if n >= max {
                            err(name, "at or above exclusive maximum");
                        }
                    } else if n > max {
                        err(name, "above maximum");
                    }
                }
            }
            "list" => {
                let Some(arr) = value.as_array() else {
                    err(name, "expected array");
                    continue;
                };
                if arr.len() > 100 {
                    err(name, "list too long");
                    continue;
                }
                let element_kind = ty.get("element_kind").and_then(Value::as_str).unwrap_or("");
                for item in arr {
                    match element_kind {
                        "bool" if !item.is_boolean() => {
                            err(name, "list<bool> elements must be bool")
                        }
                        "color"
                            if item.as_str().is_none_or(|s| {
                                comfyc_graph::format_color_value(s, "hex").is_none()
                            }) =>
                        {
                            err(name, "invalid color in list")
                        }
                        _ => {}
                    }
                }
            }
            _ => {
                // 宣言型不明の場合は通す (compile 側の最終検証に委ねる)。
                if value.is_array() {
                    err(name, "array value only allowed for list params");
                }
            }
        }
    }

    // 必須チェック (既定値キーの無い param)。
    for p in &selected {
        let Some(name) = p.get("name").and_then(Value::as_str) else {
            continue;
        };
        if p.get("default").is_none() && !values.contains_key(name) && !inputs.contains_key(name) {
            err(name, "required param missing");
        }
    }

    if errors.is_empty() {
        Ok(selected)
    } else {
        Err(errors)
    }
}

/// 1つの入力参照を束縛値 (注釈形ファイル名) へ解決する。
pub(super) fn bind_one_ref(
    state: &State,
    server: &str,
    job_subfolder: &str,
    temp_subfolders: &mut Vec<String>,
    reference: &Value,
    fingerprint: &str,
) -> Result<String, ProblemTuple> {
    match reference {
        Value::String(s) => Ok(s.clone()),
        Value::Object(obj) => {
            if let Some(filename) = obj.get("filename").and_then(Value::as_str) {
                return Ok(filename.to_owned());
            }
            if let Some(upload_id) = obj.get("uploadId").and_then(Value::as_str) {
                let reg = state
                    .ext_uploads
                    .lock()
                    .unwrap()
                    .get(upload_id)
                    .cloned_reg();
                let Some(reg) = reg else {
                    return Err(problem_tuple(422, "validation_failed", "unknown uploadId"));
                };
                if reg.fingerprint != fingerprint {
                    return Err(problem_tuple(404, "not_found", "upload not found"));
                }
                if reg.server != server {
                    return Err(problem_tuple(
                        422,
                        "validation_failed",
                        "upload belongs to a different server",
                    ));
                }
                if !temp_subfolders.contains(&reg.subfolder) {
                    temp_subfolders.push(reg.subfolder.clone());
                }
                return Ok(format!("{}/{}[temp]", reg.subfolder, reg.filename));
            }
            if let Some(b64) = obj.get("$base64").and_then(Value::as_str) {
                let media_hint = obj
                    .get("mediaType")
                    .and_then(Value::as_str)
                    .unwrap_or("application/octet-stream");
                // エンコード長で先に弾く (メモリ見積もり design/11 §14.1)。
                let stripped: String = b64.chars().filter(|c| !c.is_whitespace()).collect();
                let max_chars = (state.ext.max_input_bytes / 3 + 1) * 4;
                if stripped.len() > max_chars {
                    return Err(problem_tuple(
                        413,
                        "payload_too_large",
                        "base64 input too large",
                    ));
                }
                let bytes = BASE64
                    .decode(stripped.as_bytes())
                    .map_err(|_| problem_tuple(422, "validation_failed", "invalid base64"))?;
                if bytes.len() > state.ext.max_input_bytes {
                    return Err(problem_tuple(
                        413,
                        "payload_too_large",
                        "decoded input too large",
                    ));
                }
                let info = validate_media(&bytes, media_hint).map_err(|_| {
                    problem_tuple(422, "validation_failed", "invalid media in base64")
                })?;
                check_pixel_limits(&info)?;
                if !temp_subfolders.iter().any(|s| s == job_subfolder) {
                    temp_subfolders.push(job_subfolder.to_owned());
                }
                let (sub, name) = place_temp(state, server, &bytes, &info, job_subfolder)?;
                return Ok(format!("{sub}/{name}[temp]"));
            }
            Err(problem_tuple(
                422,
                "validation_failed",
                "input reference must have `uploadId`, `filename`, or `$base64`",
            ))
        }
        _ => Err(problem_tuple(
            422,
            "validation_failed",
            "input reference must be a string or object",
        )),
    }
}

pub(super) trait CloneReg {
    fn cloned_reg(&self) -> Option<UploadReg>;
}
impl CloneReg for Option<&UploadReg> {
    fn cloned_reg(&self) -> Option<UploadReg> {
        self.map(|r| UploadReg {
            server: r.server.clone(),
            subfolder: r.subfolder.clone(),
            filename: r.filename.clone(),
            fingerprint: r.fingerprint.clone(),
        })
    }
}

pub(super) fn bind_inputs(
    state: &State,
    server: &str,
    selected: &[Value],
    inputs: &Map<String, Value>,
    fingerprint: &str,
    job_subfolder: &str,
) -> Result<(Map<String, Value>, Vec<String>), ProblemTuple> {
    let mut bindings = Map::new();
    let mut temp_subfolders: Vec<String> = Vec::new();
    for (name, reference) in inputs {
        let Some(p) = selected
            .iter()
            .find(|p| p.get("name").and_then(Value::as_str) == Some(name.as_str()))
        else {
            return Err(problem_tuple(
                422,
                "validation_failed",
                "unknown file param",
            ));
        };
        let ty = param_type(p);
        let is_list_file = ty.get("kind").and_then(Value::as_str) == Some("list");
        if is_list_file {
            let Some(arr) = reference.as_array() else {
                return Err(problem_tuple(
                    422,
                    "validation_failed",
                    "list file param expects an array of references",
                ));
            };
            let mut bound = Vec::new();
            for item in arr {
                bound.push(json!(bind_one_ref(
                    state,
                    server,
                    job_subfolder,
                    &mut temp_subfolders,
                    item,
                    fingerprint,
                )?));
            }
            bindings.insert(name.clone(), json!(bound));
        } else {
            bindings.insert(
                name.clone(),
                json!(bind_one_ref(
                    state,
                    server,
                    job_subfolder,
                    &mut temp_subfolders,
                    reference,
                    fingerprint,
                )?),
            );
        }
    }
    Ok((bindings, temp_subfolders))
}
