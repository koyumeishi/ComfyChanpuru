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
    assert!(init_resp.contains("capabilities"), "init response: {init_resp}");
    assert!(init_resp.contains("textDocumentSync"), "init response: {init_resp}");

    client.send(r#"{"jsonrpc":"2.0","method":"initialized","params":{}}"#);
    client.send(
        r#"{"jsonrpc":"2.0","method":"textDocument/didOpen","params":{"textDocument":{"uri":"file:///tmp/smoke.chanpuru","languageId":"comfychanpuru","version":1,"text":"pub graph g() { let x = }"}}}"#,
    );
    let diag_msg = recv_until(&client.rx, "publishDiagnostics");
    assert!(diag_msg.contains("CCP01"), "diagnostics must carry CCP codes: {diag_msg}");

    client.send(r#"{"jsonrpc":"2.0","id":2,"method":"shutdown","params":null}"#);
    let _shutdown_resp = recv_until(&client.rx, "\"id\":2");
    client.send(r#"{"jsonrpc":"2.0","method":"exit"}"#);
    client.wait_exit();
}
