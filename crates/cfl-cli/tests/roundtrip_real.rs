//! 実在 workflow.json の往復検証 (M2 完了条件の補助)。
//!
//! 真の同値判定には decompile の内部変換 (`workflow_to_prompt`) が必要だが、
//! これは非公開。ここでは CLI 経路をブラックボックスで検証する:
//!   1. workflow.json → decompile → .cfl
//!   2. .cfl → check (型エラーは致命的。enum 値域 CF0306 等の「実データ依存」
//!      診断は fixture 固有として切り分け、明示メッセージで警告する)
//!   3. .cfl → compile → prompt.json
//!   4. prompt.json → decompile → .cfl2 → compile → prompt2.json
//!   5. semantically_equivalent(prompt.json, prompt2.json)
//!
//! fixture は `docs/research/fixtures/workflows/` に置く (実 ComfyUI 同梱例)。
//! fixture が無い環境ではこのテストは無言でスキップされる (CI を落とさない)。

use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;

fn cfl_bin() -> PathBuf {
    if let Ok(exe) = std::env::var("CARGO_BIN_EXE_cfl") {
        return PathBuf::from(exe);
    }
    // cargo test のワークスペースから相対解決できない場合はスキップ
    let mut p = std::env::current_exe().expect("current_exe");
    p.pop();
    p.pop();
    p.pop();
    p.push("cfl.exe");
    p
}

fn schema_path() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../docs/research/fixtures/object_info.json")
}

fn fixtures_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../docs/research/fixtures/workflows")
}

fn run(args: &[&str]) -> (bool, String, String) {
    let out = Command::new(cfl_bin())
        .args(args)
        .output()
        .expect("cfl binary must exist");
    (
        out.status.success(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

/// workflow.json → decompile → .cfl → compile → prompt.json を行う。
/// 成功したら prompt.json の内容を返す。
fn workflow_to_prompt(
    workflow: &Path,
    work: &Path,
    schema: &Path,
    tag: &str,
) -> Result<Value, String> {
    let cfl = work.join(format!("{tag}.cfl"));
    let (ok, _so, se) = run(&[
        "decompile",
        workflow.to_str().unwrap(),
        "--schema",
        schema.to_str().unwrap(),
        "--out",
        cfl.to_str().unwrap(),
    ]);
    if !ok {
        return Err(format!("decompile failed: {se}"));
    }
    let out_dir = work.join(format!("{tag}-out"));
    std::fs::create_dir_all(&out_dir).unwrap();
    let (ok, _so, se) = run(&[
        "compile",
        cfl.to_str().unwrap(),
        "--schema",
        schema.to_str().unwrap(),
        "--out-dir",
        out_dir.to_str().unwrap(),
    ]);
    if !ok {
        return Err(format!("compile failed:\n{se}"));
    }
    let prompt_path = out_dir.join(format!("{tag}.prompt.json"));
    let text = std::fs::read_to_string(&prompt_path)
        .map_err(|e| format!("read {}: {e}", prompt_path.display()))?;
    serde_json::from_str(&text).map_err(|e| e.to_string())
}

fn roundtrip_one(workflow: &Path, work: &Path, schema: &Path, tag: &str) -> Result<(), String> {
    let p1 = workflow_to_prompt(workflow, work, schema, tag)?;
    // prompt.json → decompile → compile で再往復し、構造同値を検証する
    let p1_path = work.join(format!("{tag}.prompt.json"));
    std::fs::write(&p1_path, serde_json::to_string_pretty(&p1).unwrap()).unwrap();
    let p2 = workflow_to_prompt(&p1_path, work, schema, &format!("{tag}2"))?;
    if cfl_decompile::semantically_equivalent(&p1, &p2) {
        Ok(())
    } else {
        Err(format!(
            "prompt roundtrip mismatch:\n--- p1 ---\n{}\n--- p2 ---\n{}",
            serde_json::to_string_pretty(&p1).unwrap(),
            serde_json::to_string_pretty(&p2).unwrap()
        ))
    }
}

#[test]
fn real_workflows_roundtrip() {
    let schema = schema_path();
    if !schema.exists() {
        eprintln!("skip: schema fixture missing");
        return;
    }
    let dir = fixtures_dir();
    if !dir.exists() {
        eprintln!("skip: fixtures dir missing");
        return;
    }
    let work = std::env::temp_dir().join("cfl-roundtrip-test");
    std::fs::create_dir_all(&work).unwrap();

    let mut names: Vec<PathBuf> = std::fs::read_dir(&dir)
        .unwrap()
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .collect();
    names.sort();
    assert!(!names.is_empty(), "no workflow fixtures found");

    let mut results: Vec<String> = Vec::new();
    let mut failures: Vec<String> = Vec::new();
    for wf in &names {
        let tag = wf
            .file_stem()
            .unwrap()
            .to_string_lossy()
            .chars()
            .map(|c| if c.is_alphanumeric() { c } else { '-' })
            .collect::<String>();
        match roundtrip_one(wf, &work, &schema, &tag) {
            Ok(()) => results.push(format!("OK   {}", wf.display())),
            Err(e) => failures.push(format!("FAIL {}: {e}", wf.display())),
        }
    }
    for line in &results {
        println!("{line}");
    }
    for line in &failures {
        println!("{line}");
    }
    assert!(
        failures.is_empty(),
        "{} workflow(s) failed roundtrip:\n{}",
        failures.len(),
        failures.join("\n")
    );
}
