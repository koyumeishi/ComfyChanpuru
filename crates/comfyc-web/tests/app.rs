//! `comfyc-web` の統合テスト: 起動して HTTP を叩く。
//!
//! - `/` は ComfyChanpuru Editor、` /generate` は recipe 生成ページ
//! - `/api/check` / `/api/compile` / `/api/format` は実コンパイラで検証する
//! - `/api/run` はモック ComfyUI (HTTP) に対してジョブ実行まで確認する
//!   (WebSocket ハンドシェイクには応答せず切断 → ポーリングへフォールバック)

use std::collections::HashSet;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

struct App {
    child: Child,
    port: u16,
    data_dir: std::path::PathBuf,
    /// `--user-dir` 相当を隔離するための一時ユーザー directory
    /// (`COMFYC_USER_DIR` で渡す)。data_dir 配下に作るので stop() で消える。
    user_dir: std::path::PathBuf,
}

/// テストごとに一意のデータディレクトリ (ストアファイル) を作る。
fn unique_data_dir() -> std::path::PathBuf {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    std::env::temp_dir().join(format!(
        "comfyc-web-test-{}-{seq}-{nanos}",
        std::process::id()
    ))
}

const EXAMPLE_SOURCE: &str = r#"use comfy.nodes as n;

pub graph classical_upscale() -> Image {
    let img = n.LoadImage(image = "cfl_test.png");
    let up = n.ImageScaleBy(image = img.image, upscale_method = "nearest-exact", scale_by = 2.0);
    n.SaveImage(images = up, filename_prefix = "comfyc_upscaled");
    up
}
"#;

impl App {
    fn spawn() -> App {
        Self::spawn_with_data_dir(&unique_data_dir())
    }

    fn spawn_with_data_dir(data_dir: &std::path::Path) -> App {
        Self::spawn_inner(data_dir, &[])
    }

    fn spawn_with_recipe_dir(data_dir: &std::path::Path, recipe_dir: &std::path::Path) -> App {
        Self::spawn_inner(
            data_dir,
            &[
                "--recipe-dir".to_owned(),
                recipe_dir.to_string_lossy().into_owned(),
            ],
        )
    }

    fn spawn_ext(
        data_dir: &std::path::Path,
        recipe_dir: &std::path::Path,
        comfy_server: &str,
        extra: &[&str],
    ) -> App {
        let mut args: Vec<String> = vec![
            "--recipe-dir".to_owned(),
            recipe_dir.to_string_lossy().into_owned(),
            "--comfy-server".to_owned(),
            comfy_server.to_owned(),
        ];
        args.extend(extra.iter().map(|s| s.to_string()));
        Self::spawn_inner(data_dir, &args)
    }

    fn spawn_inner(data_dir: &std::path::Path, extra_args: &[String]) -> App {
        let schema = format!(
            "{}/../../docs/fixtures/object_info.json",
            env!("CARGO_MANIFEST_DIR")
        );
        let mut args: Vec<String> = vec![
            "--port".to_owned(),
            "0".to_owned(),
            "--schema".to_owned(),
            schema,
            "--data-dir".to_owned(),
            data_dir.to_string_lossy().into_owned(),
        ];
        args.extend(extra_args.iter().cloned());
        // 実ユーザーの directory を汚さないよう COMFYC_USER_DIR を一時領域へ向ける。
        let user_dir = data_dir.join("user-dir");
        let mut child = Command::new(env!("CARGO_BIN_EXE_comfyc-web"))
            .args(&args)
            .env("COMFYC_USER_DIR", &user_dir)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn comfyc-web");
        let stdout = child.stdout.take().expect("stdout");
        let mut reader = BufReader::new(stdout);
        let mut line = String::new();
        reader.read_line(&mut line).expect("read listening line");
        // "comfyc-web listening on http://127.0.0.1:PORT"
        let port: u16 = line
            .rsplit(':')
            .next()
            .and_then(|p| p.trim().parse().ok())
            .unwrap_or_else(|| panic!("cannot parse port from: {line}"));
        App {
            child,
            port,
            data_dir: data_dir.to_path_buf(),
            user_dir,
        }
    }

    /// 終了してデータディレクトリも消す。
    fn stop(&mut self) {
        self.stop_keep();
        let _ = std::fs::remove_dir_all(&self.data_dir);
    }

    /// 終了するだけでデータは残す (再起動での永続化確認用)。
    fn stop_keep(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }

    fn request(&self, request: &str) -> String {
        let mut stream =
            TcpStream::connect(("127.0.0.1", self.port)).expect("connect to comfyc-web");
        stream.set_read_timeout(Some(Duration::from_secs(15))).ok();
        stream.write_all(request.as_bytes()).expect("write request");
        let mut resp = String::new();
        let _ = stream.read_to_string(&mut resp);
        resp
    }

    fn get(&self, path: &str) -> String {
        self.request(&format!(
            "GET {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n"
        ))
    }

    fn post_json(&self, path: &str, body: &str) -> String {
        let req = format!(
            "POST {path} HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            body
        );
        self.request(&req)
    }

    fn post_with_headers(&self, path: &str, body: &[u8], headers: &[(&str, &str)]) -> String {
        let mut req = format!(
            "POST {path} HTTP/1.1\r\nHost: localhost\r\nContent-Length: {}\r\nConnection: close\r\n",
            body.len()
        );
        for (k, v) in headers {
            req.push_str(&format!("{k}: {v}\r\n"));
        }
        req.push_str("\r\n");
        let mut stream =
            TcpStream::connect(("127.0.0.1", self.port)).expect("connect to comfyc-web");
        stream.set_read_timeout(Some(Duration::from_secs(30))).ok();
        stream.write_all(req.as_bytes()).expect("write request");
        stream.write_all(body).expect("write body");
        let mut resp = String::new();
        let _ = stream.read_to_string(&mut resp);
        resp
    }

    fn delete(&self, path: &str) -> String {
        self.request(&format!(
            "DELETE {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n"
        ))
    }
}

fn json_body(resp: &str) -> &str {
    resp.split("\r\n\r\n").nth(1).unwrap_or(resp)
}

/// ステータス行のコードだけを取り出す。レスポンス全体に `contains` すると
/// 本文の一時ディレクトリ名 (nanos タイムスタンプ) に `403` 等が偶然
/// 含まれて誤判定するため、ガードのテストはステータス行で検証する。
fn status_code(resp: &str) -> Option<u16> {
    resp.lines().next()?.split_whitespace().nth(1)?.parse().ok()
}

#[test]
fn app_editor_guard_rejects_bad_host_and_cross_origin() {
    let mut app = App::spawn();
    // DNS リバインディング相当: 非 loopback の Host は 403。
    let resp = app.request("GET / HTTP/1.1\r\nHost: evil.example\r\nConnection: close\r\n\r\n");
    assert_eq!(
        status_code(&resp),
        Some(403),
        "bad Host must be 403: {resp}"
    );
    // クロスオリジンの Origin を伴う POST は 403。
    let body = "{}";
    let resp = app.request(&format!(
        "POST /api/check HTTP/1.1\r\nHost: localhost\r\nOrigin: http://evil.example\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        body.len(),
        body
    ));
    assert_eq!(
        status_code(&resp),
        Some(403),
        "cross-origin POST must be 403: {resp}"
    );
    // 別ポートの Origin も拒否される (authority 完全一致)。
    let resp = app.request(&format!(
        "POST /api/check HTTP/1.1\r\nHost: localhost:{}\r\nOrigin: http://localhost:9999\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        app.port,
        body.len(),
        body
    ));
    assert_eq!(
        status_code(&resp),
        Some(403),
        "different-port Origin must be 403: {resp}"
    );
    // 同一オリジン (Host と同 authority) は従来どおり通る。
    let resp = app.post_json("/api/check", "{\"source\":\"\"}");
    assert_eq!(
        status_code(&resp),
        Some(200),
        "same-origin must pass guard: {resp}"
    );
    // application/json でない Content-Type の JSON POST は 400。
    let resp = app.post_with_headers(
        "/api/check",
        b"{\"source\":\"\"}",
        &[("Content-Type", "text/plain")],
    );
    assert_eq!(
        status_code(&resp),
        Some(400),
        "non-JSON Content-Type must be 400: {resp}"
    );
    app.stop();
}

#[test]
fn app_js_dollar_id_references_all_exist_in_html() {
    // JS から $('id') で参照する要素が HTML に存在することを検証する。
    // 要素削除時の取り残しは、editor からの handoff 等で
    // `Cannot set properties of null (setting 'textContent')` になる。
    fn check(js: &str, html: &str, label: &str) {
        let html_ids: HashSet<&str> = html
            .split("id=\"")
            .skip(1)
            .filter_map(|s| s.split_once('"').map(|(id, _)| id))
            .collect();
        let mut missing = Vec::new();
        for needle in ["$('", "$(\""] {
            let mut rest = js;
            while let Some(pos) = rest.find(needle) {
                let after = &rest[pos + needle.len()..];
                let quote = *needle.as_bytes().last().unwrap() as char;
                if let Some(end) = after.find(quote) {
                    let id = &after[..end];
                    let tail = &after[end + 1..];
                    // 動的 id (`$('param-' + name)`) は対象外。
                    if !tail.trim_start().starts_with('+')
                        && !id.is_empty()
                        && !html_ids.contains(id)
                        && !missing.contains(&id)
                    {
                        missing.push(id);
                    }
                    rest = tail;
                } else {
                    break;
                }
            }
        }
        assert!(
            missing.is_empty(),
            "{label}: missing element ids {missing:?}"
        );
    }
    let mut app = App::spawn();
    let generate = app.get("/generate");
    let editor = app.get("/");
    assert_eq!(status_code(&generate), Some(200));
    assert_eq!(status_code(&editor), Some(200));
    check(&generate, &generate, "generate");
    check(&editor, &editor, "editor");
    app.stop();
}

