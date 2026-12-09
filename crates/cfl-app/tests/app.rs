//! `cfl-app` の統合テスト: 起動して HTTP を叩く。

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::process::{Child, Command, Stdio};
use std::time::Duration;

struct App {
    child: Child,
    port: u16,
}

impl App {
    fn spawn() -> App {
        let mut child = Command::new(env!("CARGO_BIN_EXE_cfl-app"))
            .args(["--port", "0"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn cfl-app");
        let stdout = child.stdout.take().expect("stdout");
        let mut reader = BufReader::new(stdout);
        let mut line = String::new();
        reader.read_line(&mut line).expect("read listening line");
        // "cfl-app listening on http://127.0.0.1:PORT"
        let port: u16 = line
            .rsplit(':')
            .next()
            .and_then(|p| p.trim().parse().ok())
            .unwrap_or_else(|| panic!("cannot parse port from: {line}"));
        App { child, port }
    }

    fn stop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }

    fn request(&self, request: &str) -> String {
        let mut stream =
            TcpStream::connect(("127.0.0.1", self.port)).expect("connect to cfl-app");
        stream
            .set_read_timeout(Some(Duration::from_secs(10)))
            .ok();
        stream.write_all(request.as_bytes()).expect("write request");
        let mut resp = String::new();
        let _ = stream.read_to_string(&mut resp);
        resp
    }
}

#[test]
fn app_serves_index_and_patch_endpoint() {
    let mut app = App::spawn();

    let index = app.request("GET / HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n");
    assert!(index.contains("200"), "index response: {index}");
    assert!(index.contains("ComfyFlow"), "index must contain title: {index}");
    assert!(index.contains("bundleFile"), "index must contain form: {index}");

    let body = r#"{"bundle":{"graph":{"n1":{"class_type":"KSampler","inputs":{"seed":0}}},"params":[{"name":"seed","json_path":["n1","inputs","seed"],"json_paths":[["n1","inputs","seed"]]}]},"values":{"seed":777}}"#;
    let req = format!(
        "POST /api/patch HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        body.len(),
        body
    );
    let resp = app.request(&req);
    assert!(resp.contains("200"), "patch response: {resp}");
    assert!(resp.contains("\"seed\":777"), "patched prompt must contain seed: {resp}");

    app.stop();
}
