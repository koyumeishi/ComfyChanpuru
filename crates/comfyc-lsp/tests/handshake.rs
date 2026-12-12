//! `comfyc-lsp` の統合テスト: 標準の LSP フレーミングで会話する。

use std::io::{BufRead, BufReader, Write};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

fn frame(msg: &str) -> String {
    format!("Content-Length: {}\r\n\r\n{}", msg.len(), msg)
}

fn spawn_reader<R: BufRead + Send + 'static>(reader: R) -> mpsc::Receiver<String> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut reader = reader;
        loop {
            let mut content_length: Option<usize> = None;
            loop {
                let mut line = String::new();
                match reader.read_line(&mut line) {
                    Ok(0) => return,
                    Ok(_) => {
                        if line == "\r\n" || line == "\n" {
                            break;
                        }
                        let lower = line.to_ascii_lowercase();
                        if let Some(rest) = lower.strip_prefix("content-length:") {
                            content_length = rest.trim().parse().ok();
                        }
                    }
                    Err(_) => return,
                }
            }
            let Some(n) = content_length else { return };
            let mut buf = vec![0u8; n];
            if reader.read_exact(&mut buf).is_err() {
                let _ = tx.send(String::from_utf8_lossy(&buf).into_owned());
                return;
            }
            if tx.send(String::from_utf8_lossy(&buf).into_owned()).is_err() {
                return;
            }
        }
    });
    rx
}

fn recv_until(rx: &mpsc::Receiver<String>, needle: &str) -> String {
    let deadline = std::time::Instant::now() + Duration::from_secs(20);
    loop {
        let remaining = deadline.saturating_duration_since(std::time::Instant::now());
        match rx.recv_timeout(remaining) {
            Ok(msg) => {
                if msg.contains(needle) {
                    return msg;
                }
            }
            Err(e) => panic!("timed out waiting for {needle:?}: {e}"),
        }
    }
}

struct LspClient {
    child: Child,
    stdin: std::process::ChildStdin,
    rx: mpsc::Receiver<String>,
}

impl LspClient {
    fn send(&mut self, msg: &str) {
        self.stdin
            .write_all(frame(msg).as_bytes())
            .expect("write to server stdin");
        let _ = self.stdin.flush();
    }

    fn wait_exit(&mut self) {
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        loop {
            match self.child.try_wait() {
                Ok(Some(_)) => return,
                Ok(None) => {
                    if std::time::Instant::now() > deadline {
                        let _ = self.child.kill();
                        panic!("server did not exit after shutdown/exit");
                    }
                    std::thread::sleep(Duration::from_millis(100));
                }
                Err(e) => panic!("wait failed: {e}"),
            }
        }
    }
}

