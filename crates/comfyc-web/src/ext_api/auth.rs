//! RFC 9457 Problem Details と Host / Origin / Bearer 認証。

use super::*;

// ---------------------------------------------------------------------------
// Problem Details と認証
// ---------------------------------------------------------------------------

pub(super) fn respond_problem(
    request: Request,
    status: u16,
    code: &str,
    detail: &str,
    retryable: bool,
    errors: Option<Value>,
    extra: Option<Value>,
) {
    let mut body = json!({
        "type": format!("https://comfychanpuru.example/problems/{code}"),
        "title": code,
        "status": status,
        "detail": detail,
        "code": code,
        "retryable": retryable,
    });
    if let Some(errors) = errors {
        body["errors"] = errors;
    }
    if let Some(extra) = extra {
        if let (Some(obj), Some(extra_obj)) = (body.as_object_mut(), extra.as_object()) {
            for (k, v) in extra_obj {
                obj.insert(k.clone(), v.clone());
            }
        }
    }
    let text = body.to_string();
    let mut resp = Response::from_data(text.into_bytes())
        .with_status_code(status)
        .with_header(
            Header::from_bytes(&b"Content-Type"[..], &b"application/problem+json"[..]).unwrap(),
        )
        .with_header(Header::from_bytes(&b"Connection"[..], &b"close"[..]).unwrap())
        .with_chunked_threshold(usize::MAX);
    if retryable && status == 429 {
        resp = resp.with_header(Header::from_bytes(&b"Retry-After"[..], &b"2"[..]).unwrap());
    }
    let _ = request.respond(resp);
}

pub(super) type ProblemTuple = (u16, &'static str, String);

pub(super) fn problem_tuple(
    status: u16,
    code: &'static str,
    detail: impl Into<String>,
) -> ProblemTuple {
    (status, code, detail.into())
}

pub(super) fn respond_problem_tuple(request: Request, p: ProblemTuple) {
    let retryable = matches!(p.1, "comfyui_unreachable" | "too_many_requests");
    respond_problem(request, p.0, p.1, &p.2, retryable, None, None);
}

pub(super) struct AuthOk {
    pub(super) fingerprint: String,
}

/// Host / Origin 検証と Bearer トークン検証。成功時の指紋を返す。
pub(super) fn authorize(
    request: &Request,
    state: &State,
    method: &Method,
) -> Result<AuthOk, ProblemTuple> {
    // Host 検証 (DNS rebinding 対策)。
    let host_header = request_header(request, "Host");
    if !state.ext.allowed_hosts.is_empty() {
        if let Some(host) = &host_header {
            let hp = host_part(host);
            if !state.ext.allowed_hosts.iter().any(|a| a == hp) {
                return Err(problem_tuple(403, "forbidden", "Host is not allowed"));
            }
        }
    }
    // Origin 検証 (CSRF 対策): Origin あり + 変更系なら同ホストのみ。
    if matches!(method, Method::Post | Method::Delete | Method::Put) {
        if let (Some(origin), host) = (
            request_header(request, "Origin"),
            host_header.clone().unwrap_or_default(),
        ) {
            if !origin.is_empty() && !host.is_empty() {
                let origin_host = origin
                    .split("://")
                    .nth(1)
                    .map(|rest| rest.split('/').next().unwrap_or(""))
                    .unwrap_or("");
                if host_part(origin_host) != host_part(&host) {
                    return Err(problem_tuple(403, "forbidden", "cross-origin request"));
                }
            }
        }
    }
    // トークン。
    if state.ext.token.is_some() || state.ext.previous_token.is_some() {
        let presented = request_header(request, "Authorization").unwrap_or_default();
        let eq = |a: &str, b: &str| -> bool {
            let (mut diff, (x, y)) = (0u8, (a.as_bytes(), b.as_bytes()));
            if x.len() != y.len() {
                return false;
            }
            for i in 0..x.len() {
                diff |= x[i] ^ y[i];
            }
            diff == 0
        };
        // 未設定トークンとの空一致を避けるため、設定済みのトークンだけを比較する。
        let token_ok = state
            .ext
            .token
            .as_ref()
            .is_some_and(|t| eq(&presented, &format!("Bearer {t}")))
            || state
                .ext
                .previous_token
                .as_ref()
                .is_some_and(|t| eq(&presented, &format!("Bearer {t}")));
        if token_ok {
            return Ok(AuthOk {
                fingerprint: state.ext.token_fingerprint(),
            });
        }
        return Err(problem_tuple(
            401,
            "unauthorized",
            "invalid or missing API token",
        ));
    }
    if state.ext.bind_is_loopback {
        return Ok(AuthOk {
            fingerprint: "loopback".to_owned(),
        });
    }
    Err(problem_tuple(
        401,
        "unauthorized",
        "API token required for non-loopback bind",
    ))
}

pub(super) fn authorize_or_respond(
    request: &Request,
    state: &State,
    method: &Method,
) -> Result<AuthOk, ProblemTuple> {
    authorize(request, state, method)
}
