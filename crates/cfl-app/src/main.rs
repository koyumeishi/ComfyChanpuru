//! `cfl-app`: 生成用 Web アプリ (M5 v0)。
//!
//! bundle.json を読み込み、param フォームを自動生成して ComfyUI で実行する。
//! サーバは静的ページ配信と `/api/patch` (param 適用) のみを担当し、
//! 実行自体はブラウザから ComfyUI API へ直接行う (patch ロジックは
//! `cfl-client::apply_params` に集約)。
//!
//! 起動: `cfl-app [--host 127.0.0.1] [--port 8765]` → ブラウザで表示URLを開く。

use clap::Parser;
use serde_json::{json, Value};
use tiny_http::{Header, Method, Request, Response, Server};

#[derive(Parser)]
#[command(name = "cfl-app", version, about = "ComfyFlow generation app (bundle consumer)")]
struct Args {
    /// リッスンポート (0 = 空きポートを自動選択)
    #[arg(long = "port", default_value_t = 8765)]
    port: u16,
    /// バインドアドレス
    #[arg(long = "host", default_value = "127.0.0.1")]
    host: String,
}

fn main() {
    let args = Args::parse();
    let server = Server::http((args.host.as_str(), args.port)).expect("bind cfl-app server");
    println!("cfl-app listening on http://{}", server.server_addr());
    use std::io::Write;
    let _ = std::io::stdout().flush();
    for request in server.incoming_requests() {
        handle(request);
    }
}

fn handle(request: Request) {
    let method = request.method().clone();
    let url = request.url().to_owned();
    let path = url.split('?').next().unwrap_or("/").to_owned();
    match (method, path.as_str()) {
        (Method::Get, "/") | (Method::Get, "/index.html") => {
            respond_text(request, 200, "text/html; charset=utf-8", INDEX_HTML);
        }
        (Method::Get, "/healthz") => {
            respond_text(request, 200, "text/plain; charset=utf-8", "ok");
        }
        (Method::Post, "/api/patch") => handle_patch(request),
        _ => respond_text(request, 404, "text/plain; charset=utf-8", "not found"),
    }
}

fn handle_patch(mut request: Request) {
    let mut body = String::new();
    if request.as_reader().read_to_string(&mut body).is_err() {
        respond_json(request, 400, json!({"error": "failed to read request body"}));
        return;
    }
    let parsed: Value = match serde_json::from_str(&body) {
        Ok(v) => v,
        Err(e) => {
            respond_json(request, 400, json!({"error": format!("invalid JSON: {e}")}));
            return;
        }
    };
    let Some(bundle) = parsed.get("bundle") else {
        respond_json(request, 400, json!({"error": "missing `bundle`"}));
        return;
    };
    let empty = serde_json::Map::new();
    let values = parsed
        .get("values")
        .and_then(Value::as_object)
        .unwrap_or(&empty);
    match cfl_client::apply_params(bundle, values) {
        Ok(prompt) => respond_json(request, 200, prompt),
        Err(msg) => respond_json(request, 400, json!({"error": msg})),
    }
}

fn respond_text(request: Request, status: u16, content_type: &str, body: &str) {
    let header =
        Header::from_bytes(&b"Content-Type"[..], content_type.as_bytes()).unwrap();
    let resp = Response::from_string(body.to_owned())
        .with_status_code(status)
        .with_header(header);
    let _ = request.respond(resp);
}

fn respond_json(request: Request, status: u16, value: Value) {
    let body = value.to_string();
    respond_text(request, status, "application/json", &body);
}

