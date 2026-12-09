//! `comfyc fmt` の統合テスト (バイナリを実際に起動する)。

use std::path::{Path, PathBuf};
use std::process::Command;

const MESSY: &str = "use comfy.std as n\npub graph g( a:str,b:int=3 )->Image{ckpt=n.CheckpointLoaderSimple(ckpt_name=\"x\") image=n.VAEDecode(samples=ckpt.clip,vae=ckpt.vae) image}";
const CANONICAL: &str = "use comfy.std as n\n\npub graph g(a: str, b: int = 3) -> Image {\n    let ckpt = n.CheckpointLoaderSimple(ckpt_name = \"x\")\n    let image = n.VAEDecode(samples = ckpt.clip, vae = ckpt.vae)\n    image\n}\n";

fn test_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("comfyc-fmt-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn write(dir: &Path, name: &str, content: &str) -> PathBuf {
    let path = dir.join(name);
    std::fs::write(&path, content).expect("write file");
    path
}

fn run_comfyc(args: &[String]) -> (i32, String, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_comfyc"))
        .args(args)
        .output()
        .expect("run comfyc binary");
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

#[test]
fn fmt_rewrites_file_in_place() {
    let dir = test_dir("rewrite");
    let source = write(&dir, "g.chanpuru", MESSY);
    let (code, _stdout, stderr) =
        run_comfyc(&["fmt".to_owned(), source.display().to_string()]);
    assert_eq!(code, 0, "stderr={stderr}");
    let after = std::fs::read_to_string(&source).unwrap();
    assert_eq!(after, CANONICAL);
}

#[test]
fn fmt_check_exit_codes() {
    let dir = test_dir("check");
    let source = write(&dir, "g.chanpuru", MESSY);

    let (code, _o, _e) = run_comfyc(&[
        "fmt".to_owned(),
        "--check".to_owned(),
        source.display().to_string(),
    ]);
    assert_eq!(code, 1, "unformatted source must fail --check");

    let (code, _o, e) = run_comfyc(&["fmt".to_owned(), source.display().to_string()]);
    assert_eq!(code, 0, "stderr={e}");

    let (code, _o, _e) = run_comfyc(&[
        "fmt".to_owned(),
        "--check".to_owned(),
        source.display().to_string(),
    ]);
    assert_eq!(code, 0, "formatted source must pass --check");
}

#[test]
fn fmt_syntax_error_exits_one() {
    let dir = test_dir("syntax");
    let source = write(&dir, "bad.chanpuru", "pub graph g( { ");
    let (code, _stdout, stderr) =
        run_comfyc(&["fmt".to_owned(), source.display().to_string()]);
    assert_eq!(code, 1, "stderr={stderr}");
    assert!(stderr.contains("CCP0"), "stderr={stderr}");
}