#[test]
fn lsp_initialize_and_diagnostics_smoke() {
    let mut child = Command::new(env!("CARGO_BIN_EXE_comfyc-lsp"))
        .env_remove("COMFYC_OBJECT_INFO")
        .env_remove("CFL_OBJECT_INFO")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn comfyc-lsp");
    let stdin = child.stdin.take().expect("stdin");
    let stdout = child.stdout.take().expect("stdout");
    let mut client = LspClient {
        stdin,
        rx: spawn_reader(BufReader::new(stdout)),
        child,
    };

    client.send(
        r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"processId":null,"capabilities":{}}}"#,
    );
    let init_resp = recv_until(&client.rx, "\"id\":1");
    assert!(
        init_resp.contains("capabilities"),
        "init response: {init_resp}"
    );
    assert!(
        init_resp.contains("textDocumentSync"),
        "init response: {init_resp}"
    );

    client.send(r#"{"jsonrpc":"2.0","method":"initialized","params":{}}"#);
    client.send(
        r#"{"jsonrpc":"2.0","method":"textDocument/didOpen","params":{"textDocument":{"uri":"file:///tmp/smoke.chanpuru","languageId":"comfychanpuru","version":1,"text":"pub graph g() { let x = }"}}}"#,
    );
    let diag_msg = recv_until(&client.rx, "publishDiagnostics");
    assert!(
        diag_msg.contains("CCP01"),
        "diagnostics must carry CCP codes: {diag_msg}"
    );

    client.send(r#"{"jsonrpc":"2.0","id":2,"method":"shutdown","params":null}"#);
    let _shutdown_resp = recv_until(&client.rx, "\"id\":2");
    client.send(r#"{"jsonrpc":"2.0","method":"exit"}"#);
    client.wait_exit();
}

fn json_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out
}

fn file_uri(path: &std::path::Path) -> String {
    format!("file:///{}", path.display().to_string().replace('\\', "/"))
}

fn did_open(uri: &str, text: &str, version: i32) -> String {
    format!(
        "{{\"jsonrpc\":\"2.0\",\"method\":\"textDocument/didOpen\",\"params\":{{\"textDocument\":{{\"uri\":\"{}\",\"languageId\":\"comfychanpuru\",\"version\":{},\"text\":\"{}\"}}}}}}",
        json_escape(uri),
        version,
        json_escape(text)
    )
}

#[test]
fn lsp_multifile_diagnostics_resolve_modules_and_publish_per_file() {
    // プロジェクトディレクトリにライブラリを置き、エントリのバッファから
    // モジュール解決して検査できること (仕様 §11)。依存ファイルの診断は
    // そのファイルの URI へ公開される。
    let dir = std::env::temp_dir().join(format!(
        "comfyc-lsp-multifile-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    std::fs::create_dir_all(&dir).expect("create temp project dir");
    // private な secret と pub な ok を持つライブラリ。
    std::fs::write(
        dir.join("ops_lib.chanpuru"),
        "pub fn ok() -> int {\n    42\n}\nfn secret() -> int {\n    1\n}\n",
    )
    .expect("write library");
    // パースエラーのあるライブラリ。
    std::fs::write(dir.join("broken_lib.chanpuru"), "pub fn broken( {\n")
        .expect("write broken library");

    let mut child = Command::new(env!("CARGO_BIN_EXE_comfyc-lsp"))
        .env_remove("COMFYC_OBJECT_INFO")
        .env_remove("CFL_OBJECT_INFO")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn comfyc-lsp");
    let stdin = child.stdin.take().expect("stdin");
    let stdout = child.stdout.take().expect("stdout");
    let mut client = LspClient {
        stdin,
        rx: spawn_reader(BufReader::new(stdout)),
        child,
    };

    let root_uri = file_uri(&dir);
    client.send(&format!(
        "{{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"initialize\",\"params\":{{\"processId\":null,\"capabilities\":{{}},\"workspaceFolders\":[{{\"uri\":\"{}\",\"name\":\"proj\"}}]}}}}",
        json_escape(&root_uri)
    ));
    let init_resp = recv_until(&client.rx, "\"id\":1");
    assert!(
        init_resp.contains("capabilities"),
        "init response: {init_resp}"
    );
    client.send(r#"{"jsonrpc":"2.0","method":"initialized","params":{}}"#);

    // 1) private 宣言への他ファイルからのアクセスは CCP0205 としてエントリへ出る
    //    (単一ファイル経路の CCP0204 ではなく、モジュール解決された証拠)。
    let entry1 = dir.join("app1.chanpuru");
    let text1 = "use ops_lib as lib;\npub graph app() -> int {\n    lib.secret()\n}\n";
    let _ = std::fs::write(&entry1, text1);
    client.send(&did_open(&file_uri(&entry1), text1, 1));
    let diag = recv_until(&client.rx, "CCP0205");
    assert!(diag.contains("publishDiagnostics"), "{diag}");
    assert!(
        diag.contains("app1.chanpuru"),
        "entry uri diagnostics: {diag}"
    );

    // 2) pub な ok のみ呼ぶエントリは診断なし (空の publishDiagnostics が来る)。
    let entry2 = dir.join("app2.chanpuru");
    let text2 = "use ops_lib as lib;\npub graph app() -> int {\n    lib.ok()\n}\n";
    let _ = std::fs::write(&entry2, text2);
    client.send(&did_open(&file_uri(&entry2), text2, 1));
    let diag = recv_until(&client.rx, "app2.chanpuru");
    assert!(diag.contains("publishDiagnostics"), "{diag}");
    assert!(
        !diag.contains("CCP020"),
        "no module diagnostics expected: {diag}"
    );

    // 3) ライブラリ側のパースエラーはライブラリファイルの URI へ公開される。
    let entry3 = dir.join("app3.chanpuru");
    let text3 = "use broken_lib as lib;\npub graph app() -> int {\n    lib.broken()\n}\n";
    let _ = std::fs::write(&entry3, text3);
    client.send(&did_open(&file_uri(&entry3), text3, 1));
    let diag = recv_until(&client.rx, "broken_lib.chanpuru");
    assert!(diag.contains("publishDiagnostics"), "{diag}");
    assert!(
        diag.contains("CCP01"),
        "parse diagnostic code expected: {diag}"
    );

    client.send(r#"{"jsonrpc":"2.0","id":2,"method":"shutdown","params":null}"#);
    let _shutdown_resp = recv_until(&client.rx, "\"id\":2");
    client.send(r#"{"jsonrpc":"2.0","method":"exit"}"#);
    client.wait_exit();
    let _ = std::fs::remove_dir_all(&dir);
}