#[test]
fn app_serves_editor_generate_and_patch_endpoint() {
    let mut app = App::spawn();

    // `/` はエディタ
    let editor = app.get("/");
    assert_eq!(status_code(&editor), Some(200), "editor response: {editor}");
    assert!(
        editor.contains("id=\"source\""),
        "editor must contain source textarea: {editor}"
    );
    assert!(
        editor.contains("/api/run"),
        "editor must post runs to /api/run"
    );
    // 主ボタン (Build & Open in Generate) が handoff API を叩く
    assert!(
        editor.contains("id=\"compileBtn\""),
        "editor must have the primary Build & Open button: {editor}"
    );
    // Build & Open in Generate / Run は常に最新ソースを自動コンパイルしてから
    // 送る/実行する (編集済みの古い recipe を送らない)。
    for needle in [
        "await compile(false)",
        "sendToGenerate",
        "const { ok, data: handoff } = await postJson('/api/generate/handoff'",
    ] {
        assert!(
            editor.contains(needle),
            "editor must auto-compile before run/send ({needle}): {editor}"
        );
    }
    assert!(
        editor.contains("/api/generate/handoff"),
        "editor must hand recipes off to /generate: {editor}"
    );
    // issue #19: Build / Build & Open は成果物の所有者バッファを記録し、
    // 別バッファでは再利用しない (最後にビルドした recipe を開かせない)。
    for needle in ["outputsTabId", "outputsTabId === activeTabId"] {
        assert!(
            editor.contains(needle),
            "editor must track which buffer produced the artifacts ({needle}): {editor}"
        );
    }
    // Output の Copy は成功/失敗をボタンに表示する (無言で終わらない)
    for needle in ["id=\"copyOutBtn\"", "flashCopyButton", "Copied ✓"] {
        assert!(
            editor.contains(needle),
            "editor copy must give feedback ({needle}): {editor}"
        );
    }
    // ハイライト overlay + hover (型/定義情報) + Ctrl+click ジャンプ
    for needle in [
        "id=\"hlCode\"",
        "id=\"hoverPopup\"",
        "tokenizeChanpuru",
        "pointToUtf16Index",
        "jumpToDefinitionAtUtf16",
        "/api/hover",
        "/api/definition",
        // vim モード (部分集合) と transform によるハイライト同期
        "id=\"vimToggle\"",
        "id=\"vimMode\"",
        "setVimEnabled",
        "syncHlTransform",
    ] {
        assert!(
            editor.contains(needle),
            "editor must contain {needle}: {editor}"
        );
    }
    // ライブラリ詳細 (hint) は閉じられること
    for needle in [
        "id=\"libDetailClose\"",
        "id=\"libDetailShow\"",
        "setLibDetailOpen",
    ] {
        assert!(
            editor.contains(needle),
            "editor node detail must be closable ({needle}): {editor}"
        );
    }
    // widget 一覧セクションは不要になったため削除 (ユーザー要望)。
    for absent in [
        "id=\"widgetHints\"",
        "id=\"widgetHintList\"",
        "function renderWidgetHints",
        "id=\"graphParamHints\"",
        "id=\"graphParamHintList\"",
        "function renderGraphParamHints",
    ] {
        assert!(
            !editor.contains(absent),
            "obsolete editor hint section must be removed ({absent})"
        );
    }
    // ノード詳細には widget の型・既定値・選択肢が残る。
    assert!(
        editor.contains("if (inp.kind === 'widget')"),
        "node details must still describe widget inputs"
    );
    // Editor Mode レイアウト (09-editor-mode-ui.md): DSL 中央・主導線は
    // Build & Open in Generate・Run は Secondary・Bottom Panel・Backend は
    // Settings。接続死活は定期ポーリングで Status Bar に反映する。
    for needle in [
        "Build &amp; Open in Generate",
        "id=\"bottomPanel\"",
        "data-panel=\"problems\"",
        "data-panel=\"console\"",
        "data-panel=\"artifacts\"",
        "data-panel=\"results\"",
        "id=\"settingsModal\"",
        "id=\"settingsBtn\"",
        "API Reference",
        "Copy Workflow",
        "copyWorkflowBtn",
        "#171A21",
        "setBottomPanelOpen",
        "pollBackend",
        "/api/backend",
        "id=\"vimCursor\"",
        "updateVimCursor",
        "id=\"buildBtn\"",
        "buildOnly",
        "id=\"tabList\"",
        "id=\"newTabBtn\"",
        "comfyc-editor-tabs-v1",
        "openTab",
        "makeUntitledTab",    // 最後のタブを閉じたときに作る空バッファのタブ
        "middleClosedTabIds", // ミドルクリック閉じ (mousedown button===1)
        "ComfyUI Connected",
        "id=\"openComfyBtn\"",
    ] {
        assert!(
            editor.contains(needle),
            "editor (IDE layout) must contain {needle}: {editor}"
        );
    }
    // 旧構成の残存禁止: 右側 Output 常設パネル、Node Library という位置づけ、
    // Recipe Preview Inspector、Preview in Generate、Debug 前面の命名。
    for absent in [
        "id=\"sidePane\"",
        ">Node Library<",
        "id=\"inspector\"",
        "id=\"sendGenBtn\"",
        "id=\"activityGenerate\"",
        "renderRecipePreview",
        "Preview in Generate",
        "Debug Run",
        "Backend Connected",
        "Backend Unavailable",
        "data-art=\"recipe\"",
        "data-out=\"recipe\"",
        "recipe.json",
    ] {
        assert!(
            !editor.contains(absent),
            "editor must not contain legacy {absent}: {editor}"
        );
    }

    // `/generate` は .chanpuru recipe + preset + 履歴ギャラリー
    let generate = app.get("/generate");
    assert_eq!(
        status_code(&generate),
        Some(200),
        "generate response: {generate}"
    );
    for needle in [
        "compileSourceDescriptor", // handoff / preset source の descriptor 取得
        "recipeSidebar",           // 左サイドバー (折りたたみ式)
        "sidebarToggle",           // サイドバー開閉ボタン
        "topbarLeft", // 上部一行: ボタン+タイトル+Editorリンク (ComfyUI URL は同行右端)
        "savedList",  // 保存済みライブラリ一覧 (サイドバー内)
        "flashCopyButton", // コピー成否のボタン表示
        "paramChooser", // 画像投入先の選択ダイアログ
        "chooseFileParam", // 複数候補時の投入先選択
        "recipeTree", // Recipe ツリー (階層表示)
        "renderRecipeTree", // ツリー描画
        "id=\"recipeTree\"", // Generate page recipe picker
        "id=\"params\"", // descriptor-driven input form
        "id=\"chanpuruSource\"", // inline .chanpuru source editor
        "id=\"sourceFileInput\"", // direct .chanpuru file loading
        "loadChanpuruSource", // compile inline source into a descriptor
        "seedModeFor", // per-seed random/fixed/increment control
        "seedModeRandom",
        "seedModeFixed",
        "seedModeIncrement",
        "writeBackSeedValues",
        "if (seedModeFor(p.name, p) === 'random')",
        "nextSeedValue(values[p.name])",
        "req.syncSeedWidget = true",
        "recipeExamples", // 生成例ストリップ
        "/api/generate/recipes",
        "saveRecipeBtn",            // ライブラリへ保存
        "historySearch",            // 履歴の絞り込み
        "id=\"historyCompactBtn\"", // issue #8: 出力だけにフォーカスする compact mode
        "function setHistoryCompact",
        "function representativeImageIndex",
        "function primaryOutputNode",
        "comfyc-generate-history-compact",
        "lightbox", // 画像拡大表示
        "/api/generate/presets",
        "/api/generate/history",
        "/api/generate/input-files",
        "populateFileSelects",
        "isFileParam",
        // issue #18: buildForm の型ローカル変数は ty (翻訳関数 t() を隠蔽しない)
        "const ty = paramTypeOf(p)",
        // slider / 範囲 / 色pick / 画像upload・chain / batch queue / presets
        "batchMode",
        "batchRun",
        "batchStop",
        "sweepParamNum",
        "sweepParamEnum",
        "sweepParamList",
        "sliderFor",
        "colorInput",
        "colorPickerFor",
        "colorPopWheel", // 円環+三角ピッカー面の CSS (plugin が利用する)
        // 色ピッカーは同梱 plugin へ移行済み (10 §11): 本体は委譲のみ持ち、
        // 面切替などの実体は widgets/color-picker.js 側にある
        "hostOpenColorPicker",
        "mountWidgetPlugin",
        "color-picker",
        "makeHostApi", // ホスト API bridge (ctx.api、10 §10)
        // descriptor の widget 明示 (08-generate-widgets.md): color chart /
        // list bool checkbox / bool-enum の on/off ラベル
        "element_widget",
        "listColorSwatch",
        "colorListFor",
        "uploadImageFileToParam",
        "/api/generate/upload-image",
        "/api/generate/use-as-input", // file param の「Use latest output」は残す
        "/api/generate/combo-options",
        "presetSelect",
        // sidebar の recipe 一覧 / 履歴オーバーレイ / Last output / 複数画像入力 /
        // history -> 詳細ビュー: 各 input の一覧 + 個別コピー (単一 prompt 前提の Copy prompt は無し)
        "id=\"recipeSidebar\"",
        "class=\"sbGroup\"",
        "genMain",
        "id=\"historyToggle\"",
        "id=\"historyPane\"",
        "histOverlay",
        "id=\"historyDetail\"",
        "id=\"histDetailClose\"",
        "id=\"histDetailInputs\"",
        "id=\"histDetailActions\"",
        "id=\"histDetailPrompt\"",
        "openHistoryDetail",
        "renderHistoryDetail",
        "closeHistoryDetail",
        "copyInputValue",
        "formatInputValue",
        "histInputTable",
        "Save as preset",
        "Copy all values (JSON)",
        "id=\"lastOutput\"",
        "renderLastOutput",
        "isFileListParam",
        "listFileSelect",
        "uploadImageFileToList",
        "syncListFileRow",
        "refreshAllFileCandidates",
        "mediaKindOfParam",
        "mediaKindOfFilename",
        // 独立スクロール pane (左 input / 右 output) + sticky な Generate ヘッダ
        "paramHead",
        "colMain",
        // batch 処理の説明 (モード別ヘルプ + 固定の解説文)
        "id=\"batchModeHelp\"",
        "updateBatchModeHelp",
        "BATCH_MODE_HELP",
        // bool トグルの sweep (issue #40: 毎回 compile なので variants 区別は廃止)
        "sweepParamBool",
        "batchSweepBoolRow",
        "sweepBool",
        "compile-per-run",
        "/api/generate/run",
        "compileAndWait",
        // sidebar に recipe 名と整理されたセクションを表示 (上部バナーは廃止: #36)
        "id=\"recipeSummaryName\"",
        "class=\"sbGroup\"",
        // 入力/出力ペインの境界ドラッグ (localStorage に幅を保存)
        "id=\"splitHandle\"",
        "initSplitHandle",
        "comfyc-generate-split",
        "applySplit",
        // dice は seed 専用 (数値 param には付けない)
        "dice (random) は seed 専用",
        // ユーザー定義ウィジェット (10-custom-widgets.md): plugin registry と
        // sidecar 配信、textarea / radio / tags コントロール
        "ComfycWidgets",
        "ensureCustomWidgetScript",
        "mountCustomWidget",
        "validateCustomWidgetValue",
        "buildRadioGroup",
        "buildTagsEditor",
        "/api/generate/widgets/",
    ] {
        assert!(
            generate.contains(needle),
            "generate page must contain {needle}: {generate}"
        );
    }
    // prompt は単一の入力とは限らない: 履歴カードの単一 prompt 決め打ちは廃止し、
    // 詳細ビューで各 input ごとにコピーする形にする。
    for absent in [
        "promptTextOf",
        "renderInputsPanel",
        "'Copy prompt'",
        ">Copy prompt<",
        // issue #13: サムネイルクリックで拡大できるため Expand ボタンは不要、
        // 投入先が分かりにくい Use as input / seed が変わらない Re-run も廃止。
        "'Expand'",
        "'Use as input'",
        "'Re-run'",
        "id=\"lbUseInput\"",
        "useAsInputForEntry",
        "function rerunEntry",
        // issue #40: recipe.json / patch 経路は廃止
        "/api/patch",
        "patchPromptForRecipe",
        "restoreHistoryRecipe",
        ".recipe.json",
    ] {
        assert!(
            !generate.contains(absent),
            "generate page must not contain {absent} (single-prompt copy assumption)"
        );
    }

    // `/api/schema` はフィクスチャで起動済み
    let schema = app.get("/api/schema");
    assert!(schema.contains("\"loaded\":true"), "schema info: {schema}");

    // `/api/backend` 死活確認: server 未指定・到達不能でも 200 + connected:false
    let resp = app.get("/api/backend");
    assert_eq!(status_code(&resp), Some(200), "backend (no server): {resp}");
    assert!(
        json_body(&resp).contains("\"connected\":false"),
        "backend without server must be disconnected: {resp}"
    );
    let resp = app.get("/api/backend?server=http%3A%2F%2F127.0.0.1%3A59999");
    assert_eq!(
        status_code(&resp),
        Some(200),
        "backend (unreachable): {resp}"
    );
    assert!(
        json_body(&resp).contains("\"connected\":false"),
        "unreachable backend must be disconnected: {resp}"
    );

    // issue #40: `/api/patch` は廃止 (常に値つき再 compile)。
    let resp = app.post_json("/api/patch", r#"{"recipe":{},"values":{}}"#);
    assert_eq!(
        status_code(&resp),
        Some(404),
        "patch endpoint must be gone: {resp}"
    );

    app.stop();
}

#[test]
fn app_editor_run_enqueues_while_running_fifo() {
    let mut app = App::spawn();
    let editor = app.get("/");
    assert_eq!(status_code(&editor), Some(200), "editor response: {editor}");

    // issue #9: Run 継続中に同じボタン / Ctrl+Enter を押すと enqueue され、
    // 実行中の処理が終わったら FIFO で次の実行が走る。
    for needle in [
        "const runQueue = []",          // FIFO キュー
        "function captureRunRequest()", // enqueue 時にソース等をスナップショット
        "if (running) {",               // 実行中は enqueue へ回す
        "runQueue.push(req)",
        "function runNext(req)",
        "runQueue.shift()", // FIFO で取り出して順番に実行
        "await runOne(req)",
        "function updateRunButton()", // 待ち件数を表示 (disabled にしない)
        "runEnqueueCount",
        "runQueued",
        "compile(false, req.source)", // enqueue 時点のソースをコンパイル
        "source: req.source, server, timeoutSecs: 600",
    ] {
        assert!(
            editor.contains(needle),
            "editor must enqueue runs while running ({needle}): {editor}"
        );
    }
    // 実行中にボタンを disabled にする旧挙動が残っていると enqueue できない。
    assert!(
        !editor.contains("$('runBtn').disabled = true"),
        "run button must stay clickable so it can enqueue: {editor}"
    );
    app.stop();
}

#[test]
fn app_generate_enqueues_while_running_fifo() {
    let mut app = App::spawn();
    let generate = app.get("/generate");
    assert_eq!(
        status_code(&generate),
        Some(200),
        "generate response: {generate}"
    );

    // issue #22: Editor だけでなく Generate も、実行中の ▶ Generate / Ctrl+Enter で
    // FIFO に積める。積んだ時点の入力値と recipe をスナップショットする。
    for needle in [
        "const genQueue = []",
        "function captureGenRequest()",
        "values: collectValues()",
        "target: activeTarget()",
        "genQueue.push(req)",
        "function generateNext(req)",
        "genQueue.shift()",
        "await runOne({}, null, null, req)",
        "function updateGenerateButton()",
        "function renderGenQueue()",
        "function cancelQueuedGen(id)",
        "cancel.addEventListener('click', () => cancelQueuedGen(req.id))",
        "id=\"genQueuePanel\"",
        "id=\"genQueueList\"",
        "id=\"genQueueCount\"",
        "genEnqueueCount",
        "genQueued",
        "genQueueCancel",
        "top.disabled = !recipe || batchRunning", // 実行中でもクリックして enqueue できる
        "$('topGenerateBtn').addEventListener('click', generate);",
        "&& e.key === 'Enter' && !batchRunning", // 実行中でも Ctrl+Enter で enqueue できる
    ] {
        assert!(
            generate.contains(needle),
            "generate must enqueue while running ({needle}): {generate}"
        );
    }
    app.stop();
}

#[test]
fn app_generate_status_scrollable_and_header_stable() {
    let mut app = App::spawn();
    let generate = app.get("/generate");
    assert_eq!(status_code(&generate), Some(200));

    // 大きな常時 status ボックスを廃し、下部 diagnostics bar に折りたたみ式ログを置く。
    for needle in [
        "id=\"genDiagBar\"",
        "id=\"genDiagToggle\"",
        "id=\"genDiagPeek\"",
        "id=\"genDiagLog\"",
        "function setGenDiagOpen(open)",
        "function renderGenDiagLog()",
        "function initGenDiag()",
        "height: var(--diag-log-height, 180px); min-height: 60px; max-height: 70vh;",
        "overflow-wrap: anywhere; word-break: break-word;",
        "if (isError) setGenDiagOpen(true);",
    ] {
        assert!(
            generate.contains(needle),
            "generate diagnostics bar must be present ({needle})"
        );
    }
    for absent in [
        "id=\"status\"",
        "#status.statusError",
        "recipe received from the editor — Save to library to keep it",
    ] {
        assert!(
            !generate.contains(absent),
            "obsolete large status area must be removed ({absent})"
        );
    }
    // issue #27: enqueue / progress / status の変化で下の input widget が上下しない。
    for needle in [
        "wrap.classList.toggle('active', !!show)",
        "#progressWrap.active { visibility: visible; }",
        "#progressPct:empty { visibility: hidden; }",
        ".paramHead #resetParamsBtn { min-width: 0; flex: none; padding: .25rem .6rem; font-size: .78rem; }",
        "position: absolute; top: calc(100% + .45rem); right: 0; z-index: 60",
        // キューは既定で閉じ、トグル押下時だけ展開して先頭 widget を隠さない
        "id=\"genQueueToggle\"",
        "queuePanelOpen = !queuePanelOpen && genQueueVisibleCount() > 0",
        "panel.classList.toggle('hidden', !queuePanelOpen || genQueueVisibleCount() === 0)",
    ] {
        assert!(
            generate.contains(needle),
            "generate header must not shift on enqueue ({needle})"
        );
    }
    // issue #34: 広い画面でも左右端までレイアウトを使い切る
    for needle in [
        "max-width: none; padding: 0 .8rem 2rem",
        "grid-template-columns: minmax(370px, 1fr) 10px minmax(330px, 1fr)",
    ] {
        assert!(
            generate.contains(needle),
            "generate layout must use full browser width ({needle})"
        );
    }
    // issue #40: 履歴復元は target + values の再 compile で行う
    for needle in [
        "async function loadEntryTarget(entry)",
        "async function reuseEntryInputs(entry)",
        "async function saveHistoryAsPreset(entry)",
        "compileSourceDescriptor",
    ] {
        assert!(
            generate.contains(needle),
            "generate must recompile history target + values ({needle})"
        );
    }
    app.stop();
}

#[test]
fn app_generate_commentable_textarea_widget() {
    // issue #32: @ui(commentable_textarea) — text editor の breakpoint のように
    // gutter (行番号) をクリックして行ごとに on/off を切替える textarea。
    // inactive 行は run の値から除去され、複数行文字列も入力できる。
    let mut app = App::spawn();
    let generate = app.get("/generate");
    assert_eq!(status_code(&generate), Some(200));
    for needle in [
        "function buildCommentableTextarea(p, hiddenEl)",
        "buildCommentableTextarea(p, input)",
        "ty.widget === 'commentable_textarea'",
        "input.type = 'hidden';",
        "ta.wrap = 'off';",
        "row.dataset.commentLine = String(idx);",
        "gutter.addEventListener('click', (e) => {",
        "active[idx] = !active[idx];",
        "hiddenEl.value = lines.filter((_, idx) => active[idx]).join('\\n');",
        "mark.className = 'commentLineMark inactive'",
        "const layoutLines = () => {",
        "const autoSize = () => {",
        "ta.wrap = wrap ? 'soft' : 'off';",
        "commentWrapLabel",
        ".commentEditorRow { display: flex;",
        ".commentGutter { position: relative; flex: none;",
        ".commentGutterDot { visibility: hidden;",
        ".commentGutterLine.inactive .commentGutterDot { visibility: visible; }",
        ".commentGutterLine.inactive .commentGutterNum { text-decoration: line-through; }",
        ".commentLineMark.inactive { position: absolute;",
        ".commentEditor.wrapOn { white-space: pre-wrap;",
        "hint.textContent = t('commentLineHint');",
        "host._syncCommentable",
    ] {
        assert!(
            generate.contains(needle),
            "generate commentable textarea widget must be present ({needle})"
        );
    }
    app.stop();
}

#[test]
fn app_compile_emits_commentable_textarea_widget_kind() {
    // issue #32: recipe descriptor は widget: "commentable_textarea" を通す。
    let mut app = App::spawn();
    let src = r#"use comfy.nodes as n;
pub graph g(@ui(commentable_textarea) prompt: str = "a\nb") -> Image {
    let img = n.LoadImage(image = "cfl_test.png");
    n.SaveImage(images = img.image, filename_prefix = "c");
    img.image
}
"#;
    let resp = app.post_json(
        "/api/compile",
        &serde_json::json!({"source": src, "descriptor": true}).to_string(),
    );
    assert_eq!(status_code(&resp), Some(200), "compile: {resp}");
    let body: serde_json::Value = serde_json::from_str(json_body(&resp)).expect("compile json");
    let params = body["descriptor"]["params"].as_array().expect("params");
    let prompt = params
        .iter()
        .find(|p| p["name"] == "prompt")
        .expect("prompt param");
    assert_eq!(
        prompt["type"]["widget"], "commentable_textarea",
        "descriptor widget kind: {prompt}"
    );
    assert_eq!(prompt["type"]["multiline"], true, "multiline: {prompt}");
    assert_eq!(prompt["type"]["kind"], "str", "kind: {prompt}");
    app.stop();
}

#[test]
fn app_compile_emits_ui_step_hint_and_generate_uses_it() {
    // issue #38: `@ui(step = ...)` が recipe descriptor に出て generate が使う。
    let mut app = App::spawn();
    let src = r#"use comfy.nodes as n;
pub graph g(@ui(slider, step = 8, range = 1..=100) count: int = 20) -> Image {
    let img = n.LoadImage(image = "cfl_test.png");
    n.SaveImage(images = img.image, filename_prefix = "c");
    img.image
}
"#;
    let resp = app.post_json(
        "/api/compile",
        &serde_json::json!({"source": src, "descriptor": true}).to_string(),
    );
    assert_eq!(status_code(&resp), Some(200), "compile: {resp}");
    let body: serde_json::Value = serde_json::from_str(json_body(&resp)).expect("compile json");
    let params = body["descriptor"]["params"].as_array().expect("params");
    let count = params
        .iter()
        .find(|p| p["name"] == "count")
        .expect("count param");
    assert_eq!(count["type"]["step"], 8.0, "descriptor step: {count}");
    assert_eq!(count["type"]["min"], 1);
    assert_eq!(count["type"]["max"], 100);
    let generate = app.get("/generate");
    let js = generate.contains("input.step = (typeof ty.step === 'number' && ty.step > 0)");
    assert!(js, "generate must prefer descriptor step for number inputs");
    app.stop();
}

#[test]
fn app_compile_subgraph_graph_emits_workflow_definitions() {
    // issue #33: `@subgraph` 宣言 (Run 完結形でない graph) も workflow として
    // ビルドでき、UI 形式の subgraph 定義 (definitions.subgraphs) になる。
    let mut app = App::spawn();
    let src = r#"use comfy.nodes as n;
@subgraph
pub graph g() -> Image {
    let img = n.LoadImage(image = "cfl_test.png");
    img.image
}
"#;
    let resp = app.post_json(
        "/api/compile",
        &serde_json::json!({"source": src, "workflow": true}).to_string(),
    );
    assert_eq!(status_code(&resp), Some(200), "compile: {resp}");
    let body: serde_json::Value = serde_json::from_str(json_body(&resp)).expect("compile json");
    let wf = &body["workflow"];
    let sg = &wf["definitions"]["subgraphs"][0];
    assert_eq!(sg["name"], "g", "workflow: {wf}");
    assert_eq!(sg["outputs"][0]["type"], "IMAGE");
    assert_eq!(wf["nodes"][0]["type"], sg["id"]);
    app.stop();
}

#[test]
fn app_generate_view_modes_and_docked_history() {
    let mut app = App::spawn();
    let generate = app.get("/generate");
    assert_eq!(status_code(&generate), Some(200));
    // 共通ヘッダ (brand / mode badge / mode link / settings gear) +
    // output の展開・格納・最大化 + diagnostics bar サイズ変更
    for needle in [
        "id=\"topGenerateBtn\"",
        // issue #55: output は単一ボタンで dock → max → collapsed をサイクルし、
        // history toggle は Last output 側だけ (固定サイズのアイコン)。
        "id=\"outputCycleBtn\"",
        "const OUT_STATE_ORDER = ['dock', 'max', 'collapsed']",
        "function setOutState(state)",
        "#outputCycleBtn { width: 2rem; height: 2rem; flex: none; padding: 0; }",
        "#historyToggle { width: 2rem; height: 2rem; flex: none; padding: 0;",
        "body.outCollapsed .genMain { grid-template-columns: 1fr !important; }",
        "body.outMax .genMain { grid-template-columns: 1fr !important; }",
        "id=\"genDiagResize\"",
        "function initGenDiagResize()",
        ".genDiagResize { height: 5px; cursor: ns-resize;",
        "class=\"brandName\"",
        "class=\"modeBadge\"",
        "id=\"navEditor\"",
        "id=\"genSettingsBtn\"",
        ".histOverlay { flex: none; height: var(--hist-height, 45vh); min-height: 120px; max-height: 95vh;",
        "class=\"sbGroup\"",
        "id=\"recipeSummaryName\"",
        // Parameters 見出しは sticky でなく widget と一緒にスクロール
        ".paramHead { position: relative; display: flex; justify-content: space-between;",
    ] {
        assert!(
            generate.contains(needle),
            "generate UI improvement must be present ({needle})"
        );
    }
    for removed in [
        "id=\"recipePanel\"",
        "id=\"recipeBanner\"",
        "id=\"bannerSource\"",
        "initRecipePanel",
        // issue #55 で廃止した二重ボタンと重複 history toggle
        "id=\"topHistoryToggle\"",
        "id=\"outputExpandBtn\"",
        "id=\"outputMaxBtn\"",
        "id=\"historyClose\"",
        "id=\"viewModeSelect\"",
        "function setViewMode(mode)",
        "position: sticky; top: 0; z-index: 5; background: var(--panel); display: flex; justify-content: space-between",
    ] {
        assert!(
            !generate.contains(removed),
            "obsolete banner bar must be removed ({removed})"
        );
    }
    // Generate ボタンは top bar のみ (Parameters 内の重複ボタンは削除)。
    assert!(generate.contains("id=\"topGenerateBtn\""));
    assert!(!generate.contains("id=\"generate\""));
    // 削除した要素を参照する $+('...') が残っていないこと
    // (editor からの handoff で null.textContent エラーになる回帰防止)。
    let page = generate;
    assert!(!page.contains("$('meta')"));
    assert!(!page.contains("setRecipePanelOpen"));
    assert!(!page.contains("id=\"recipeBanner\""));
    app.stop();
}

#[test]
fn app_commentable_textarea_and_queue_detail_issues_54_57() {
    let mut app = App::spawn();
    let generate = app.get("/generate");
    assert_eq!(status_code(&generate), Some(200), "generate: {generate}");
    // issue #54: 自動高さは最大 10 行、非表示中の 0 サイズを記録せず、
    // line toggle は scroll / 選択を保持して focus し直す。
    for needle in [
        "const COMMENT_MAX_AUTO_ROWS = 10;",
        "const maxH = COMMENT_MAX_AUTO_ROWS * lh + padY;",
        "if (!w || !h) return;",
        "host._refreshCommentable = () => {",
        "function refreshCommentableTextareas()",
        "ta.focus({ preventScroll: true })",
        "ta.scrollTop = scrollTop;",
        // issue #57: queue panel は paramHead を基準に絶対配置され、
        // 行ラベルから入力値スナップショットの詳細が開く。
        ".paramHead { position: relative;",
        "function openGenQueueDetail(id)",
        "label.addEventListener('click', () => openGenQueueDetail(req.id))",
        "id=\"genQueueDetail\"",
        "id=\"genQueueDetailCancel\"",
    ] {
        assert!(
            generate.contains(needle),
            "generate must handle issues #54/#57 ({needle})"
        );
    }
    // Editor 側の実行待ちもラベルから詳細 (ソース) が開く。
    let editor = app.get("/");
    assert_eq!(status_code(&editor), Some(200), "editor: {editor}");
    for needle in [
        "function openRunQueueDetail(id)",
        "id=\"runQueueDetail\"",
        "label.addEventListener('click', () => openRunQueueDetail(req.id))",
    ] {
        assert!(editor.contains(needle), "editor queue detail ({needle})");
    }
    app.stop();
}

#[test]
fn app_fully_qualified_comfy_nodes_check() {
    let mut app = App::spawn();
    let src = r#"use comfy.nodes as n;
pub graph g() -> Image {
    let img = comfy.nodes.LoadImage(image = "cfl_test.png");
    let blurred = comfy.nodes.ImageBlur(image = img.image, blur_radius = 2);
    comfy.nodes.SaveImage(images = blurred);
    let via_alias = n.LoadImage(image = "cfl_test.png");
    via_alias.image
}
"#;
    let resp = app.post_json("/api/check", &format!("{{\"source\":{:?}}}", src));
    assert_eq!(status_code(&resp), Some(200));
    let body = json_body(&resp);
    assert!(
        !body.contains("\"severity\":\"error\""),
        "fully qualified comfy.nodes calls must pass check: {body}"
    );
    let editor = app.get("/");
    assert!(
        editor.contains("const aliases = new Set(['nodes'])"),
        "editor highlighter must recognize comfy.nodes without a use alias"
    );
    app.stop();
}

#[test]
fn app_editor_run_session_history() {
    let mut app = App::spawn();
    let editor = app.get("/");
    assert_eq!(status_code(&editor), Some(200));

    // issue #23: Editor Run の過去の output を session 中だけ参照できる。
    for needle in [
        "id=\"runHistorySection\"",
        "id=\"runHistoryList\"",
        "id=\"runHistorySelected\"",
        "id=\"runHistoryClearBtn\"",
        "const runHistory = [];",
        "const RUN_HISTORY_MAX = 50;",
        "function renderRunHistory()",
        "function selectRunHistory(id)",
        "function renderResultGallery(entry)",
        "runHistory.unshift(entry)",
        "btn.addEventListener('click', () => selectRunHistory(entry.id))",
        "runHistory.length = 0;",
        "runHistoryTitle: 'Run history (this session)'",
    ] {
        assert!(
            editor.contains(needle),
            "editor must keep session-only run history ({needle})"
        );
    }
    // issue #30: 結果の詳細 (拡大) ビューア
    for needle in [
        "id=\"resultLightbox\"",
        "id=\"resultLightboxImg\"",
        "id=\"resultLbPrev\"",
        "id=\"resultLbNext\"",
        "id=\"resultLbDownload\"",
        "id=\"resultLbClose\"",
        "function openResultLightbox(idx)",
        "function showResultLightbox(idx)",
        "el.addEventListener('click', () => openResultLightbox(lbIdx))",
        "#resultLightboxImg.zoomed",
    ] {
        assert!(
            editor.contains(needle),
            "editor result enlargement must be present ({needle})"
        );
    }
    // node description 折りたたみ + issue #15: primitive / @ui / custom widget リファレンス
    for needle in [
        "sum.textContent = t('nodeDescription')",
        "data-libmode=\"widgets\"",
        "libModeWidgets: 'Widgets'",
        "const WIDGET_REFERENCE = [",
        "function renderWidgetReference(query)",
        "function selectWidgetRef(name)",
        "@ui(commentable_textarea)",
        "@ui(custom, plugin = \"<id>\", ...)",
        "widgetRefIntro: 'Primitive / @ui / const / custom widget reference for graph parameters'",
        "HL_KEYWORDS = new Set(['pub', 'use', 'as', 'graph', 'fn', 'let', 'const', 'mut',",
    ] {
        assert!(
            editor.contains(needle),
            "editor sidebar hints must be present ({needle})"
        );
    }
    app.stop();
}

#[test]
fn app_settings_modal_layout() {
    let mut app = App::spawn();
    let editor = app.get("/");
    let generate = app.get("/generate");
    assert_eq!(status_code(&editor), Some(200));
    assert_eq!(status_code(&generate), Some(200));

    // issue #14: 設定モーダルのラベル幅を揃え、textarea もダークテーマで表示する。
    for needle in [
        "input[type=text], textarea, select {",
        ".settingsRow > label:first-child:not(.filelab)",
        ".settingsRow > .dirPath",
        ".settingsHead {\n    position: sticky;",
        ".settingsFoot {\n    position: sticky;",
    ] {
        assert!(
            editor.contains(needle),
            "editor settings modal must be aligned ({needle})"
        );
    }
    for needle in [
        ".genSettingsRow > label:first-child",
        ".genDirPath { word-break: break-all; font-size: .76rem; font-family: var(--font-mono);",
        ".genSettingsHead { position: sticky;",
        ".genSettingsFoot { position: sticky;",
        "@media (max-width: 560px)",
    ] {
        assert!(
            generate.contains(needle),
            "generate settings modal must be aligned ({needle})"
        );
    }
    app.stop();
}

#[test]
fn app_duration_display_and_last_output_enlargement() {
    let mut app = App::spawn();
    let generate = app.get("/generate");
    let editor = app.get("/");
    assert_eq!(status_code(&generate), Some(200));
    assert_eq!(status_code(&editor), Some(200));

    // issue #10: 処理時間を editor / generate の両方で表示する。
    for needle in [
        "const fmtDuration =",
        "fmtDuration(job.durationMs)",
        "fmtDuration(entry.durationMs)",
        "'done in ' + fmtDuration(job.durationMs)",
    ] {
        assert!(
            generate.contains(needle),
            "generate must display processing time ({needle})"
        );
    }
    assert!(
        editor.contains("function fmtDuration(ms)")
            && editor.contains("fmtDuration(job.durationMs)"),
        "editor must display processing time (issue #10)"
    );

    // issue #16: Last output の代表画像をペインいっぱいに大きく表示する。
    for needle in [
        "const repIdx = representativeImageIndex(entry)",
        "thumbs.appendChild(outputThumbElement(imgs[repIdx]",
        ".lastThumbs img, .lastThumbs video",
        "max-height: min(70vh, 760px)",
        "object-fit: contain",
        "lastMoreLabel",
    ] {
        assert!(
            generate.contains(needle),
            "generate last output must show the representative output large ({needle})"
        );
    }
    // issue #8: compact mode で「他の出力 → Details」の導線を隠さない。
    assert!(
        !generate.contains(".histCompact .histMore { display: none; }"),
        "compact mode must not hide the more-outputs hint"
    );
    assert!(
        generate.contains("representativeImageIndex(entry)")
            && generate.contains("imageIndex: repIdx"),
        "compact mode representative output must be used for save/download actions"
    );
    app.stop();
}

#[test]
fn app_editor_queued_run_can_be_cancelled_individually() {
    let mut app = App::spawn();
    let editor = app.get("/");
    assert_eq!(status_code(&editor), Some(200), "editor response: {editor}");

    // 実行待ちは一覧表示され、各行のボタンから任意の 1 件だけキャンセルできる。
    // 実行中のジョブは対象外 (待ち行列からだけ取り除く)。
    for needle in [
        "id=\"runQueuePanel\"",
        "id=\"runQueueList\"",
        "id=\"runQueueCount\"",
        "function renderRunQueue()",
        "function cancelQueuedRun(id)",
        "runQueue.findIndex",
        "runQueue.splice(i, 1)",
        "cancel.addEventListener('click', () => cancelQueuedRun(req.id))",
        "runQueueCancel",
        "runQueueCancelled",
        "label.title = label.textContent",
    ] {
        assert!(
            editor.contains(needle),
            "editor must cancel a waiting run individually ({needle}): {editor}"
        );
    }
    app.stop();
}

#[test]
fn app_check_compile_format_endpoints() {
    let mut app = App::spawn();

    // 正常系は診断ゼロ
    let body = format!(
        "{{\"source\":{}}}",
        serde_json::to_string(EXAMPLE_SOURCE).unwrap()
    );
    let resp = app.post_json("/api/check", &body);
    assert_eq!(status_code(&resp), Some(200), "check response: {resp}");
    assert!(
        resp.contains("\"errors\":0"),
        "check must report 0 errors: {resp}"
    );

    // 不正なノード名は診断 (コード + 行列つき) が返る
    let bad = r#"{"source":"use comfy.nodes as n\npub graph g() -> Image {\n    n.SaveImage(images = n.NoSuchNode(), filename_prefix = \"x\")\n}\n"}"#;
    let resp = app.post_json("/api/check", bad);
    assert_eq!(status_code(&resp), Some(200), "bad check response: {resp}");
    let b = json_body(&resp);
    assert!(
        b.contains("\"code\":\"CCP0"),
        "diagnostic code expected: {b}"
    );
    assert!(b.contains("\"line\":3"), "diagnostic line expected: {b}");
    assert!(
        b.contains("\"errors\":1") || b.contains("\"errors\":2") || b.contains("\"errors\":3"),
        "errors counted: {b}"
    );

    // compile: prompt / workflow / recipe が出る
    let body = format!(
        "{{\"source\":{},\"workflow\":true,\"recipe\":true}}",
        serde_json::to_string(EXAMPLE_SOURCE).unwrap()
    );
    let resp = app.post_json("/api/compile", &body);
    assert_eq!(status_code(&resp), Some(200), "compile response: {resp}");
    let b = json_body(&resp);
    assert!(
        b.contains("LoadImage"),
        "prompt must contain LoadImage: {b}"
    );
    assert!(
        b.contains("ImageScaleBy"),
        "prompt must contain ImageScaleBy: {b}"
    );
    assert!(
        b.contains("SaveImage"),
        "prompt must contain SaveImage: {b}"
    );
    assert!(
        b.contains("widgets_values"),
        "workflow must contain widgets_values: {b}"
    );
    assert!(
        b.contains("\"graphName\":\"classical_upscale\""),
        "graph name: {b}"
    );
    // ソース同梱: workflow に Note ノード、recipe に source フィールドが入る。
    assert!(
        b.contains("\"type\":\"Note\""),
        "workflow must embed a source Note: {b}"
    );
    assert!(
        b.contains("\"comfyc-source/1\""),
        "embedded source format: {b}"
    );
    assert!(b.contains("\"source_sha256\""), "embedded source meta: {b}");
    // 未変更の再コンパイルはキャッシュから同一応答を返す (2回目も成功し内容一致)。
    let resp2 = app.post_json("/api/compile", &body);
    assert_eq!(
        status_code(&resp2),
        Some(200),
        "second compile response: {resp2}"
    );
    assert!(
        json_body(&resp2).contains("ImageScaleBy"),
        "second compile must return the same prompt: {resp2}"
    );

    // compile 失敗時は 400 + 診断
    let resp = app.post_json("/api/compile", bad);
    assert_eq!(
        status_code(&resp),
        Some(400),
        "bad compile must be 400: {resp}"
    );
    assert!(
        json_body(&resp).contains("\"diagnostics\""),
        "diagnostics on failure: {resp}"
    );

    // format
    let messy = "{\"source\":\"pub graph g() -> Image {\\n    up\\n}\"}";
    let resp = app.post_json("/api/format", messy);
    assert_eq!(status_code(&resp), Some(200), "format response: {resp}");
    assert!(
        json_body(&resp).contains("pub graph g"),
        "formatted source: {resp}"
    );

    app.stop();
}

/// HTTP のみ (WS は切断する) のモック ComfyUI。
fn spawn_mock_comfyui() -> String {
    spawn_mock_comfyui_inner(None)
}

/// POST /prompt のリクエスト全文を記録するモック (カスタムヘッダ検証用)。
fn spawn_mock_comfyui_recording(log: Arc<Mutex<Vec<String>>>) -> String {
    spawn_mock_comfyui_inner(Some(log))
}

fn spawn_mock_comfyui_inner(log: Option<Arc<Mutex<Vec<String>>>>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock comfyui");
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || loop {
        let Ok((mut stream, _)) = listener.accept() else {
            return;
        };
        let _ = stream.set_read_timeout(Some(Duration::from_secs(15)));
        // ヘッダ + Content-Length 分の本文まで読み切ってから応答する
        // (途中で応答するとクライアント側で接続切断エラーになる)
        let mut raw: Vec<u8> = Vec::new();
        let mut chunk = [0u8; 8192];
        loop {
            match stream.read(&mut chunk) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    raw.extend_from_slice(&chunk[..n]);
                    let text = String::from_utf8_lossy(&raw);
                    if let Some(he) = text.find("\r\n\r\n") {
                        let len: usize = text[..he]
                            .lines()
                            .find_map(|l| {
                                l.to_ascii_lowercase()
                                    .strip_prefix("content-length:")
                                    .map(|v| v.trim().parse().unwrap_or(0))
                            })
                            .unwrap_or(0);
                        if raw.len() >= he + 4 + len {
                            break;
                        }
                    }
                    if raw.len() > 1_000_000 {
                        break;
                    }
                }
            }
        }
        if raw.is_empty() {
            continue;
        }
        let req = String::from_utf8_lossy(&raw).into_owned();
        if req.starts_with("POST /prompt") {
            if let Some(log) = &log {
                log.lock().unwrap().push(req.clone());
            }
        }
        let first = req.lines().next().unwrap_or("");
        let (status, body) = if first.contains("/ws?") || first.contains("/ws ") {
            // WebSocket ハンドシェイクに応答せず切断 → クライアントはポーリングへ
            drop(stream);
            continue;
        } else if first.starts_with("POST /prompt") {
            (
                200,
                r#"{"prompt_id":"mock-prompt-1","number":0,"node_errors":{}}"#.to_owned(),
            )
        } else if first.starts_with("POST /upload/image") {
            // multipart の filename="..." をそのまま返す (アップロード成功の代替)。
            // type フィールドも写して temp 配置を検証できるようにする。
            let name = req
                .split("filename=\"")
                .nth(1)
                .and_then(|rest| rest.split('"').next())
                .unwrap_or("uploaded.png");
            let ty = req
                .split("name=\"type\"")
                .nth(1)
                .and_then(|rest| rest.split("\r\n\r\n").nth(1))
                .and_then(|rest| rest.split("\r\n").next())
                .unwrap_or("input");
            (
                200,
                format!(r#"{{"name":"{name}","subfolder":"","type":"{ty}"}}"#),
            )
        } else if first.starts_with("GET /system_stats") {
            (200, r#"{"system":{}}"#.to_owned())
        } else if first.starts_with("GET /object_info") {
            (
                200,
                r#"{"LoadImage":{"input":{"required":{"image":[["b.jpg","a.png","a.png"]]}},"output":["IMAGE"],"output_name":["IMAGE"]},"LoadImageMask":{"input":{"required":{"image":["COMBO",{"options":["c.webp"]}]}},"output":["MASK"],"output_name":["MASK"]},"CheckpointLoaderSimple":{"input":{"required":{"ckpt_name":[["m1.safetensors","m2.safetensors"]]}},"output":["MODEL"],"output_name":["MODEL"]}}"#.to_owned(),
            )
        } else if first.starts_with("GET /view") {
            (200, "PNGDATA".to_owned())
        } else if first.starts_with("GET /history/") {
            (
                200,
                r#"{"mock-prompt-1":{"prompt":[0,"mock-prompt-1",{},"",[]],"outputs":{"save":{"images":[{"filename":"o_00001_.png","subfolder":"","type":"output"}]}},"status":{"status_str":"success","completed":true}}}"#.to_owned(),
            )
        } else {
            (404, "{}".to_owned())
        };
        let resp = format!(
            "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            body
        );
        let _ = stream.write_all(resp.as_bytes());
    });
    format!("http://127.0.0.1:{port}")
}