const INDEX_HTML: &str = r##"<!doctype html>
<html lang="ja">
<head>
<meta charset="utf-8">
<title>ComfyFlow — Generate</title>
<style>
  body { font-family: system-ui, sans-serif; margin: 2rem auto; max-width: 760px; padding: 0 1rem; background: #16181d; color: #e8eaed; }
  h1 { font-size: 1.4rem; }
  label { display: block; margin: .6rem 0 .2rem; font-size: .9rem; color: #b9bec7; }
  input[type=text], textarea, select, input[type=number] { width: 100%; box-sizing: border-box; padding: .45rem; background: #22262f; color: #e8eaed; border: 1px solid #3a4050; border-radius: 6px; }
  button { margin-top: 1rem; padding: .6rem 1.4rem; background: #4f7cff; color: #fff; border: 0; border-radius: 6px; cursor: pointer; font-size: 1rem; }
  button:disabled { opacity: .5; cursor: wait; }
  #status { margin-top: .8rem; color: #9fb4ff; min-height: 1.2em; }
  #gallery { display: grid; grid-template-columns: repeat(auto-fill, minmax(220px, 1fr)); gap: .8rem; margin-top: 1rem; }
  #gallery img { width: 100%; border-radius: 8px; }
  .row { display: flex; gap: .6rem; align-items: end; }
  .row > div { flex: 1; }
</style>
</head>
<body>
<h1>ComfyFlow — Generate</h1>
<div class="row">
  <div>
    <label for="server">ComfyUI server</label>
    <input type="text" id="server" value="http://127.0.0.1:8189">
  </div>
  <div>
    <label for="bundleFile">Bundle (.bundle.json)</label>
    <input type="file" id="bundleFile" accept=".json,application/json">
  </div>
</div>
<div id="meta"></div>
<form id="params"></form>
<button id="generate" disabled>Generate</button>
<div id="status"></div>
<div id="gallery"></div>
<script>
let bundle = null;

const $ = (id) => document.getElementById(id);
const status = (msg) => { $('status').textContent = msg; };

$('bundleFile').addEventListener('change', async (e) => {
  const file = e.target.files[0];
  if (!file) return;
  bundle = JSON.parse(await file.text());
  buildForm();
  $('generate').disabled = false;
  $('meta').textContent = 'bundle: ' + (bundle.meta?.name || '') + ' / params: ' + (bundle.params || []).length;
  status('bundle loaded');
});

function buildForm() {
  const form = $('params');
  form.innerHTML = '';
  for (const p of bundle.params || []) {
    const wrap = document.createElement('div');
    const label = document.createElement('label');
    label.textContent = p.name;
    const t = p.type || {};
    let input;
    if (t.kind === 'enum') {
      input = document.createElement('select');
      for (const opt of t.options || []) {
        const o = document.createElement('option');
        o.value = String(opt); o.textContent = String(opt);
        input.appendChild(o);
      }
      if (p.default !== null && p.default !== undefined) input.value = String(p.default);
    } else if (t.kind === 'bool') {
      input = document.createElement('input');
      input.type = 'checkbox';
      input.checked = !!p.default;
    } else if (t.kind === 'str') {
      if (t.multiline) { input = document.createElement('textarea'); input.rows = 4; }
      else { input = document.createElement('input'); input.type = 'text'; }
      if (p.default !== null && p.default !== undefined) input.value = String(p.default);
    } else if (t.kind === 'int' || t.kind === 'float' || t.kind === 'seed') {
      input = document.createElement('input');
      input.type = 'number';
      input.step = t.kind === 'float' ? 'any' : '1';
      if (p.default !== null && p.default !== undefined) input.value = String(p.default);
    } else {
      input = document.createElement('input');
      input.type = 'text';
    }
    input.id = 'param-' + p.name;
    input.dataset.kind = t.kind || '';
    wrap.appendChild(label);
    wrap.appendChild(input);
    if (t.kind === 'seed' && p.control === 'randomize') {
      const cbWrap = document.createElement('div');
      const cb = document.createElement('input');
      cb.type = 'checkbox'; cb.id = 'param-' + p.name + '-random'; cb.checked = true;
      const cbLabel = document.createElement('label');
      cbLabel.htmlFor = cb.id; cbLabel.style.display = 'inline'; cbLabel.textContent = ' randomize';
      cbWrap.appendChild(cb); cbWrap.appendChild(cbLabel);
      wrap.appendChild(cbWrap);
    }
    form.appendChild(wrap);
  }
}

function collectValues() {
  const values = {};
  for (const p of bundle.params || []) {
    const el = $('param-' + p.name);
    if (!el) continue;
    const kind = el.dataset.kind;
    if (kind === 'bool') { values[p.name] = el.checked; continue; }
    if (kind === 'int' || kind === 'seed') {
      const rnd = $('param-' + p.name + '-random');
      if (rnd && rnd.checked) { values[p.name] = Math.floor(Math.random() * 2 ** 48); continue; }
      if (el.value === '') continue;
      values[p.name] = parseInt(el.value, 10); continue;
    }
    if (kind === 'float') {
      if (el.value === '') continue;
      values[p.name] = parseFloat(el.value); continue;
    }
    values[p.name] = el.value;
  }
  return values;
}

async function generate() {
  const server = $('server').value.replace(/\/+$/, '');
  const btn = $('generate');
  btn.disabled = true;
  let ws = null;
  try {
    status('patching params...');
    const patchResp = await fetch('/api/patch', {
      method: 'POST',
      headers: {'Content-Type': 'application/json'},
      body: JSON.stringify({bundle, values: collectValues()}),
    });
    if (!patchResp.ok) throw new Error('patch failed: ' + (await patchResp.text()));
    const prompt = await patchResp.json();

    try {
      ws = new WebSocket(server.replace(/^http/, 'ws') + '/ws?clientId=cfl-app');
      ws.onmessage = (ev) => {
        try {
          const m = JSON.parse(ev.data);
          if (m.type === 'progress') status('running ' + m.data.value + '/' + m.data.max + ' (node ' + (m.data.node ?? '?') + ')');
          else if (m.type === 'executing' && m.data.node) status('executing node ' + m.data.node);
        } catch (e) {}
      };
    } catch (e) { /* history polling remains the source of truth */ }
    status('submitting...');
    const resp = await fetch(server + '/prompt', {
      method: 'POST',
      headers: {'Content-Type': 'application/json'},
      body: JSON.stringify({prompt, client_id: 'cfl-app'}),
    });
    if (!resp.ok) throw new Error('submit failed: ' + resp.status + ' ' + (await resp.text()));
    const {prompt_id} = await resp.json();
    status('queued: ' + prompt_id);

    let entry = null;
    while (!entry) {
      await new Promise(r => setTimeout(r, 1000));
      const h = await (await fetch(server + '/history/' + prompt_id)).json();
      if (h[prompt_id]) entry = h[prompt_id];
    }
    if (entry.status?.status_str !== 'success') throw new Error('execution failed: ' + JSON.stringify(entry.status));
    status('done');

    for (const nodeOut of Object.values(entry.outputs || {})) {
      for (const img of nodeOut.images || []) {
        const el = document.createElement('img');
        el.src = server + '/view?filename=' + encodeURIComponent(img.filename)
          + '&subfolder=' + encodeURIComponent(img.subfolder || '')
          + '&type=' + encodeURIComponent(img.type || 'output');
        $('gallery').prepend(el);
      }
    }
  } catch (e) {
    status('error: ' + e.message);
  } finally {
    if (ws) { try { ws.close(); } catch (e) {} }
    btn.disabled = false;
  }
}
$('generate').addEventListener('click', generate);
</script>
</body>
</html>
"##;