/// JSON 文字列から `"key":"value"` の value を素朴に抜く (テスト用)。
fn extract_string(json: &str, key: &str) -> Option<String> {
    let needle = format!("\"{key}\":\"");
    let start = json.find(&needle)? + needle.len();
    let rest = &json[start..];
    let end = rest.find('"')?;
    Some(rest[..end].to_owned())
}

#[test]
fn app_run_posts_to_comfyui_and_collects_result() {
    let mut app = App::spawn();
    let comfy = spawn_mock_comfyui();

    let body = format!(
        "{{\"source\":{},\"server\":\"{}\",\"timeoutSecs\":30}}",
        serde_json::to_string(EXAMPLE_SOURCE).unwrap(),
        comfy
    );
    let resp = app.post_json("/api/run", &body);
    assert_eq!(
        status_code(&resp),
        Some(202),
        "run must accept as job: {resp}"
    );
    let job_id = extract_string(json_body(&resp), "jobId").expect("jobId in response");

    let deadline = Instant::now() + Duration::from_secs(30);
    let mut last = String::new();
    loop {
        assert!(Instant::now() < deadline, "job did not finish: {last}");
        last = app.get(&format!("/api/jobs/{job_id}"));
        if last.contains("\"status\":\"succeeded\"") {
            break;
        }
        assert!(
            !last.contains("\"status\":\"failed\""),
            "job failed: {last}"
        );
        std::thread::sleep(Duration::from_millis(200));
    }
    assert!(
        last.contains("\"promptId\":\"mock-prompt-1\""),
        "prompt id from history: {last}"
    );
    assert!(
        last.contains("\"filename\":\"o_00001_.png\""),
        "output image collected: {last}"
    );

    // `/api/view` プロキシ経由で画像バイト列が返る (ComfyUI Origin 403 回避)
    let view = app.get(&format!(
        "/api/view?job={job_id}&filename=o_00001_.png&subfolder=&type=output"
    ));
    assert_eq!(status_code(&view), Some(200), "view proxy response: {view}");
    assert!(view.contains("PNGDATA"), "view proxy body: {view}");
    assert!(
        last.contains("/api/view?job=") && last.contains("filename=o_00001_.png"),
        "view url must go through the comfyc-web proxy: {last}"
    );

    app.stop();
}

/// `/interrupt` を受けるまで完了しないモック ComfyUI (issue #64)。
/// history は中断後に error 完了を返し、実行中ジョブが cancelled へ落ちることを確認する。
fn spawn_mock_comfyui_interruptible() -> String {
    use std::sync::atomic::{AtomicBool, Ordering};
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock comfyui");
    let port = listener.local_addr().unwrap().port();
    let interrupted = Arc::new(AtomicBool::new(false));
    std::thread::spawn(move || loop {
        let Ok((mut stream, _)) = listener.accept() else {
            return;
        };
        let _ = stream.set_read_timeout(Some(Duration::from_secs(15)));
        let mut raw: Vec<u8> = Vec::new();
        let mut chunk = [0u8; 8192];
        loop {
            match stream.read(&mut chunk) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    raw.extend_from_slice(&chunk[..n]);
                    let text = String::from_utf8_lossy(&raw);
                    if let Some(he) = text.find("\r\n\r\n") {
                        let len: usize = text[..he]
                            .lines()
                            .find_map(|l| {
                                l.to_ascii_lowercase()
                                    .strip_prefix("content-length:")
                                    .map(|v| v.trim().parse().unwrap_or(0))
                            })
                            .unwrap_or(0);
                        if raw.len() >= he + 4 + len {
                            break;
                        }
                    }
                    if raw.len() > 1_000_000 {
                        break;
                    }
                }
            }
        }
        if raw.is_empty() {
            continue;
        }
        let req = String::from_utf8_lossy(&raw).into_owned();
        let first = req.lines().next().unwrap_or("");
        if first.contains("/ws?") || first.contains("/ws ") {
            drop(stream);
            continue;
        }
        let (status, body) = if first.starts_with("POST /prompt") {
            (
                200,
                r#"{"prompt_id":"mock-cancel-1","number":0,"node_errors":{}}"#.to_owned(),
            )
        } else if first.starts_with("POST /interrupt") {
            interrupted.store(true, Ordering::SeqCst);
            (200, "{}".to_owned())
        } else if first.starts_with("GET /history/") {
            if interrupted.load(Ordering::SeqCst) {
                (
                    200,
                    r#"{"mock-cancel-1":{"prompt":[0,"mock-cancel-1",{},""],"outputs":{},"status":{"status_str":"error","completed":true}}}"#.to_owned(),
                )
            } else {
                (200, "{}".to_owned())
            }
        } else {
            (404, "{}".to_owned())
        };
        let resp = format!(
            "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            body
        );
        let _ = stream.write_all(resp.as_bytes());
    });
    format!("http://127.0.0.1:{port}")
}

#[test]
fn app_running_job_can_be_cancelled_via_interrupt() {
    // issue #64: 実行中ジョブを POST /api/jobs/<id>/cancel で止めると
    // ComfyUI /interrupt が呼ばれ、ジョブが cancelled になる。
    let mut app = App::spawn();
    let comfy = spawn_mock_comfyui_interruptible();

    let body = format!(
        "{{\"source\":{},\"server\":\"{}\",\"timeoutSecs\":120}}",
        serde_json::to_string(EXAMPLE_SOURCE).unwrap(),
        comfy
    );
    let resp = app.post_json("/api/run", &body);
    assert_eq!(status_code(&resp), Some(202), "run must accept: {resp}");
    let job_id = extract_string(json_body(&resp), "jobId").expect("jobId in response");

    // 存在しないジョブへのキャンセルは 404、キャンセル要求は 202。
    let resp = app.post_json("/api/jobs/nope/cancel", "{}");
    assert_eq!(status_code(&resp), Some(404), "unknown job: {resp}");

    let resp = app.post_json(&format!("/api/jobs/{job_id}/cancel"), "{}");
    assert_eq!(
        status_code(&resp),
        Some(202),
        "cancel of running job must be accepted: {resp}"
    );
    assert!(
        resp.contains("\"cancelRequested\":true"),
        "cancelRequested must be set: {resp}"
    );

    let deadline = Instant::now() + Duration::from_secs(30);
    let mut last = String::new();
    loop {
        assert!(Instant::now() < deadline, "job did not cancel: {last}");
        last = app.get(&format!("/api/jobs/{job_id}"));
        if last.contains("\"status\":\"cancelled\"") {
            break;
        }
        assert!(
            !last.contains("\"status\":\"succeeded\"") && !last.contains("\"status\":\"failed\""),
            "job must cancel, not succeed/fail: {last}"
        );
        std::thread::sleep(Duration::from_millis(200));
    }
    assert!(
        last.contains("\"cancelRequested\":true"),
        "cancelled job keeps cancelRequested: {last}"
    );

    // 終了済みジョブへの再キャンセルは 409。
    let resp = app.post_json(&format!("/api/jobs/{job_id}/cancel"), "{}");
    assert_eq!(status_code(&resp), Some(409), "finished job: {resp}");

    app.stop();
}

#[test]
fn app_running_run_shown_in_queue_and_cancellable() {
    // issue #64: Editor / Generate とも実行中の 1 件をキュー一覧へ含め、
    // そこから /api/jobs/<id>/cancel で止められる。
    let mut app = App::spawn();
    let editor = app.get("/");
    let generate = app.get("/generate");
    for (page, needles) in [
        (
            &editor,
            &[
                "let runningRunRequest = null",
                "function runQueueItems()",
                "function cancelRunningRun(id)",
                "runRunningItem",
                "runRunningCancelTitle",
                "runRunningCancelling",
                "'/cancel', { method: 'POST' }",
                "req.jobId = data.jobId",
                "job.status === 'cancelled'",
                "runHistoryCancelled",
            ][..],
        ),
        (
            &generate,
            &[
                "let runningGenRequest = null",
                "function genQueueItems()",
                "function genQueueVisibleCount()",
                "function cancelRunningGen(id)",
                "genRunningItem",
                "genRunningCancelTitle",
                "genRunningCancelling",
                "'/cancel', { method: 'POST' }",
                "runningReq.jobId = data.jobId",
                "job.status === 'cancelled'",
            ][..],
        ),
    ] {
        for needle in needles {
            assert!(
                page.contains(needle),
                "running-cancel UI ({needle}) missing"
            );
        }
    }
    app.stop();
}

#[test]
fn app_generate_remembers_last_recipe_in_local_storage() {
    // issue #65: 最後に使っていた recipe (tree / preset / source) と
    // パラメータ・widget 状態を localStorage へ保存し、再読込で復元する。
    let mut app = App::spawn();
    let generate = app.get("/generate");
    assert_eq!(status_code(&generate), Some(200), "generate: {generate}");
    for needle in [
        "comfyc-generate-last-session",
        "function storeLastSession()",
        "function loadStoredSession()",
        "function applyStoredSessionValues(session)",
        "comfyc-generate-last-recipe-id",
        "storeLastSession();",
        "loadStoredSession()",
        "applyStoredSessionValues(session)",
        "flushStoredValues",
        "values: collectRawValues()",
        "seedModes: collectCurrentSeedModes()",
        "source: t.source",
        "$('chanpuruSource').value = session.source",
    ] {
        assert!(
            generate.contains(needle),
            "generate last-session persistence ({needle}) missing"
        );
    }
    app.stop();
}

#[test]
fn app_run_embeds_random_seed_into_submitted_prompt() {
    // issue #20: `seed: seed = random` の compile 結果は seed キーが欠落する。
    // Editor の Run (/api/run) は実行直前に乱数を埋めて ComfyUI へ送る。
    let mut app = App::spawn();
    let log = Arc::new(Mutex::new(Vec::new()));
    let comfy = spawn_mock_comfyui_recording(log.clone());
    let body = serde_json::json!({
        "source": include_str!("../../../examples/txt2img.chanpuru"),
        "server": comfy,
        "timeoutSecs": 30,
    })
    .to_string();
    let resp = app.post_json("/api/run", &body);
    assert_eq!(
        status_code(&resp),
        Some(202),
        "run must accept as job: {resp}"
    );
    let job_id = extract_string(json_body(&resp), "jobId").expect("jobId in response");
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        assert!(Instant::now() < deadline, "job did not finish");
        let job = app.get(&format!("/api/jobs/{job_id}"));
        if job.contains("\"status\":\"succeeded\"") || job.contains("\"status\":\"failed\"") {
            assert!(
                job.contains("\"status\":\"succeeded\""),
                "job failed: {job}"
            );
            break;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    let posted = log.lock().unwrap().clone();
    let req = posted
        .iter()
        .find(|r| r.starts_with("POST /prompt"))
        .expect("ComfyUI must receive POST /prompt");
    let body: serde_json::Value = serde_json::from_str(req.split("\r\n\r\n").nth(1).unwrap_or(""))
        .expect("prompt JSON posted to ComfyUI");
    // POST /prompt の body は {"prompt": <graph>, "client_id": ...}。
    let graph = &body["prompt"];
    let seed = graph
        .as_object()
        .expect("prompt graph object")
        .values()
        .find(|n| n["class_type"] == "KSampler")
        .expect("KSampler node in prompt")["inputs"]["seed"]
        .as_u64()
        .expect("seed must be an integer");
    assert!(seed < (1u64 << 48), "seed out of range: {seed}");
    app.stop();
}

#[test]
fn app_run_uses_constant_seed_when_declared() {
    // issue #20: `seed = random` だけでなく定数 seed も宣言できる。
    let mut app = App::spawn();
    let log = Arc::new(Mutex::new(Vec::new()));
    let comfy = spawn_mock_comfyui_recording(log.clone());
    let source = include_str!("../../../examples/txt2img.chanpuru")
        .replace("seed: seed = random", "seed: seed = fixed(42)");
    let body = serde_json::json!({
        "source": source,
        "server": comfy,
        "timeoutSecs": 30,
    })
    .to_string();
    let resp = app.post_json("/api/run", &body);
    assert_eq!(status_code(&resp), Some(202), "run must accept: {resp}");
    let job_id = extract_string(json_body(&resp), "jobId").expect("jobId");
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        assert!(Instant::now() < deadline, "job did not finish");
        let job = app.get(&format!("/api/jobs/{job_id}"));
        if job.contains("\"status\":\"succeeded\"") || job.contains("\"status\":\"failed\"") {
            assert!(
                job.contains("\"status\":\"succeeded\""),
                "job failed: {job}"
            );
            break;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    let posted = log.lock().unwrap().clone();
    let req = posted
        .iter()
        .find(|r| r.starts_with("POST /prompt"))
        .expect("ComfyUI must receive POST /prompt");
    let body: serde_json::Value =
        serde_json::from_str(req.split("\r\n\r\n").nth(1).unwrap_or("")).expect("prompt JSON");
    let seed = body["prompt"]
        .as_object()
        .expect("prompt graph")
        .values()
        .find(|n| n["class_type"] == "KSampler")
        .expect("KSampler")["inputs"]["seed"]
        .as_u64()
        .expect("seed must be an integer");
    assert_eq!(seed, 42, "fixed seed must be preserved, not randomized");
    app.stop();
}

#[test]
fn app_samples_completion_and_node_detail_endpoints() {
    let mut app = App::spawn();

    // samples: 全サンプルが配信され、全てコンパイルできる
    let resp = app.get("/api/samples");
    assert_eq!(status_code(&resp), Some(200), "samples response: {resp}");
    let body: serde_json::Value = serde_json::from_str(json_body(&resp)).expect("samples json");
    let samples = body["samples"].as_array().expect("samples array");
    assert!(
        samples.len() >= 11,
        "at least 11 samples expected: {samples:?}"
    );
    let files: Vec<&str> = samples
        .iter()
        .map(|s| s["file"].as_str().unwrap_or(""))
        .collect();
    for expected in [
        "classical_upscale.chanpuru",
        "txt2img.chanpuru",
        "img2img.chanpuru",
        "helpers.chanpuru",
        "recipe_params.chanpuru",
        "recipe_images.chanpuru",
        "recipe_widgets.chanpuru",
        "recipe_toggle.chanpuru",
        "custom_widget.chanpuru",
        "ui_showcase.chanpuru",
        "batch_list.chanpuru",
    ] {
        assert!(files.contains(&expected), "{expected} in {files:?}");
    }
    for s in samples {
        let compile_body = serde_json::json!({
            "source": s["source"].as_str().unwrap(),
            "workflow": true,
            "descriptor": true,
        })
        .to_string();
        let resp = app.post_json("/api/compile", &compile_body);
        assert_eq!(
            status_code(&resp),
            Some(200),
            "sample {} must compile: {}",
            s["file"],
            resp
        );
    }

    // completion: `n.` の後にクラス名候補 (KSampler) が来る
    let src = "use comfy.nodes as n\npub graph g() { let x = n.KS";
    let body = serde_json::json!({"source": src, "offset": src.len()}).to_string();
    let resp = app.post_json("/api/completion", &body);
    assert_eq!(status_code(&resp), Some(200), "completion response: {resp}");
    let b = json_body(&resp);
    assert!(
        b.contains("\"label\":\"KSampler\""),
        "KSampler completion: {b}"
    );
    assert!(b.contains("\"kind\":\"class\""), "class kind: {b}");

    // completion: 呼び出し内では引数名候補
    let src2 = "use comfy.nodes as n\npub graph g() { let x = n.KSampler(";
    let body = serde_json::json!({"source": src2, "offset": src2.len()}).to_string();
    let resp = app.post_json("/api/completion", &body);
    assert_eq!(
        status_code(&resp),
        Some(200),
        "arg completion response: {resp}"
    );
    let b = json_body(&resp);
    assert!(
        b.contains("\"label\":\"sampler_name\""),
        "arg name completion: {b}"
    );

    // node detail: 入力一覧が返る / 不明なクラスは 404
    let resp = app.get("/api/node?name=KSampler");
    assert_eq!(
        status_code(&resp),
        Some(200),
        "node detail response: {resp}"
    );
    assert!(
        json_body(&resp).contains("\"name\":\"KSampler\""),
        "detail: {resp}"
    );
    assert!(
        json_body(&resp).contains("sampler_name"),
        "inputs listed: {resp}"
    );
    // issue #15: widget の機能表示に必要な hint が返る (range / flags / inputOrder)。
    let b = json_body(&resp);
    for needle in [
        "\"inputOrder\"",
        "\"kind\":\"widget\"",
        "\"range\"",
        "\"tooltip\"",
        "\"control_after_generate\"",
    ] {
        assert!(
            b.contains(needle),
            "node detail must expose widget hints ({needle}): {b}"
        );
    }
    let resp = app.get("/api/node?name=NoSuchNodeXyz");
    assert_eq!(
        status_code(&resp),
        Some(404),
        "unknown node must be 404: {resp}"
    );

    // library: 分類用メタデータ (category / provider) が全件返る
    let resp = app.get("/api/library");
    assert_eq!(status_code(&resp), Some(200), "library response: {resp}");
    let b = json_body(&resp);
    assert!(b.contains("\"name\":\"KSampler\""), "library entry: {b}");
    assert!(
        b.contains("\"provider\":\"nodes\""),
        "KSampler provider: {b}"
    );
    assert!(
        b.contains("\"category\":\"model/sampling\""),
        "KSampler category: {b}"
    );

    app.stop();
}

#[test]
fn app_submit_endpoint_runs_prompt_without_browser_origin() {
    // generate ページの経路: 既成 prompt を /api/submit で投入し、
    // ジョブ完了までポーリングする (ブラウザ→ComfyUI 直叩きはしない)。
    let mut app = App::spawn();
    let comfy = spawn_mock_comfyui();

    let body = serde_json::json!({
        "prompt": {"1": {"class_type": "SaveImage", "inputs": {}}},
        "server": comfy,
        "timeoutSecs": 30,
    })
    .to_string();
    let resp = app.post_json("/api/submit", &body);
    assert_eq!(
        status_code(&resp),
        Some(202),
        "submit must accept as job: {resp}"
    );
    let job_id = extract_string(json_body(&resp), "jobId").expect("jobId in response");

    let deadline = Instant::now() + Duration::from_secs(30);
    let mut last = String::new();
    loop {
        assert!(Instant::now() < deadline, "job did not finish: {last}");
        last = app.get(&format!("/api/jobs/{job_id}"));
        if last.contains("\"status\":\"succeeded\"") {
            break;
        }
        assert!(
            !last.contains("\"status\":\"failed\""),
            "job failed: {last}"
        );
        std::thread::sleep(Duration::from_millis(200));
    }
    assert!(last.contains("o_00001_.png"), "outputs collected: {last}");

    app.stop();
}

/// generate 用の最小 recipe (KSampler の seed だけ param 化)。
#[test]
fn app_generate_presets_and_handoff() {
    let data_dir = unique_data_dir();
    let mut app = App::spawn_with_data_dir(&data_dir);

    // 初期状態: preset は空
    let resp = app.get("/api/generate/presets");
    assert_eq!(status_code(&resp), Some(200), "presets list: {resp}");
    assert!(
        json_body(&resp).contains("\"presets\":[]"),
        "initially empty: {resp}"
    );

    // 保存 (新規): {target, values} のみ
    let body = serde_json::json!({
        "name": "my txt2img",
        "target": "image-basic/txt2img",
        "values": {"seed": 42},
    })
    .to_string();
    let resp = app.post_json("/api/generate/presets", &body);
    assert_eq!(status_code(&resp), Some(200), "save preset: {resp}");
    let preset_id = extract_string(json_body(&resp), "id").expect("preset id");
    assert!(
        preset_id.starts_with("preset-"),
        "preset id prefix: {preset_id}"
    );

    let resp = app.get("/api/generate/presets");
    let b = json_body(&resp);
    assert!(
        b.contains("\"name\":\"my txt2img\""),
        "saved name listed: {b}"
    );
    assert!(
        b.contains("\"target\":\"image-basic/txt2img\""),
        "target: {b}"
    );

    // 個別取得で values が返る
    let resp = app.get(&format!("/api/generate/presets/{preset_id}"));
    let b = json_body(&resp);
    assert_eq!(status_code(&resp), Some(200), "get preset: {resp}");
    assert!(b.contains("\"seed\":42"), "preset values: {b}");

    // 同一 id で更新できる (名前も差し替わる)
    let body = serde_json::json!({
        "id": preset_id, "name": "renamed", "target": "image-basic/txt2img",
        "values": {"seed": 99},
    })
    .to_string();
    let resp = app.post_json("/api/generate/presets", &body);
    assert_eq!(status_code(&resp), Some(200), "update preset: {resp}");
    let resp = app.get(&format!("/api/generate/presets/{preset_id}"));
    assert!(
        json_body(&resp).contains("\"name\":\"renamed\""),
        "updated name: {resp}"
    );

    // target が無いのは 400
    let resp = app.post_json("/api/generate/presets", r#"{"values":{}}"#);
    assert_eq!(
        status_code(&resp),
        Some(400),
        "missing target must be 400: {resp}"
    );

    // editor → generate handoff: {source, graph, server} → 1回だけ取得 → 再取得は 404
    let body = serde_json::json!({
        "source": "pub graph txt2img() {}",
        "graph": "txt2img",
        "server": "http://127.0.0.1:8188",
    })
    .to_string();
    let resp = app.post_json("/api/generate/handoff", &body);
    assert_eq!(status_code(&resp), Some(200), "handoff save: {resp}");
    let hb = json_body(&resp);
    assert!(hb.contains("/generate?handoff="), "handoff url: {hb}");
    let handoff_id = extract_string(hb, "id").expect("handoff id");
    let resp = app.get(&format!("/api/generate/handoff/{handoff_id}"));
    let b = json_body(&resp);
    assert_eq!(status_code(&resp), Some(200), "handoff get: {resp}");
    assert!(
        b.contains("\"server\":\"http://127.0.0.1:8188\""),
        "handoff server: {b}"
    );
    assert!(
        b.contains("\"source\":\"pub graph txt2img() {}\""),
        "handoff source: {b}"
    );
    let resp = app.get(&format!("/api/generate/handoff/{handoff_id}"));
    assert_eq!(status_code(&resp), Some(404), "handoff is one-time: {resp}");

    // 再起動しても preset が残る (ファイル永続化)
    app.stop_keep();
    let mut app = App::spawn_with_data_dir(&data_dir);
    let resp = app.get("/api/generate/presets");
    assert!(
        json_body(&resp).contains("\"name\":\"renamed\""),
        "presets persist across restart: {resp}"
    );

    // 削除できる / 以後は 404
    let resp = app.delete(&format!("/api/generate/presets/{preset_id}"));
    assert_eq!(status_code(&resp), Some(200), "delete preset: {resp}");
    let resp = app.get(&format!("/api/generate/presets/{preset_id}"));
    assert_eq!(
        status_code(&resp),
        Some(404),
        "deleted preset must be 404: {resp}"
    );
    let resp = app.delete(&format!("/api/generate/presets/{preset_id}"));
    assert_eq!(
        status_code(&resp),
        Some(404),
        "double delete must be 404: {resp}"
    );

    app.stop();
}

#[test]
fn app_generate_recipes_tree_discovery_examples_and_recipe() {
    // Recipe ルート (実server の --recipe-dir) を一時ディレクトリに組む。
    // カテゴリ階層 (category/testpack) の下に置き場を作り、再帰走査を確認する。
    let recipe_root = unique_data_dir();
    let recipe_dir = recipe_root.join("category").join("testpack");
    let presets_dir = recipe_dir.join("presets");
    std::fs::create_dir_all(&presets_dir).expect("create recipe dirs");
    std::fs::write(
        recipe_dir.join("README.md"),
        "# Test Category\n\n動画用のテストカテゴリーです。\n",
    )
    .expect("write README");
    std::fs::write(
        recipe_dir.join("txt2img.chanpuru"),
        "use comfy.nodes as n;\n\n// テスト用グラフ。\n// 2行目の説明。\npub graph txt2img(scale: float = 2.0) -> Image {\n    let img = n.LoadImage(image = \"example.png\");\n    let up = n.ImageScaleBy(image = img.image, upscale_method = \"nearest-exact\", scale_by = scale);\n    n.SaveImage(images = up, filename_prefix = \"testpack\");\n    up\n}\n",
    )
    .expect("write txt2img");
    // コンパイルできないエントリも一覧から落とさず error つきで残る。
    std::fs::write(recipe_dir.join("broken.chanpuru"), "pub graph broken( {\n")
        .expect("write broken");
    std::fs::write(
        presets_dir.join("txt2img-wide.values.json"),
        r#"{"scale": 3.0}"#,
    )
    .expect("write values");
    std::fs::write(presets_dir.join("txt2img-wide.png"), "fake-png-bytes")
        .expect("write preset preview");
    // 別 recipe の preset は混ざらない。
    std::fs::write(presets_dir.join("other-01.values.json"), r#"{}"#).expect("write other values");

    let data_dir = unique_data_dir();
    let mut app = App::spawn_with_recipe_dir(&data_dir, &recipe_root);

    let resp = app.get("/api/generate/recipes");
    assert_eq!(status_code(&resp), Some(200), "recipes list: {resp}");
    let body = json_body(&resp);
    assert!(
        body.contains("\"path\":[\"category\",\"testpack\"]"),
        "recipe tree path: {body}"
    );
    assert!(
        body.contains("動画用のテストカテゴリーです"),
        "dir description from README: {body}"
    );
    assert!(
        body.contains("\"id\":\"category/testpack/txt2img\""),
        "recipe id: {body}"
    );
    assert!(body.contains("\"paramCount\":1"), "param count: {body}");
    assert!(
        body.contains("テスト用グラフ"),
        "recipe description: {body}"
    );
    assert!(
        body.contains("\"name\":\"txt2img-wide\""),
        "example: {body}"
    );
    assert!(
        body.contains("\"hasValues\":true"),
        "example values: {body}"
    );
    assert!(
        body.contains(
            "/api/generate/recipes/category%2Ftestpack%2Ftxt2img/presets/txt2img-wide.png"
        ),
        "preset preview url: {body}"
    );
    assert!(
        !body.contains("other-01"),
        "other recipe example must not leak: {body}"
    );
    assert!(
        body.contains("\"stem\":\"broken\""),
        "broken entry listed: {body}"
    );

    // Recipe 本体は descriptor (graph を含まない)。
    let resp = app.get("/api/generate/recipes/category%2Ftestpack%2Ftxt2img");
    assert_eq!(status_code(&resp), Some(200), "recipe get: {resp}");
    let body = json_body(&resp);
    assert!(
        !body.contains("\"graph\""),
        "descriptor must not carry graph: {body}"
    );
    assert!(
        !body.contains("\"variants\""),
        "descriptor must not carry variants: {body}"
    );
    assert!(body.contains("\"params\""), "descriptor params: {body}");
    assert!(body.contains("テスト用グラフ"), "meta description: {body}");
    assert!(
        body.contains("2行目の説明"),
        "meta description line2: {body}"
    );

    // bundled preset preview の配信 (拡張子ベースの Content-Type)。
    let resp =
        app.get("/api/generate/recipes/category%2Ftestpack%2Ftxt2img/presets/txt2img-wide.png");
    assert_eq!(status_code(&resp), Some(200), "preset preview: {resp}");
    assert!(resp.contains("image/png"), "preset content type: {resp}");
    assert!(resp.contains("fake-png-bytes"), "preset bytes: {resp}");

    // パストラバーサルや未知 stem は弾く。
    let resp =
        app.get("/api/generate/recipes/category%2Ftestpack%2Ftxt2img/presets/..%2Fsecret.png");
    assert_eq!(
        status_code(&resp),
        Some(404),
        "traversal must be 404: {resp}"
    );
    let resp = app.get("/api/generate/recipes/category%2Ftestpack%2Fnope");
    assert_eq!(
        status_code(&resp),
        Some(400),
        "missing recipe entry must be 400: {resp}"
    );

    app.stop();
    let _ = std::fs::remove_dir_all(&recipe_root);
}

#[test]
fn app_submit_with_meta_records_history_and_view_by_server() {
    let mut app = App::spawn();
    let comfy = spawn_mock_comfyui();

    // generate 経路: meta (recipeName / values) 付きで投入する
    let body = serde_json::json!({
        "prompt": {"1": {"class_type": "SaveImage", "inputs": {}}},
        "server": comfy,
        "timeoutSecs": 30,
        "meta": {
            "recipeName": "txt2img",
            "target": "recipe-x",
            "values": {"seed": 777, "prompt": "hello cat"},
            "primaryNode": "save", // graph の return value 由来の代表出力
        },
    })
    .to_string();
    let resp = app.post_json("/api/submit", &body);
    assert_eq!(
        status_code(&resp),
        Some(202),
        "submit must accept as job: {resp}"
    );
    let job_id = extract_string(json_body(&resp), "jobId").expect("jobId in response");

    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        assert!(Instant::now() < deadline, "job did not finish");
        let last = app.get(&format!("/api/jobs/{job_id}"));
        if last.contains("\"status\":\"succeeded\"") {
            let job_json: serde_json::Value =
                serde_json::from_str(json_body(&last)).expect("job json");
            assert!(
                job_json
                    .get("durationMs")
                    .and_then(serde_json::Value::as_u64)
                    .is_some(),
                "succeeded job must report processing time (issue #10): {job_json}"
            );
            break;
        }
        assert!(
            !last.contains("\"status\":\"failed\""),
            "job failed: {last}"
        );
        std::thread::sleep(Duration::from_millis(200));
    }

    // 履歴に1件記録される (入力値・ファイル名・サーバ指定の view url)
    let resp = app.get("/api/generate/history");
    assert_eq!(status_code(&resp), Some(200), "history list: {resp}");
    let history: serde_json::Value = serde_json::from_str(json_body(&resp)).expect("history json");
    let entries = history["entries"].as_array().expect("entries array");
    assert_eq!(entries.len(), 1, "one history entry expected: {entries:?}");
    let entry = &entries[0];
    assert_eq!(entry["recipeName"], "txt2img");
    assert_eq!(entry["values"]["seed"], 777);
    assert_eq!(entry["values"]["prompt"], "hello cat");
    assert_eq!(entry["target"], "recipe-x");
    assert_eq!(entry["outputs"][0]["filename"], "o_00001_.png");
    assert_eq!(
        entry["primaryNode"], "save",
        "representative node must round-trip: {entry}"
    );
    assert!(
        entry
            .get("durationMs")
            .and_then(serde_json::Value::as_u64)
            .is_some(),
        "history entry must persist processing time (issue #10): {entry}"
    );
    let view_url = entry["outputs"][0]["url"].as_str().expect("view url");
    assert!(
        view_url.contains("/api/view?server=http%3A%2F%2F127.0.0.1%3A"),
        "history image must use server-based view url: {view_url}"
    );
    // store v2: prompt / recipe スナップショットは持たず target + values を記録する
    assert!(entry.get("prompt").is_none(), "list omits prompt: {entry}");
    assert!(
        entry.get("recipe").is_none(),
        "list omits recipe body: {entry}"
    );

    // サーバ指定 view プロキシで実ファイルが取れる (job を経由しない)
    let view = app.get(view_url);
    assert_eq!(status_code(&view), Some(200), "view by server: {view}");
    assert!(view.contains("PNGDATA"), "view by server body: {view}");

    // 詳細取得では target + values が返る (復元は再 compile)
    let entry_id = entry["id"].as_str().expect("entry id");
    let resp = app.get(&format!("/api/generate/history/{entry_id}"));
    let b = json_body(&resp);
    assert_eq!(status_code(&resp), Some(200), "history detail: {resp}");
    assert!(
        b.contains("\"primaryNode\":\"save\""),
        "representative node in detail: {b}"
    );
    assert!(
        b.contains("\"durationMs\":"),
        "processing time in detail (issue #10): {b}"
    );
    let detail_json: serde_json::Value =
        serde_json::from_str(json_body(&resp)).expect("detail json");
    assert_eq!(detail_json["target"], "recipe-x");
    assert_eq!(detail_json["values"]["seed"], 777);

    // 個別削除 → 一覧が空になる / 全消し API も空で効く
    let resp = app.delete(&format!("/api/generate/history/{entry_id}"));
    assert_eq!(
        status_code(&resp),
        Some(200),
        "delete history entry: {resp}"
    );
    let resp = app.post_json("/api/generate/history/clear", "{}");
    assert_eq!(status_code(&resp), Some(200), "clear history: {resp}");
    let resp = app.get("/api/generate/history");
    let history: serde_json::Value = serde_json::from_str(json_body(&resp)).expect("history json");
    assert_eq!(history["entries"].as_array().unwrap().len(), 0);

    app.stop();
}

#[test]
fn app_history_target_and_values_persist_in_store_file() {
    // issue #40 (store v2): 履歴は target + values + outputs をディスクに残す。
    let data_dir = unique_data_dir();
    let mut app = App::spawn_with_data_dir(&data_dir);
    let comfy = spawn_mock_comfyui();
    let body = serde_json::json!({
        "prompt": {"1": {"class_type": "SaveImage", "inputs": {}}},
        "server": comfy,
        "timeoutSecs": 30,
        "meta": {
            "recipeName": "unsaved-recipe",
            "target": "image-basic/txt2img",
            "values": {"seed": 42},
        },
    })
    .to_string();
    let resp = app.post_json("/api/submit", &body);
    assert_eq!(status_code(&resp), Some(202), "submit: {resp}");
    let job_id = extract_string(json_body(&resp), "jobId").expect("jobId");
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        assert!(Instant::now() < deadline, "job did not finish");
        let last = app.get(&format!("/api/jobs/{job_id}"));
        if last.contains("\"status\":\"succeeded\"") {
            break;
        }
        assert!(
            !last.contains("\"status\":\"failed\""),
            "job failed: {last}"
        );
        std::thread::sleep(Duration::from_millis(200));
    }
    app.stop_keep();

    let stored = std::fs::read_to_string(data_dir.join("generate-store.json"))
        .expect("generate-store.json must exist");
    let stored: serde_json::Value = serde_json::from_str(&stored).expect("store json");
    assert_eq!(stored["version"], 2, "store v2: {stored}");
    assert_eq!(
        stored["history"][0]["target"], "image-basic/txt2img",
        "target must persist in store file: {stored}"
    );
    assert_eq!(stored["history"][0]["values"]["seed"], 42);
    let entry_id = stored["history"][0]["id"].as_str().expect("history id");

    // 再起動後も履歴詳細から target + values を取り出して再 compile できる。
    let mut app2 = App::spawn_with_data_dir(&data_dir);
    let resp = app2.get(&format!("/api/generate/history/{entry_id}"));
    assert_eq!(
        status_code(&resp),
        Some(200),
        "history detail after restart: {resp}"
    );
    let detail: serde_json::Value = serde_json::from_str(json_body(&resp)).expect("detail json");
    assert_eq!(detail["target"], "image-basic/txt2img");
    assert_eq!(detail["values"]["seed"], 42);
    app2.stop();
}

#[test]
fn app_completion_with_non_boundary_offset_does_not_crash_server() {
    // 再現: 日本語コメントのあるソースで文字の途中を指す offset が来ると
    // features.rs が char boundary panic でプロセスごと落ちていた。
    let mut app = App::spawn();
    let src = r"// 画像を拡大とか・日本語コメントです
use comfy.nodes as n;

pub graph g() {
    let x = n.KS;
}
";
    let inside = src.find('・').unwrap() + 1; // '・' (3 bytes) の途中
    let body = serde_json::json!({"source": src, "offset": inside}).to_string();
    let resp = app.post_json("/api/completion", &body);
    assert_eq!(
        status_code(&resp),
        Some(200),
        "non-boundary offset must not crash: {resp}"
    );

    // サーバは生き続けている
    let resp = app.get("/healthz");
    assert!(
        status_code(&resp) == Some(200) && resp.contains("ok"),
        "server still alive: {resp}"
    );

    // 正しいバイトオフセットでは従来通り候補が出る (editor 側の変換後と同じ形)
    let offset = src.find("n.KS").unwrap() + 4;
    let body = serde_json::json!({"source": src, "offset": offset}).to_string();
    let resp = app.post_json("/api/completion", &body);
    assert_eq!(
        status_code(&resp),
        Some(200),
        "byte offset completion: {resp}"
    );
    assert!(
        json_body(&resp).contains("\"label\":\"KSampler\""),
        "KSampler completion after Japanese comment: {resp}"
    );

    app.stop();
}

#[test]
fn app_member_completion_suggests_fields_and_methods() {
    // `.` の後のメンバー補完 (color のメソッド / ノード出力フィールド) と
    // `.to_str(fmt = ...)` の形式名候補が /api/completion 経由で返る。
    let mut app = App::spawn();
    let src = "use comfy.nodes as n\npub graph g(tint: color = \"#ffffff\") { let ckpt = n.CheckpointLoaderSimple(ckpt_name = \"m.safetensors\"); let a = tint. }";
    let offset = src.find("tint.").unwrap() + 5;
    let body = serde_json::json!({"source": src, "offset": offset}).to_string();
    let resp = app.post_json("/api/completion", &body);
    let b = json_body(&resp);
    assert!(!b.contains("\"label\":\"get\""), "no get method: {b}");
    assert!(b.contains("\"label\":\"to_str\""), "to_str suggestion: {b}");
    assert!(b.contains("\"label\":\"to_int\""), "to_int suggestion: {b}");
    assert!(b.contains("\"kind\":\"method\""), "method kind: {b}");

    // `ckpt.` → CheckpointLoaderSimple の出力フィールド
    let offset2 = src.find("tint.").unwrap();
    let src2 = src.replace("let a = tint.", "let a = ckpt.");
    let body2 = serde_json::json!({"source": src2, "offset": offset2 + "ckpt.".len()}).to_string();
    let resp2 = app.post_json("/api/completion", &body2);
    let b2 = json_body(&resp2);
    assert!(b2.contains("\"label\":\"model\""), "model field: {b2}");
    assert!(b2.contains("\"label\":\"clip\""), "clip field: {b2}");
    assert!(b2.contains("\"label\":\"vae\""), "vae field: {b2}");

    // `tint.to_str(fmt = ` → 形式名候補
    let src3 = "pub graph g(tint: color = \"#ffffff\") { let x = tint.to_str(fmt = ";
    let body3 = serde_json::json!({"source": src3, "offset": src3.len()}).to_string();
    let resp3 = app.post_json("/api/completion", &body3);
    let b3 = json_body(&resp3);
    assert!(b3.contains("\"label\":\"hex\""), "hex format: {b3}");
    assert!(b3.contains("\"label\":\"0x\""), "0x format: {b3}");
    assert!(b3.contains("\"label\":\"hsva\""), "hsva format: {b3}");

    app.stop();
}

#[test]
fn app_input_files_endpoint_lists_server_images() {
    let mut app = App::spawn();
    let comfy = spawn_mock_comfyui();
    let enc = comfy.replace(':', "%3A").replace('/', "%2F");

    let resp = app.get(&format!("/api/generate/input-files?server={enc}"));
    assert_eq!(
        status_code(&resp),
        Some(200),
        "input files response: {resp}"
    );
    let body: serde_json::Value = serde_json::from_str(json_body(&resp)).expect("input files json");
    // LoadImage + LoadImageMask の選択肢を重複排除してソートしたもの
    assert_eq!(
        body["files"],
        serde_json::json!(["a.png", "b.jpg", "c.webp"]),
        "files: {resp}"
    );

    // kind=audio: モックには LoadAudio が無いので空一覧 + kind が返る
    let resp = app.get(&format!(
        "/api/generate/input-files?server={enc}&kind=audio"
    ));
    assert_eq!(
        status_code(&resp),
        Some(200),
        "audio input files response: {resp}"
    );
    let body: serde_json::Value = serde_json::from_str(json_body(&resp)).expect("audio files json");
    assert_eq!(body["kind"], "audio");
    assert_eq!(body["files"], serde_json::json!([]));

    // server 無しは 400
    let resp = app.get("/api/generate/input-files");
    assert_eq!(
        status_code(&resp),
        Some(400),
        "missing server must be 400: {resp}"
    );

    app.stop();
}

#[test]
fn app_hover_definition_upload_chain_and_combo_endpoints() {
    let mut app = App::spawn();
    let comfy = spawn_mock_comfyui();
    let enc = comfy.replace(':', "%3A").replace('/', "%2F");

    // hover: クラス名上でノード情報の markdown が返る
    let src = r"use comfy.nodes as n;

pub graph g() {
    let x = n.KSampler(seed = 1);
}
";
    let offset = src.find("KSampler").unwrap() + 2;
    let body = serde_json::json!({"source": src, "offset": offset}).to_string();
    let resp = app.post_json("/api/hover", &body);
    assert_eq!(status_code(&resp), Some(200), "hover response: {resp}");
    let b = json_body(&resp);
    assert!(b.contains("\"found\":true"), "hover found: {b}");
    assert!(b.contains("KSampler"), "hover markdown: {b}");

    // hover: クラス名のちょうど頭 (`.` の終了位置と一致する境界) でも返る。
    // エディタは単語頭オフセットで hover を呼ぶため、境界で前のトークンを
    // 掴むと情報が返らない回帰の確認。
    let offset_head = src.find("KSampler").unwrap();
    let body = serde_json::json!({"source": src, "offset": offset_head}).to_string();
    let resp = app.post_json("/api/hover", &body);
    let b = json_body(&resp);
    assert!(
        b.contains("\"found\":true"),
        "hover at token head must be found: {b}"
    );
    assert!(b.contains("KSampler"), "hover markdown at token head: {b}");

    // definition: パラメータ使用箇所から宣言へジャンプできる
    let src2 = r"use comfy.nodes as n;

pub graph g(prompt: str) {
    let t = n.CLIPTextEncode(text = prompt, clip = ckpt);
}
";
    let use_off = src2.find("text = prompt").unwrap() + "text = ".len() + 2;
    let body = serde_json::json!({"source": src2, "offset": use_off}).to_string();
    let resp = app.post_json("/api/definition", &body);
    assert_eq!(status_code(&resp), Some(200), "definition response: {resp}");
    let v: serde_json::Value = serde_json::from_str(json_body(&resp)).expect("definition json");
    let def_start = v["definition"]["start"]
        .as_u64()
        .expect("definition start present");
    assert!(
        (def_start as usize) < use_off,
        "definition must precede use: start={def_start} use={use_off}"
    );

    // upload-image: 既定は temp 配置 (ephemeral) で、value は [temp] 注釈形になる
    let req = format!(
        "POST /api/generate/upload-image?server={enc}&filename=my%20pic.png HTTP/1.1\r\nHost: localhost\r\nContent-Type: image/png\r\nContent-Length: 7\r\nConnection: close\r\n\r\nPNGDATA"
    );
    let resp = app.request(&req);
    assert_eq!(status_code(&resp), Some(200), "upload response: {resp}");
    assert!(
        json_body(&resp).contains("\"value\":\"comfyc-web/my pic.png[temp]\""),
        "temp uploaded value: {resp}"
    );
    assert!(
        json_body(&resp).contains("\"ephemeral\":true"),
        "ephemeral flag: {resp}"
    );

    // persist=1 のときだけ input へ永続化され、value は従来のファイル名になる
    let req = format!(
        "POST /api/generate/upload-image?server={enc}&filename=my%20pic.png&type=input HTTP/1.1\r\nHost: localhost\r\nContent-Type: image/png\r\nContent-Length: 7\r\nConnection: close\r\n\r\nPNGDATA"
    );
    let resp = app.request(&req);
    assert_eq!(
        status_code(&resp),
        Some(200),
        "persist upload response: {resp}"
    );
    assert!(
        json_body(&resp).contains("\"value\":\"my pic.png\""),
        "persisted value: {resp}"
    );
    assert!(
        json_body(&resp).contains("\"ephemeral\":false"),
        "persist flag: {resp}"
    );

    // use-as-input: 生成済み画像 (output) を input へコピーして名前が返る
    let body = serde_json::json!({
        "server": comfy,
        "filename": "o_00001_.png",
        "subfolder": "",
        "type": "output",
    })
    .to_string();
    let resp = app.post_json("/api/generate/use-as-input", &body);
    assert_eq!(
        status_code(&resp),
        Some(200),
        "use-as-input response: {resp}"
    );
    assert!(
        json_body(&resp).contains("comfyc-chain_o_00001_.png"),
        "chained name: {resp}"
    );

    // combo-options: 任意の COMBO 入力の選択肢をサーバから取り直せる
    let resp = app.get(&format!(
        "/api/generate/combo-options?server={enc}&class=CheckpointLoaderSimple&input=ckpt_name"
    ));
    assert_eq!(status_code(&resp), Some(200), "combo response: {resp}");
    assert!(
        json_body(&resp).contains("m1.safetensors"),
        "combo options: {resp}"
    );

    app.stop();
}

#[test]
fn app_custom_widget_scripts_served_from_recipe_widgets() {
    // 10-custom-widgets.md §4: plugin は recipe ルート直下と Recipe 置き場直下の
    // widgets/<id>.js から配信される (id は言語側と共有の形式検証を通るものだけ)。
    let recipe_root = unique_data_dir();
    let root_widgets = recipe_root.join("widgets");
    let pack_dir = recipe_root.join("category").join("testpack");
    let pack_widgets = pack_dir.join("widgets");
    std::fs::create_dir_all(&root_widgets).expect("create root widgets");
    std::fs::create_dir_all(&pack_widgets).expect("create pack widgets");
    std::fs::write(
        root_widgets.join("xy-curve.js"),
        "window.ComfycWidgets.register('xy-curve', function () { return {}; });\n",
    )
    .expect("write xy-curve plugin");
    std::fs::write(pack_widgets.join("grad.js"), "// grad plugin marker\n")
        .expect("write grad plugin");
    // 置き場として認識されるには .chanpuru が 1 件要る。
    std::fs::write(
        pack_dir.join("txt2img.chanpuru"),
        "use comfy.nodes as n;\n\npub graph txt2img() -> Image {\n    let img = n.LoadImage(image = \"example.png\");\n    n.SaveImage(images = img.image, filename_prefix = \"testpack\");\n    img.image\n}\n",
    )
    .expect("write recipe");
    // id 形式に合わないファイルは一覧にも載らない。
    std::fs::write(root_widgets.join("XY-Bad.js"), "// bad\n").expect("write bad plugin");

    let data_dir = unique_data_dir();
    let mut app = App::spawn_with_recipe_dir(&data_dir, &recipe_root);

    let resp = app.get("/api/generate/widgets");
    assert_eq!(status_code(&resp), Some(200), "widget list: {resp}");
    let body = json_body(&resp);
    assert!(body.contains("\"xy-curve\""), "root widget listed: {body}");
    assert!(body.contains("\"grad\""), "pack widget listed: {body}");
    assert!(
        !body.contains("XY-Bad"),
        "invalid id must not be listed: {body}"
    );

    let resp = app.get("/api/generate/widgets/xy-curve.js");
    assert_eq!(status_code(&resp), Some(200), "widget script: {resp}");
    assert!(
        resp.contains("text/javascript"),
        "widget content type: {resp}"
    );
    assert!(resp.contains("nosniff"), "widget nosniff: {resp}");
    assert!(resp.contains("xy-curve"), "widget body: {resp}");

    let resp = app.get("/api/generate/widgets/grad.js");
    assert_eq!(status_code(&resp), Some(200), "pack widget script: {resp}");
    assert!(
        resp.contains("grad plugin marker"),
        "pack widget body: {resp}"
    );

    // 未知の id は 404、形式違い (拡張子なし・大文字・パス要素) は 400。
    let resp = app.get("/api/generate/widgets/nope.js");
    assert_eq!(
        status_code(&resp),
        Some(404),
        "missing widget must be 404: {resp}"
    );
    let resp = app.get("/api/generate/widgets/xy-curve");
    assert_eq!(
        status_code(&resp),
        Some(400),
        "missing .js must be 400: {resp}"
    );
    let resp = app.get("/api/generate/widgets/XY-Curve.js");
    assert_eq!(
        status_code(&resp),
        Some(400),
        "uppercase id must be 400: {resp}"
    );
    let resp = app.get("/api/generate/widgets/..%2Fevil.js");
    assert_eq!(
        status_code(&resp),
        Some(400),
        "traversal must be 400: {resp}"
    );

    app.stop();
    let _ = std::fs::remove_dir_all(&recipe_root);

    // 同梱 plugin (repo の recipes/widgets) がそのまま配信されること:
    // 色ピッカーは plugin として配布され (10 §11)、既定の recipe-dir から見つかる。
    let repo_recipes = format!("{}/../../recipes", env!("CARGO_MANIFEST_DIR"));
    let data_dir2 = unique_data_dir();
    let mut app2 = App::spawn_with_recipe_dir(&data_dir2, &std::path::PathBuf::from(&repo_recipes));
    let resp = app2.get("/api/generate/widgets");
    let body = json_body(&resp);
    assert!(
        body.contains("\"color-picker\""),
        "bundled color-picker listed: {body}"
    );
    assert!(
        body.contains("\"xy-curve\""),
        "bundled xy-curve listed: {body}"
    );
    let resp = app2.get("/api/generate/widgets/color-picker.js");
    assert_eq!(status_code(&resp), Some(200), "color-picker script: {resp}");
    assert!(
        resp.contains("register('color-picker'"),
        "color-picker registers itself: {resp}"
    );
    assert!(
        resp.contains("Hue wheel"),
        "picker surface toggle present: {resp}"
    );
    // v3: HSV 面・gamut マッピング・最近色・実測配置が同梱されていること。
    for needle in [
        "HSV square",
        "oklchToRgbInGamut",
        "colorPopRecents",
        "renderHueStripBase",
        "renderWheelRingBase",
        "alphaChecker",
        "scheduleRefreshColorPop",
    ] {
        assert!(
            resp.contains(needle),
            "color-picker must contain {needle}: {resp}"
        );
    }
    app2.stop();
}

#[test]
fn editor_project_dir_enables_multifile_check_and_compile() {
    // プロジェクトディレクトリ内のライブラリを、編集バッファのエントリから
    // モジュールとして解決できること (仕様 §11、Web 対応)。
    let mut app = App::spawn();

    // Editor HTML に Project 入力があること。
    let resp = app.get("/");
    assert_eq!(status_code(&resp), Some(200), "editor html: {resp}");
    assert!(
        json_body(&resp).contains("id=\"projectDir\""),
        "project input in editor html"
    );

    // ディスク上に共有ライブラリを用意する。
    let proj = unique_data_dir().join("proj");
    std::fs::create_dir_all(&proj).expect("create project dir");
    std::fs::write(
        proj.join("image_ops.chanpuru"),
        "use comfy.nodes as n;\n\npub fn scale_by(img: Image, factor: float) -> Image {\n    n.ImageScaleBy(image = img, upscale_method = \"nearest-exact\", scale_by = factor)\n}\n",
    )
    .expect("write library");
    let proj_str = proj.to_string_lossy().into_owned();

    // バッファ (エントリ) のソース。ライブラリを use している。
    let entry = "use comfy.nodes as n;\nuse image_ops as ops;\n\npub graph app() -> Image {\n    let img = n.LoadImage(image = \"cfl_test.png\");\n    let up = ops.scale_by(img = img.image, factor = 2.0);\n    n.SaveImage(images = up, filename_prefix = \"web_multi\");\n    up\n}\n";

    // プロジェクト未指定では CCP0204 (モジュールを読めない案内) になる。
    let body = serde_json::json!({ "source": entry }).to_string();
    let resp = app.post_json("/api/check", &body);
    assert_eq!(status_code(&resp), Some(200), "check response: {resp}");
    assert!(
        json_body(&resp).contains("CCP0204"),
        "no project dir: {resp}"
    );

    // GET /api/project で既定が読める。未指定時はユーザー directory 配下の
    // `projects/` が基本プロジェクトとして用意される。
    let resp = app.get("/api/project");
    assert_eq!(status_code(&resp), Some(200), "get project: {resp}");
    let default_proj = app.user_dir.join("projects");
    let default_proj_str = default_proj.to_string_lossy().into_owned();
    let proj_json: serde_json::Value =
        serde_json::from_str(json_body(&resp)).expect("project json");
    assert_eq!(
        proj_json["projectDir"],
        default_proj_str.as_str(),
        "default project dir under user dir: {resp}"
    );
    assert!(
        default_proj.is_dir(),
        "default projects dir created at startup"
    );
    assert!(
        json_body(&resp).contains("userDir"),
        "userDir reported: {resp}"
    );

    // 不存在ディレクトリは弾かれる。
    let body = serde_json::json!({ "projectDir": proj.join("nope") }).to_string();
    let resp = app.post_json("/api/project", &body);
    assert_eq!(status_code(&resp), Some(400), "bad dir rejected: {resp}");

    // プロジェクトディレクトリを設定する。
    let body = serde_json::json!({ "projectDir": proj_str }).to_string();
    let resp = app.post_json("/api/project", &body);
    assert_eq!(status_code(&resp), Some(200), "set project: {resp}");
    let set_resp: serde_json::Value = serde_json::from_str(json_body(&resp)).expect("project json");
    assert_eq!(set_resp["projectDir"], proj_str.as_str(), "{set_resp}");

    // check: モジュール解決されて診断ゼロになる。
    let body = serde_json::json!({ "source": entry }).to_string();
    let resp = app.post_json("/api/check", &body);
    assert_eq!(status_code(&resp), Some(200), "check with project: {resp}");
    let checked: serde_json::Value = serde_json::from_str(json_body(&resp)).expect("check json");
    assert_eq!(checked["errors"], 0, "{checked}");
    assert_eq!(checked["hasProject"], true, "{checked}");

    // compile: ライブラリのノードが入り、依存モジュールが同梱される。
    let body =
        serde_json::json!({ "source": entry, "workflow": true, "descriptor": true }).to_string();
    let resp = app.post_json("/api/compile", &body);
    assert_eq!(
        status_code(&resp),
        Some(200),
        "compile with project: {resp}"
    );
    let compiled: serde_json::Value = serde_json::from_str(json_body(&resp)).expect("compile json");
    let prompt_text = compiled["prompt"].to_string();
    assert!(
        prompt_text.contains("ImageScaleBy"),
        "prompt: {prompt_text}"
    );
    assert!(
        prompt_text.contains("app/ImageScaleBy"),
        "node ids from entry graph: {prompt_text}"
    );
    let modules = compiled["workflow"]["extra"]["comfyc"]["source"]["modules"]
        .as_array()
        .expect("workflow source.modules");
    assert_eq!(modules.len(), 1, "{compiled}");
    assert_eq!(modules[0]["path"], "image_ops.chanpuru");

    // ライブラリ内エラーは external 診断としてファイル名つきで返る。
    std::fs::write(
        proj.join("bad_ops.chanpuru"),
        "use comfy.nodes as n;\n\npub fn broken(img: Image) -> Image {\n    n.ImageScaleBy(image = img, upscale_method = \"nearest-exact\", scale_by = \"wide\")\n}\n",
    )
    .expect("write bad library");
    let entry_bad = entry.replace("image_ops as ops", "bad_ops as ops").replace(
        "ops.scale_by(img = img.image, factor = 2.0)",
        "ops.broken(img = img.image)",
    );
    let body = serde_json::json!({ "source": entry_bad }).to_string();
    let resp = app.post_json("/api/check", &body);
    assert_eq!(status_code(&resp), Some(200), "check bad lib: {resp}");
    let checked: serde_json::Value = serde_json::from_str(json_body(&resp)).expect("check json");
    let diags = checked["diagnostics"].as_array().expect("diagnostics");
    let ext: Vec<&serde_json::Value> = diags.iter().filter(|d| d["external"] == true).collect();
    assert!(!ext.is_empty(), "external diag expected: {checked}");
    assert!(
        ext.iter().any(|d| d["file"]
            .as_str()
            .is_some_and(|f| f.contains("bad_ops.chanpuru"))),
        "diagnostic must point at the library file: {ext:?}"
    );

    app.stop();
    let _ = std::fs::remove_dir_all(&proj);
}

#[test]
fn user_dir_default_project_and_config_persistence() {
    // ユーザー directory 配下の projects/ が既定プロジェクトとして用意され、
    // POST /api/project で設定した値は config.json に保存されて再起動後も引き継がれる。
    let data_dir = unique_data_dir();
    let mut app = App::spawn_with_data_dir(&data_dir);
    let user_dir = app.user_dir.clone();

    // 起動時点でレイアウトが用意されている。data は --data-dir の別場所に
    // あるので user dir 配下には作られない (issue #56)。
    for sub in ["projects", "recipes"] {
        assert!(user_dir.join(sub).is_dir(), "{sub} created under user dir");
    }
    assert!(data_dir.is_dir(), "data created at --data-dir");
    let resp = app.get("/api/project");
    let proj_json: serde_json::Value =
        serde_json::from_str(json_body(&resp)).expect("project json");
    let default_proj = user_dir.join("projects");
    assert_eq!(
        proj_json["projectDir"],
        default_proj.to_string_lossy().into_owned().as_str(),
        "{proj_json}"
    );
    assert_eq!(
        proj_json["userDir"],
        user_dir.to_string_lossy().into_owned().as_str(),
        "{proj_json}"
    );

    // 別プロジェクトを設定する。
    let proj = unique_data_dir().join("proj");
    std::fs::create_dir_all(&proj).expect("create project dir");
    let proj_str = proj.to_string_lossy().into_owned();
    let body = serde_json::json!({ "projectDir": proj_str }).to_string();
    let resp = app.post_json("/api/project", &body);
    assert_eq!(status_code(&resp), Some(200), "set project: {resp}");

    // config.json に書かれている。
    let cfg_text =
        std::fs::read_to_string(user_dir.join("config.json")).expect("config.json written");
    let cfg: serde_json::Value = serde_json::from_str(&cfg_text).expect("config json");
    assert_eq!(cfg["projectDir"], proj_str.as_str(), "{cfg}");

    // 再起動しても引き継がれる。
    app.stop_keep();
    let mut app2 = App::spawn_with_data_dir(&data_dir);
    let resp = app2.get("/api/project");
    let proj_json2: serde_json::Value =
        serde_json::from_str(json_body(&resp)).expect("project json after restart");
    assert_eq!(proj_json2["projectDir"], proj_str.as_str(), "{proj_json2}");

    app2.stop();
    let _ = std::fs::remove_dir_all(&proj);
}

/// 1x1 PNG (最小ヘッダ含む有効な PNG バイト列)。
fn tiny_png() -> Vec<u8> {
    let mut png = vec![0x89, b'P', b'N', b'G', b'\r', 0x0A, 0x1A, 0x0A];
    png.extend_from_slice(&[0, 0, 0, 13]);
    png.extend_from_slice(b"IHDR");
    png.extend_from_slice(&1u32.to_be_bytes());
    png.extend_from_slice(&1u32.to_be_bytes());
    png.extend_from_slice(&[8, 2, 0, 0, 0, 0, 0, 0, 0]);
    png
}

#[test]
fn app_ext_api_roundtrip_temp_upload_and_generation() {
    let comfy = spawn_mock_comfyui();
    // recipe ツリーを用意する (category/testpack/tone)。
    let recipe_root = unique_data_dir();
    let recipe_dir = recipe_root.join("category").join("testpack");
    std::fs::create_dir_all(&recipe_dir).expect("create recipe dir");
    std::fs::write(
        recipe_dir.join("tone.chanpuru"),
        "use comfy.nodes as n;\n\
         \n\
         pub graph tone(@ui(file, media = \"image\") image: DynamicEnum = \"example.png\", gain: float = 1.0) -> Image {\n\
         \x20   let img = n.LoadImage(image = image);\n\
         \x20   let up = n.ImageScaleBy(image = img.image, upscale_method = \"nearest-exact\", scale_by = gain);\n\
         \x20   n.SaveImage(images = up, filename_prefix = \"tone\");\n\
         \x20   up\n\
         }\n",
    )
    .expect("write recipe");
    let data_dir = unique_data_dir();
    let mut app = App::spawn_ext(&data_dir, &recipe_root, &comfy, &[]);

    // health
    let resp = app.get("/api/ext/v1/health");
    assert_eq!(status_code(&resp), Some(200), "health: {resp}");
    assert!(
        json_body(&resp).contains("\"apiVersion\":\"v1\""),
        "health body: {resp}"
    );
    assert!(
        json_body(&resp).contains("\"connected\":true"),
        "comfy connected (mock system_stats): {resp}"
    );

    // 一覧と descriptor
    let resp = app.get("/api/ext/v1/recipes");
    assert_eq!(status_code(&resp), Some(200), "recipes: {resp}");
    assert!(
        json_body(&resp).contains("\"ref\":\"tree:category/testpack/tone\""),
        "tree ref listed: {resp}"
    );
    let resp = app.get("/api/ext/v1/recipes/tree/category%2Ftestpack%2Ftone/descriptor");
    assert_eq!(status_code(&resp), Some(200), "descriptor: {resp}");
    let desc: serde_json::Value = serde_json::from_str(json_body(&resp)).expect("descriptor json");
    assert_eq!(desc["ref"], "tree:category/testpack/tone");
    let params = desc["params"].as_array().expect("params array");
    assert!(
        params.iter().any(|p| p["name"] == "image"),
        "image param in descriptor: {desc}"
    );
    assert!(
        params
            .iter()
            .any(|p| p["name"] == "gain" && p["kind"] == "float"),
        "gain param in descriptor: {desc}"
    );
    assert_eq!(desc["outputs"][0]["sink"], "save", "SaveImage sink: {desc}");
    assert_eq!(
        desc["outputs"][0]["persistent"], true,
        "SaveImage persists: {desc}"
    );

    // generate ページに永続化オプションがあること
    let page = app.get("/generate");
    assert!(
        page.contains("persistUpload"),
        "persist option in generate page"
    );

    // ephemeral upload (生バイト → temp 配置)
    let png = tiny_png();
    let resp = app.post_with_headers(
        "/api/ext/v1/uploads",
        &png,
        &[("Content-Type", "image/png")],
    );
    assert_eq!(status_code(&resp), Some(201), "ext upload: {resp}");
    let upload: serde_json::Value = serde_json::from_str(json_body(&resp)).expect("upload json");
    let upload_id = upload["uploadId"].as_str().expect("uploadId").to_owned();
    assert!(
        upload_id.starts_with("comfyc-api-"),
        "server-generated name: {upload_id}"
    );
    assert_eq!(upload["ephemeral"], true);
    assert_eq!(upload["type"], "temp");

    // 非同期生成 → ポーリング → 出力バイト列
    let body = serde_json::json!({
        "recipeRef": "tree:category/testpack/tone",
        "values": { "gain": 1.5 },
        "inputs": { "image": { "uploadId": upload_id } },
        "timeoutSecs": 30,
    })
    .to_string();
    let resp = app.post_json("/api/ext/v1/generations", &body);
    assert_eq!(status_code(&resp), Some(202), "create generation: {resp}");
    let job_id = extract_string(json_body(&resp), "id")
        .unwrap_or_else(|| panic!("generation id missing; resp: {resp}"));
    assert!(
        resp.contains(&format!("/api/ext/v1/generations/{job_id}")),
        "Location-less body fallback: {resp}"
    );

    let deadline = Instant::now() + Duration::from_secs(30);
    let mut last = String::new();
    loop {
        assert!(
            Instant::now() < deadline,
            "generation did not finish: {last}"
        );
        last = app.get(&format!("/api/ext/v1/generations/{job_id}"));
        if last.contains("\"status\":\"succeeded\"") {
            break;
        }
        assert!(
            !last.contains("\"status\":\"failed\""),
            "generation failed: {last}"
        );
        std::thread::sleep(Duration::from_millis(200));
    }
    assert!(
        last.contains("\"persistent\":true"),
        "save sink persistent in manifest: {last}"
    );
    assert!(
        last.contains("\"filename\":\"o_00001_.png\""),
        "output collected: {last}"
    );

    let out = app.get(&format!("/api/ext/v1/generations/{job_id}/outputs/0"));
    assert_eq!(status_code(&out), Some(200), "output fetch: {out}");
    assert!(out.contains("PNGDATA"), "output bytes: {out}");
    assert!(
        out.to_ascii_lowercase().contains("etag:"),
        "etag header: {out}"
    );

    // 同期ショートカット (?wait=) でバイナリ直返し
    let body2 = serde_json::json!({
        "recipeRef": "tree:category/testpack/tone",
        "values": { "gain": 1.0 },
        "inputs": { "image": { "$base64": "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8Xw8AAwMCAO+ip1sAAAAASUVORK5CYII=", "mediaType": "image/png" } },
        "timeoutSecs": 30,
    })
    .to_string();
    let resp = app.post_with_headers(
        "/api/ext/v1/generations?wait=15",
        body2.as_bytes(),
        &[
            ("Content-Type", "application/json"),
            ("Accept", "image/png"),
        ],
    );
    assert_eq!(status_code(&resp), Some(200), "sync generation: {resp}");
    assert!(resp.contains("image/png"), "binary content type: {resp}");
    assert!(resp.contains("PNGDATA"), "sync binary body: {resp}");

    // 未知 param は 422 + Problem Details
    let body3 = serde_json::json!({
        "recipeRef": "tree:category/testpack/tone",
        "values": { "nope": 1 },
        "inputs": { "image": { "filename": "example.png" } },
    })
    .to_string();
    let resp = app.post_json("/api/ext/v1/generations", &body3);
    assert_eq!(
        status_code(&resp),
        Some(422),
        "unknown param must be 422: {resp}"
    );
    assert!(resp.contains("validation_failed"), "problem code: {resp}");
    assert!(resp.contains("unknown param"), "param error detail: {resp}");

    app.stop();
    let _ = std::fs::remove_dir_all(&recipe_root);
}

#[test]
fn app_ext_api_requires_token_when_configured() {
    let comfy = spawn_mock_comfyui();
    let recipe_root = unique_data_dir();
    std::fs::create_dir_all(&recipe_root).expect("create recipe root");
    let data_dir = unique_data_dir();
    let mut app = App::spawn_ext(
        &data_dir,
        &recipe_root,
        &comfy,
        &["--api-token", "secret-token-123"],
    );
    let resp = app.get("/api/ext/v1/recipes");
    assert_eq!(
        status_code(&resp),
        Some(401),
        "no token must be 401: {resp}"
    );
    let resp = app.request(
        "GET /api/ext/v1/recipes HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer secret-token-123\r\nConnection: close\r\n\r\n",
    );
    assert_eq!(
        status_code(&resp),
        Some(200),
        "valid token must pass: {resp}"
    );
    app.stop();
    let _ = std::fs::remove_dir_all(&recipe_root);
}

#[test]
fn app_comfy_headers_setting_applies_to_run() {
    let log = Arc::new(Mutex::new(Vec::new()));
    let comfy = spawn_mock_comfyui_recording(log.clone());
    let mut app = App::spawn();

    // 不正なヘッダ名と上書き禁止ヘッダは 400。
    let resp = app.post_json(
        "/api/comfy-headers",
        r#"{"headers":[{"name":"Bad Name","value":"x"}]}"#,
    );
    assert_eq!(
        status_code(&resp),
        Some(400),
        "invalid header name must be 400: {resp}"
    );
    let resp = app.post_json(
        "/api/comfy-headers",
        r#"{"headers":[{"name":"Content-Type","value":"text/plain"}]}"#,
    );
    assert_eq!(
        status_code(&resp),
        Some(400),
        "blocked header must be 400: {resp}"
    );
    assert!(
        resp.contains("cannot be overridden"),
        "blocked detail: {resp}"
    );

    // 有効なヘッダを設定 → 取得できる。
    let body = serde_json::json!({"headers": [
        {"name": "Authorization", "value": "Bearer secret-token"},
        {"name": "X-Api-Key", "value": "k1"},
    ]})
    .to_string();
    let resp = app.post_json("/api/comfy-headers", &body);
    assert_eq!(status_code(&resp), Some(200), "set headers: {resp}");
    let resp = app.get("/api/comfy-headers");
    assert_eq!(status_code(&resp), Some(200), "get headers: {resp}");
    // 値は秘密情報として伏せて返されること (名前とマスクのみ)。
    assert!(
        !json_body(&resp).contains("secret-token"),
        "header values must be masked on GET: {resp}"
    );
    assert!(
        json_body(&resp).contains("Authorization") && json_body(&resp).contains("***"),
        "masked headers roundtrip: {resp}"
    );
    // マスクをそのまま保存し直しても実値は保持されること
    // (後続の run へのヘッダ付加の検証がこれを保証する)。
    let resp = app.post_json(
        "/api/comfy-headers",
        r#"{"headers":[{"name":"Authorization","value":"***"},{"name":"X-Api-Key","value":"***"}]}"#,
    );
    assert_eq!(
        status_code(&resp),
        Some(200),
        "masked re-save must keep values: {resp}"
    );

    // config.json へ永続化されている。
    let cfg_text =
        std::fs::read_to_string(app.user_dir.join("config.json")).expect("config.json written");
    assert!(
        cfg_text.contains("comfyHeaders"),
        "persisted key: {cfg_text}"
    );
    assert!(
        cfg_text.contains("Authorization"),
        "persisted header: {cfg_text}"
    );

    // run の POST /prompt へヘッダが付加される。
    let body = format!(
        "{{\"source\":{},\"server\":\"{}\",\"timeoutSecs\":30}}",
        serde_json::to_string(EXAMPLE_SOURCE).unwrap(),
        comfy
    );
    let resp = app.post_json("/api/run", &body);
    assert_eq!(status_code(&resp), Some(202), "run must accept: {resp}");
    let job_id = extract_string(json_body(&resp), "jobId").expect("jobId");

    let deadline = Instant::now() + Duration::from_secs(30);
    let mut last = String::new();
    loop {
        assert!(Instant::now() < deadline, "job did not finish: {last}");
        last = app.get(&format!("/api/jobs/{job_id}"));
        if last.contains("\"status\":\"succeeded\"") {
            break;
        }
        assert!(
            !last.contains("\"status\":\"failed\""),
            "job failed: {last}"
        );
        std::thread::sleep(Duration::from_millis(200));
    }

    let recorded = log.lock().unwrap();
    assert!(
        recorded.iter().any(|r| r
            .to_ascii_lowercase()
            .contains("authorization: bearer secret-token")),
        "authorization header must be sent to ComfyUI: {recorded:?}"
    );
    assert!(
        recorded
            .iter()
            .any(|r| r.to_ascii_lowercase().contains("x-api-key: k1")),
        "x-api-key header must be sent: {recorded:?}"
    );

    app.stop();
}

#[test]
fn app_dirs_fixed_locations_assets_outputs_and_traversal_guards() {
    let data_dir = unique_data_dir();
    let mut app = App::spawn_with_data_dir(&data_dir);
    let user_dir = app.user_dir.clone();
    let comfy = spawn_mock_comfyui();

    // /api/dirs: 固定レイアウト (user_dir 配下) が解決されている。
    let resp = app.get("/api/dirs");
    assert_eq!(status_code(&resp), Some(200), "dirs: {resp}");
    let dirs: serde_json::Value = serde_json::from_str(json_body(&resp)).expect("dirs json");
    let inputs_dir = std::path::PathBuf::from(dirs["inputsDir"].as_str().expect("inputsDir"));
    let outputs_dir = std::path::PathBuf::from(dirs["outputsDir"].as_str().expect("outputsDir"));
    assert_eq!(inputs_dir, user_dir.join("inputs"));
    assert_eq!(outputs_dir, user_dir.join("outputs"));
    assert!(inputs_dir.is_dir() && outputs_dir.is_dir());
    assert_eq!(dirs["sources"]["inputsDir"], "default");
    assert_eq!(dirs["restrictFs"], false);

    // 入力アセット: inputs/ へ置いたファイルが一覧に出る。
    std::fs::write(inputs_dir.join("ref.png"), b"fakepng").expect("write asset");
    let resp = app.get("/api/generate/input-assets");
    assert_eq!(status_code(&resp), Some(200), "assets: {resp}");
    assert!(json_body(&resp).contains("ref.png"), "asset listed: {resp}");

    // upload-asset: inputs 内のファイルが ComfyUI へ中継される。
    let body = serde_json::json!({"server": comfy, "name": "ref.png"}).to_string();
    let resp = app.post_json("/api/generate/upload-asset", &body);
    assert_eq!(status_code(&resp), Some(200), "upload asset: {resp}");
    assert!(
        json_body(&resp).contains("ref.png"),
        "uploaded name: {resp}"
    );

    // パストラバーサルは 404 (領域外)。
    let body = serde_json::json!({"server": comfy, "name": "../secret.png"}).to_string();
    let resp = app.post_json("/api/generate/upload-asset", &body);
    assert_eq!(
        status_code(&resp),
        Some(404),
        "traversal must be 404: {resp}"
    );

    // outputs/save: モック ComfyUI の /view 応答が outputs/ へ保存される。
    let enc = comfy.replace(':', "%3A").replace('/', "%2F");
    let body = serde_json::json!({
        "server": comfy, "filename": "o_00001_.png", "subfolder": "", "type": "output"
    })
    .to_string();
    let resp = app.post_json("/api/outputs/save", &body);
    assert_eq!(status_code(&resp), Some(200), "save output: {resp}");
    let saved = outputs_dir.join("o_00001_.png");
    assert_eq!(std::fs::read(&saved).expect("saved file"), b"PNGDATA");
    let _ = enc;

    // POST /api/dirs で outputsDir を変更すると config.json に保存され、
    // 以後の /api/dirs に反映される。
    let new_outputs = unique_data_dir().join("elsewhere");
    let body = serde_json::json!({"outputsDir": new_outputs.to_string_lossy()}).to_string();
    let resp = app.post_json("/api/dirs", &body);
    assert_eq!(status_code(&resp), Some(200), "set outputsDir: {resp}");
    let dirs2: serde_json::Value =
        serde_json::from_str(json_body(&resp)).expect("dirs json after set");
    assert_eq!(
        dirs2["outputsDir"],
        new_outputs.to_string_lossy().into_owned().as_str()
    );
    assert_eq!(dirs2["sources"]["outputsDir"], "config");
    let cfg: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(user_dir.join("config.json")).unwrap())
            .expect("config");
    assert_eq!(
        cfg["outputsDir"],
        new_outputs.to_string_lossy().into_owned().as_str()
    );

    // open-directory は種別ホワイトリストのみ (任意パスは受け付けない)。
    let resp = app.get("/api/open-directory?kind=%.2e%2e%2fetc");
    assert_eq!(
        status_code(&resp),
        Some(400),
        "unknown kind must be 400: {resp}"
    );

    app.stop();
    let _ = std::fs::remove_dir_all(&new_outputs);
}

#[test]
fn app_restrict_fs_denies_non_allowlisted_server() {
    let data_dir = unique_data_dir();
    let mut app = App::spawn_inner(&data_dir, &["--restrict-fs".to_owned()]);
    // loopback の ComfyUI は許可される (モックへ run が届く)。
    let comfy = spawn_mock_comfyui();
    let body = serde_json::json!({
        "source": EXAMPLE_SOURCE, "server": comfy, "timeoutSecs": 30,
    })
    .to_string();
    let resp = app.post_json("/api/run", &body);
    assert_eq!(
        status_code(&resp),
        Some(202),
        "loopback run must be accepted: {resp}"
    );

    // 許可リスト外のサーバ (非 loopback) は 403。
    let body = serde_json::json!({
        "source": EXAMPLE_SOURCE,
        "server": "http://192.0.2.123:8188",
        "timeoutSecs": 30,
    })
    .to_string();
    let resp = app.post_json("/api/run", &body);
    assert_eq!(
        status_code(&resp),
        Some(403),
        "non-allowlisted server must be 403: {resp}"
    );

    // プロジェクト設定も許可領域外は 403。
    // (対象は「存在する」ディレクトリである必要がある: 存在チェックは
    // ポリシーチェックより先に 400 を返すため、OS ごとに実在する
    // システムディレクトリを使う。旧テストの固定文字列 "C:\\Windows" は
    // Linux では相対パスとして解釈され存在せず 400 になり落ちていた。)
    let outside_dir = if cfg!(windows) { "C:\\Windows" } else { "/etc" };
    let body = serde_json::json!({"projectDir": outside_dir}).to_string();
    let resp = app.post_json("/api/project", &body);
    assert_eq!(
        status_code(&resp),
        Some(403),
        "outside projectDir must be 403: {resp}"
    );

    app.stop();
}

/// ComfyUI の URL は2つに分かれる: ブラウザに見せる PUBLIC と、
/// バックエンドが API を叩く INTERNAL。`/api/comfy-url` は PUBLIC のみ返し、
/// ブラウザが PUBLIC を渡しても上流接続は INTERNAL へ向かう。
#[test]
fn app_comfy_internal_public_url_split() {
    let data_dir = unique_data_dir();
    let comfy = spawn_mock_comfyui();
    let public = "http://public.invalid:8188";
    let mut app = App::spawn_inner(
        &data_dir,
        &[
            "--comfy-server".to_owned(),
            comfy.clone(),
            "--comfy-public-url".to_owned(),
            public.to_owned(),
        ],
    );

    // ブラウザ向け設定には PUBLIC だけが見え、INTERNAL は漏れない。
    let resp = app.get("/api/comfy-url");
    assert_eq!(status_code(&resp), Some(200), "comfy-url response: {resp}");
    let body = json_body(&resp);
    assert!(
        body.contains("\"server\":\"http://public.invalid:8188\""),
        "comfy-url must expose the public URL: {body}"
    );
    assert!(
        !body.contains(&comfy),
        "comfy-url must not expose the internal URL: {body}"
    );

    // ブラウザが PUBLIC を渡しても、実際の接続先は INTERNAL (モック) なので
    // 到達可能と判定される。
    let resp = app.get("/api/backend?server=http%3A%2F%2Fpublic.invalid%3A8188");
    assert_eq!(status_code(&resp), Some(200), "backend response: {resp}");
    assert!(
        json_body(&resp).contains("\"connected\":true"),
        "public URL must be routed to the internal ComfyUI: {resp}"
    );

    app.stop();
}

#[test]
fn app_generate_output_history_resize_fit_and_lightbox_navigation() {
    let mut app = App::spawn();
    let generate = app.get("/generate");
    assert_eq!(status_code(&generate), Some(200));

    // issue #41: 入力/出力と出力/履歴の境界をドラッグして比率を変更できる
    for needle in [
        "id=\"outputHistorySplit\"",
        "function applySplitRatio",
        "function applyHistoryRatio",
        "function initOutputHistorySplit",
        "comfyc-generate-output-history-ratio",
        "function splitWidthToRatio",
        "--hist-height",
        ".outputHistorySplit { flex: none; height: 9px; cursor: ns-resize;",
        "outputHistorySplit:hover::after, .outputHistorySplit.dragging::after",
        "split.classList.toggle('hidden', !open)",
    ] {
        assert!(
            generate.contains(needle),
            "output/history ratio resize must be present ({needle})"
        );
    }

    // issue #42: 出力結果を output 領域の描画範囲に収めて縮小表示する
    for needle in [
        "#lastOutput { flex: 1; display: flex; flex-direction: column; overflow: hidden; min-height: 0; }",
        ".lastThumbs { flex: 1 1 0; min-height: 0;",
        ".lastThumbs img, .lastThumbs video { width: 100%; height: 100%; max-width: 100%; max-height: 100%; object-fit: contain;",
        "#lastOutput { overflow: hidden; min-height: 0; }",
    ] {
        assert!(
            generate.contains(needle),
            "last output must fit inside output pane ({needle})"
        );
    }

    // issue #43: 収まるサイズで scroll bar が出ない lightbox
    for needle in [
        "#lightbox { position: fixed; inset: 0;",
        "overflow: hidden; }\n  #lightbox.hidden",
        "#lightboxStage { flex: 1 1 auto; width: 100%; min-height: 0; max-width: 100%; overflow: hidden;",
        "#lightboxStage.pannable { overflow: hidden; display: flex; cursor: grab; }",
        "#lightboxImg { max-width: 100%; max-height: 100%;",
        "stage.classList.toggle('pannable', lightboxZoom > 1)",
    ] {
        assert!(
            generate.contains(needle),
            "lightbox must not show spurious scrollbars ({needle})"
        );
    }
    assert!(
        !generate.contains("max-height: calc(100vh - 170px)"),
        "fixed vh max-height must be replaced by flex sizing"
    );

    // issue #44: 画面の左端 / 右端クリックでページ移動、mouse wheel で zoom
    for needle in [
        "id=\"lbEdgePrev\"",
        "id=\"lbEdgeNext\"",
        ".lbEdgePrev { left: 0; }",
        ".lbEdgeNext { right: 0; }",
        "$('lbEdgePrev').addEventListener('click'",
        "$('lbEdgeNext').addEventListener('click'",
        "function setLightboxZoom(z, anchorX, anchorY)",
        "function applyLightboxZoom()",
        "$('lightbox').addEventListener('wheel'",
        "setLightboxZoom(lightboxZoom * (e.deltaY < 0 ? 1.2 : 1 / 1.2), e.clientX, e.clientY)",
        "{passive: false}",
        "LIGHTBOX_ZOOM_MIN",
        "LIGHTBOX_ZOOM_MAX",
    ] {
        assert!(
            generate.contains(needle),
            "lightbox page navigation / wheel zoom must be present ({needle})"
        );
    }
    app.stop();
}

#[test]
fn app_lightbox_zoom_pan_and_topbar_progress() {
    let mut app = App::spawn();
    let editor = app.get("/");
    assert_eq!(status_code(&editor), Some(200));
    // issue #58: editor 拡大表示は wheel zoom (カーソル anchor) + ドラッグ pan、
    // stage は残り領域いっぱいで画像でない位置のクリックで閉じる
    for needle in [
        "function setResultZoom(z, anchorX, anchorY)",
        "function applyResultZoom()",
        "$('resultLightbox').addEventListener('wheel'",
        "setResultZoom(resultZoom * (e.deltaY < 0 ? 1.2 : 1 / 1.2), e.clientX, e.clientY)",
        "$('resultLightboxStage').addEventListener('pointerdown'",
        "$('resultLightboxStage').addEventListener('pointermove'",
        "$('resultLightboxStage').addEventListener('dragstart', (e) => e.preventDefault());",
        "image.draggable = false;",
        "id=\"resultLightboxImg\" alt=\"\" draggable=\"false\"",
        "-webkit-user-drag: none;",
        "e.target === $('resultLightboxStage')",
        "#resultLightboxStage { flex: 1 1 auto; width: 100%;",
        "transform-origin: center center;",
    ] {
        assert!(
            editor.contains(needle),
            "editor lightbox zoom/pan must be present ({needle})"
        );
    }
    assert!(
        !editor.contains("max-height: calc(100vh - 170px)"),
        "editor lightbox must not use fixed vh sizing"
    );

    let generate = app.get("/generate");
    assert_eq!(status_code(&generate), Some(200));
    // issue #58: generate lightbox も transform anchor + ドラッグ pan + stage クリックで閉じる
    for needle in [
        "lightboxPanX = cx - factor * (cx - lightboxPanX);",
        "$('lightboxStage').addEventListener('pointerdown'",
        "$('lightboxStage').addEventListener('pointermove'",
        "$('lightboxStage').addEventListener('dragstart', (e) => e.preventDefault());",
        "imageEl.draggable = false;",
        "id=\"lightboxImg\" alt=\"\" draggable=\"false\"",
        "-webkit-user-drag: none;",
        "if (lb && !lb.classList.contains('hidden')) return;",
        "e.target === $('lightboxStage')",
    ] {
        assert!(
            generate.contains(needle),
            "generate lightbox zoom/pan must be present ({needle})"
        );
    }
    // issue #59: 進捗バーとキューは上部バー (Generate ボタンの近く) にあり、
    // Parameters (paramHead) の中にはない
    let top_progress = generate
        .find("class=\"topProgress\"")
        .expect("topProgress in topbar");
    let generate_btn = generate
        .find("id=\"topGenerateBtn\"")
        .expect("topGenerateBtn");
    let progress_wrap = generate.find("id=\"progressWrap\"").expect("progressWrap");
    let param_head = generate.find("class=\"paramHead\"").expect("paramHead");
    assert!(
        top_progress < generate_btn,
        "progress must sit in the topbar next to Generate"
    );
    assert!(
        top_progress < progress_wrap && progress_wrap < generate_btn,
        "progressWrap must be inside topProgress"
    );
    assert!(
        progress_wrap < param_head,
        "progressWrap must not remain in the Parameters header"
    );
    assert!(
        generate.contains(".topProgress { position: relative;"),
        "topProgress styling must be present"
    );
    app.stop();
}

#[test]
fn app_editor_results_adopts_generate_output_history_ui() {
    let mut app = App::spawn();
    let editor = app.get("/");
    assert_eq!(status_code(&editor), Some(200), "editor response: {editor}");

    // issue #46: Results タブを generate の Last output / History 構成にする。
    // lastOutputCard → outputHistorySplit → runHistorySection の順に並ぶ。
    let last_card = editor
        .find("id=\"lastOutputCard\"")
        .expect("lastOutputCard");
    let split = editor
        .find("id=\"outputHistorySplit\"")
        .expect("outputHistorySplit");
    let section = editor
        .find("id=\"runHistorySection\"")
        .expect("runHistorySection");
    assert!(
        last_card < split && split < section,
        "output/history split must sit between Last output and Run history"
    );

    for needle in [
        "id=\"lastOutput\"",
        "id=\"gallery\"",
        "id=\"historyToggle\"",
        "id=\"runHistorySearch\"",
        "id=\"runHistoryPager\"",
        "id=\"runHistoryPrevPage\"",
        "id=\"runHistoryNextPage\"",
        "id=\"runHistoryPageInfo\"",
        "id=\"panelMaxBtn\"",
        "id=\"resultLbEdgePrev\"",
        "id=\"resultLbEdgeNext\"",
        "id=\"resultLightboxMeta\"",
        "function applyRunHistoryRatio",
        "function initRunHistorySplit",
        "function renderLastOutput(entry)",
        "function representativeImageIndex(entry)",
        "function resetLastOutput()",
        "function makeSaveButton(entry, img)",
        "function runHistoryFiltered()",
        "const RUN_HISTORY_PER_PAGE = 10",
        "function setPanelMaximized(on)",
        "comfyc-editor-history-ratio",
        "comfyc-editor-history-open",
        "comfyc-editor-panel-max",
        ".lastThumbs img, .lastThumbs video",
        ".outputHistorySplit { flex: none; height: 9px; cursor: ns-resize;",
        "#runHistorySection { flex: none; height: var(--hist-height, 240px);",
        "#centerColumn.panelMaximized #bottomPanel",
        ".resultLbEdge { position: absolute; top: 0; bottom: 0; width: clamp(44px, 9vw, 120px);",
        "Math.round(resultZoom * 100) + '%'",
    ] {
        assert!(
            editor.contains(needle),
            "editor results UI must follow the generate output/history layout ({needle})"
        );
    }

    // generate 専用の操作 (履歴の compact 切替) は editor 側には持ち込まない。
    assert!(
        !editor.contains("id=\"historyCompactBtn\""),
        "compact toggle is generate-only"
    );
    app.stop();
}

#[test]
fn app_image_drop_loads_recipe_from_metadata() {
    let mut app = App::spawn();
    let generate = app.get("/generate");
    assert_eq!(status_code(&generate), Some(200));
    // 画像を topbar / recipe 領域へドロップ → PNG metadata の comfyc-source/1 から recipe ロード
    for needle in [
        "async function parsePngTexts(buf)",
        "async function extractChanpuruFromImageFile(file)",
        "function extractEmbeddedSourceFromWorkflow(root)",
        "'comfyc-source/1'",
        "async function loadRecipeFromDroppedImage(dt)",
        "await loadChanpuruSource();",
        "document.querySelector('.topbar')",
        "$('recipeSidebar')",
        "zone.addEventListener('drop'",
        ".topbar.dropRecipeHover, #recipeSidebar.dropRecipeHover",
        "data-i18n=\"dropImageRecipeHint\"",
    ] {
        assert!(
            generate.contains(needle),
            "image-drop recipe load must be present ({needle})"
        );
    }
    app.stop();
}

#[test]
fn app_history_limit_100_and_pagination() {
    let data_dir = unique_data_dir();
    std::fs::create_dir_all(&data_dir).expect("create data dir");
    // 120 件をストアに書いて起動: 直近 100 件だけがメモリへ残る (issue #45)
    let entries: Vec<serde_json::Value> = (0..120)
        .map(|i| {
            serde_json::json!({
                "id": format!("h-{i}"),
                "createdAt": 1_700_000_000u64 + i,
                "recipeName": format!("recipe-{i}"),
                "values": {"i": i},
                "images": [],
            })
        })
        .collect();
    std::fs::write(
        data_dir.join("generate-store.json"),
        serde_json::json!({"version": 1, "recipes": [], "history": entries}).to_string(),
    )
    .expect("write store");

    let mut app = App::spawn_with_data_dir(&data_dir);

    // クエリ無しは従来どおり全件 (上限 100)
    let resp = app.get("/api/generate/history");
    assert_eq!(status_code(&resp), Some(200), "history list: {resp}");
    let all: serde_json::Value = serde_json::from_str(json_body(&resp)).expect("history json");
    assert_eq!(all["entries"].as_array().unwrap().len(), 100);

    // page / perPage で新しい順に分割取得
    let resp = app.get("/api/generate/history?page=1&perPage=20");
    assert_eq!(status_code(&resp), Some(200), "page 1: {resp}");
    let p1: serde_json::Value = serde_json::from_str(json_body(&resp)).expect("page 1 json");
    assert_eq!(p1["page"], 1);
    assert_eq!(p1["perPage"], 20);
    assert_eq!(p1["total"], 100);
    assert_eq!(p1["totalPages"], 5);
    let e1 = p1["entries"].as_array().unwrap();
    assert_eq!(e1.len(), 20);
    assert_eq!(e1[0]["recipeName"], "recipe-119");
    assert_eq!(e1[19]["recipeName"], "recipe-100");

    let resp = app.get("/api/generate/history?page=5&perPage=20");
    let p5: serde_json::Value = serde_json::from_str(json_body(&resp)).expect("page 5 json");
    let e5 = p5["entries"].as_array().unwrap();
    assert_eq!(e5.len(), 20);
    assert_eq!(e5[0]["recipeName"], "recipe-39");
    assert_eq!(e5[19]["recipeName"], "recipe-20");

    // 範囲外のページは最終ページへ、不正値・過大 perPage は安全に丸める
    let resp = app.get("/api/generate/history?page=99&perPage=20");
    let clamped: serde_json::Value = serde_json::from_str(json_body(&resp)).expect("clamped json");
    assert_eq!(clamped["page"], 5);
    let resp = app.get("/api/generate/history?page=abc&perPage=999");
    let bad: serde_json::Value = serde_json::from_str(json_body(&resp)).expect("bad json");
    assert_eq!(bad["page"], 1);
    assert_eq!(bad["perPage"], 100);
    assert_eq!(bad["entries"].as_array().unwrap().len(), 100);

    // 新規 1 件を追加しても上限 100 を超えず、最古が破棄される
    let comfy = spawn_mock_comfyui();
    let body = serde_json::json!({
        "prompt": {"1": {"class_type": "SaveImage", "inputs": {}}},
        "server": comfy,
        "timeoutSecs": 30,
        "meta": {"recipeName": "newest"},
    })
    .to_string();
    let resp = app.post_json("/api/submit", &body);
    assert_eq!(status_code(&resp), Some(202), "submit: {resp}");
    let job_id = extract_string(json_body(&resp), "jobId").expect("jobId");
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        assert!(Instant::now() < deadline, "job did not finish");
        let last = app.get(&format!("/api/jobs/{job_id}"));
        if last.contains("\"status\":\"succeeded\"") {
            break;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    let resp = app.get("/api/generate/history?page=1&perPage=1");
    let top: serde_json::Value = serde_json::from_str(json_body(&resp)).expect("top json");
    assert_eq!(top["total"], 100, "history cap must stay at 100");
    assert_eq!(top["entries"][0]["recipeName"], "newest");
    let resp = app.get("/api/generate/history?page=5&perPage=20");
    let p5: serde_json::Value = serde_json::from_str(json_body(&resp)).expect("page 5 json");
    assert_eq!(
        p5["entries"].as_array().unwrap().last().unwrap()["recipeName"],
        "recipe-21",
        "oldest entry must be dropped from memory"
    );

    // UI にページ操作と上限 100 の説明がある
    let generate = app.get("/generate");
    for needle in [
        "id=\"historyPager\"",
        "id=\"historyPrevPage\"",
        "id=\"historyNextPage\"",
        "id=\"historyPageInfo\"",
        "function renderHistoryPager",
        "const HISTORY_PER_PAGE = 20",
        "historyPage = data.page || historyPage",
        "History holds at most 100 entries",
    ] {
        assert!(
            generate.contains(needle),
            "history pagination UI must be present ({needle})"
        );
    }
    app.stop();
}

#[test]
fn generate_run_recompiles_chanpuru_with_values() {
    // issue #40: recipe.json / patch を経ず、values で毎回再 compile する。
    let data_dir = unique_data_dir();
    let recipe_dir = data_dir.join("recipes");
    let entry_dir = recipe_dir.join("image");
    std::fs::create_dir_all(&entry_dir).unwrap();
    let source = r#"use comfy.nodes as n;

pub graph toggle(
    @ui(slider, range = 64..=2048) width: int = 512,
    hires: bool = false,
    random_seed: seed = random,
    fixed_seed: seed = fixed(42),
    increment_seed: seed = increment(100),
) -> Image {
    let ckpt = n.CheckpointLoaderSimple(ckpt_name = "v1-5-pruned-emaonly.safetensors");
    let mut latent = n.EmptyLatentImage(width = width, height = 512, batch_size = 1);
    if hires {
        latent = n.LatentUpscaleBy(samples = latent, upscale_method = "nearest-exact", scale_by = 1.5);
    }
    let image = n.VAEDecode(samples = latent, vae = ckpt.vae);
    n.SaveImage(images = image, filename_prefix = f"out_{width}");
    image
}
"#;
    std::fs::write(entry_dir.join("toggle.chanpuru"), source).unwrap();
    let comfy = spawn_mock_comfyui();
    let mut app = App::spawn_inner(
        &data_dir,
        &[
            "--recipe-dir".to_owned(),
            recipe_dir.to_string_lossy().into_owned(),
            "--comfy-server".to_owned(),
            comfy.clone(),
        ],
    );

    // Defaults descriptor retains source seed modes for the Generate widgets.
    let resp = app.get("/api/generate/recipes/image%2Ftoggle");
    assert_eq!(status_code(&resp), Some(200), "descriptor: {resp}");
    let descriptor: serde_json::Value = serde_json::from_str(json_body(&resp)).unwrap();
    let params = descriptor["descriptor"]["params"].as_array().unwrap();
    let seed_mode = |name: &str| {
        params
            .iter()
            .find(|p| p["name"] == name)
            .unwrap_or_else(|| panic!("missing parameter {name}"))["seed_mode"]
            .as_str()
            .unwrap()
    };
    assert_eq!(seed_mode("random_seed"), "random");
    assert_eq!(seed_mode("fixed_seed"), "fixed");
    assert_eq!(seed_mode("increment_seed"), "increment");

    // 既定値 (hires=false): Upscale ノードなし、width=512。
    let req = serde_json::json!({
        "recipeId": "image/toggle",
        "values": {},
        "server": comfy,
    })
    .to_string();
    let resp = app.post_json("/api/generate/run", &req);
    assert_eq!(status_code(&resp), Some(202), "{resp}");
    let body: serde_json::Value = serde_json::from_str(json_body(&resp)).unwrap();
    assert!(body["jobId"].is_string(), "{body}");
    let prompt = &body["prompt"];
    assert!(
        !prompt
            .as_object()
            .unwrap()
            .keys()
            .any(|k| k.contains("LatentUpscaleBy")),
        "{prompt}"
    );
    let latent = prompt
        .as_object()
        .unwrap()
        .values()
        .find(|v| v["class_type"] == "EmptyLatentImage")
        .unwrap();
    assert_eq!(latent["inputs"]["width"], 512);
    let save = prompt
        .as_object()
        .unwrap()
        .values()
        .find(|v| v["class_type"] == "SaveImage")
        .unwrap();
    assert_eq!(save["inputs"]["filename_prefix"], "out_512");
    // descriptor は graph を含まない
    assert!(body["descriptor"].get("graph").is_none());
    assert!(body["descriptor"]["params"].is_array());
    let params = body["descriptor"]["params"].as_array().unwrap();
    assert_eq!(
        params.iter().find(|p| p["name"] == "random_seed").unwrap()["seed_mode"],
        "random"
    );

    // 実値 (hires=true, width=1024): 構造が変わり Upscale が現れる。
    let req = serde_json::json!({
        "recipeId": "image/toggle",
        "values": {"hires": true, "width": 1024},
        "server": comfy,
    })
    .to_string();
    let resp = app.post_json("/api/generate/run", &req);
    assert_eq!(status_code(&resp), Some(202), "{resp}");
    let body: serde_json::Value = serde_json::from_str(json_body(&resp)).unwrap();
    let prompt = &body["prompt"];
    assert!(
        prompt
            .as_object()
            .unwrap()
            .keys()
            .any(|k| k.contains("LatentUpscaleBy")),
        "{prompt}"
    );
    let latent = prompt
        .as_object()
        .unwrap()
        .values()
        .find(|v| v["class_type"] == "EmptyLatentImage")
        .unwrap();
    assert_eq!(latent["inputs"]["width"], 1024);
    let save = prompt
        .as_object()
        .unwrap()
        .values()
        .find(|v| v["class_type"] == "SaveImage")
        .unwrap();
    assert_eq!(save["inputs"]["filename_prefix"], "out_1024");

    // Directly entered .chanpuru source follows the same compile-per-run path and
    // exposes its seed modes in the returned descriptor.
    let req = serde_json::json!({
        "source": source,
        "graph": "toggle",
        "preview": true,
        "values": {},
        "server": comfy,
    })
    .to_string();
    let resp = app.post_json("/api/generate/run", &req);
    assert_eq!(status_code(&resp), Some(200), "source preview: {resp}");
    let body: serde_json::Value = serde_json::from_str(json_body(&resp)).unwrap();
    let params = body["descriptor"]["params"].as_array().unwrap();
    assert_eq!(
        params
            .iter()
            .find(|p| p["name"] == "increment_seed")
            .unwrap()["seed_mode"],
        "increment"
    );

    // 範囲違反は param 名つきで 400。
    let req = serde_json::json!({
        "recipeId": "image/toggle",
        "values": {"width": 99999},
        "server": comfy,
    })
    .to_string();
    let resp = app.post_json("/api/generate/run", &req);
    assert_eq!(status_code(&resp), Some(400), "{resp}");
    assert!(json_body(&resp).contains("`width`"), "{resp}");

    app.stop();
}
