//! `comfyc-licenses`: collect third-party license notices for binary distribution.
//!
//! Runs `cargo metadata` (or reads a saved metadata JSON via `--metadata`),
//! selects the external packages reachable from the workspace binaries for a
//! target triple, and writes `THIRD_PARTY_LICENSES.txt`, `licenses.json` and
//! `sbom.cyclonedx.json` into the output directory (default `dist/licenses`).
//!
//! Exit codes: `0` success, `1` error, `2` `--strict` violations
//! (a shipped package without a license expression or license text).

use std::path::PathBuf;
use std::process::Command;

use comfyc_licenses::{
    collect, render_cyclonedx, render_json_manifest, render_text_notice, Metadata, Options,
};

const HELP: &str = "\
comfyc-licenses — collect third-party license notices for binary distribution

USAGE:
    comfyc-licenses [OPTIONS]

OPTIONS:
    --target <triple>       Target triple to filter cfg(...)-gated deps for
                            [default: triple this binary was built for]
    --out-dir <path>        Output directory [default: dist/licenses]
    --manifest-path <path>  Cargo.toml handed to `cargo metadata` [default: Cargo.toml]
    --metadata <path>       Read `cargo metadata` JSON from a file instead of running cargo
    --packages <a,b,c>      Root workspace packages (comma-separated)
                            [default: all workspace members]
    --include-build-deps    Also include build-dependencies (dev-deps are never included)
    --strict                Exit 2 if any included package lacks a license
                            expression or a license text file
    -h, --help              Show this help
";

struct Args {
    target: Option<String>,
    out_dir: PathBuf,
    manifest_path: PathBuf,
    metadata: Option<PathBuf>,
    packages: Option<Vec<String>>,
    include_build_deps: bool,
    strict: bool,
}

fn parse_args() -> Result<Args, String> {
    let mut args = Args {
        target: None,
        out_dir: PathBuf::from("dist/licenses"),
        manifest_path: PathBuf::from("Cargo.toml"),
        metadata: None,
        packages: None,
        include_build_deps: false,
        strict: false,
    };
    let mut it = std::env::args().skip(1).peekable();
    while let Some(arg) = it.next() {
        // Support --key=value as well as --key value.
        let (key, inline): (&str, Option<String>) = match arg.split_once('=') {
            Some((k, v)) if k.starts_with("--") => (k, Some(v.to_string())),
            _ => (arg.as_str(), None),
        };
        let mut take_value = |key: &str| -> Result<String, String> {
            if let Some(v) = &inline {
                return Ok(v.clone());
            }
            it.next().ok_or_else(|| format!("missing value for {key}"))
        };
        match key {
            "-h" | "--help" => {
                print!("{HELP}");
                std::process::exit(0);
            }
            "--target" => args.target = Some(take_value("--target")?),
            "--out-dir" => args.out_dir = PathBuf::from(take_value("--out-dir")?),
            "--manifest-path" => args.manifest_path = PathBuf::from(take_value("--manifest-path")?),
            "--metadata" => args.metadata = Some(PathBuf::from(take_value("--metadata")?)),
            "--packages" => {
                let v = take_value("--packages")?;
                args.packages = Some(
                    v.split(',')
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty())
                        .collect(),
                );
            }
            "--include-build-deps" => args.include_build_deps = true,
            "--strict" => args.strict = true,
            other => return Err(format!("unknown option: {other}\n\n{HELP}")),
        }
    }
    Ok(args)
}

fn load_metadata(args: &Args) -> Result<Metadata, String> {
    let text = match &args.metadata {
        Some(path) => std::fs::read_to_string(path)
            .map_err(|e| format!("failed to read {}: {e}", path.display()))?,
        None => {
            let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_string());
            let output = Command::new(&cargo)
                .args([
                    "metadata",
                    "--format-version",
                    "1",
                    "--locked",
                    "--manifest-path",
                ])
                .arg(&args.manifest_path)
                .output()
                .map_err(|e| format!("failed to run `{cargo} metadata`: {e}"))?;
            if !output.status.success() {
                return Err(format!(
                    "`{cargo} metadata` failed:\n{}",
                    String::from_utf8_lossy(&output.stderr)
                ));
            }
            String::from_utf8(output.stdout)
                .map_err(|e| format!("`cargo metadata` output was not UTF-8: {e}"))?
        }
    };
    serde_json::from_str(&text).map_err(|e| format!("failed to parse cargo metadata JSON: {e}"))
}

fn default_target() -> String {
    let built = env!("COMFYC_BUILD_TARGET");
    if !built.is_empty() {
        return built.to_string();
    }
    // Fallback: ask rustc for the host triple.
    if let Ok(output) = Command::new("rustc").args(["-vV"]).output() {
        let text = String::from_utf8_lossy(&output.stdout);
        for line in text.lines() {
            if let Some(host) = line.strip_prefix("host: ") {
                return host.trim().to_string();
            }
        }
    }
    "x86_64-unknown-linux-gnu".to_string()
}

fn run() -> Result<i32, String> {
    let args = parse_args()?;
    let target = args.target.clone().unwrap_or_else(default_target);
    let meta = load_metadata(&args)?;

    let components = collect(
        &meta,
        &Options {
            target: target.clone(),
            include_build_deps: args.include_build_deps,
            roots: args.packages.clone(),
        },
    )?;

    std::fs::create_dir_all(&args.out_dir)
        .map_err(|e| format!("failed to create {}: {e}", args.out_dir.display()))?;

    let write = |name: &str, content: &str| -> Result<(), String> {
        let path = args.out_dir.join(name);
        std::fs::write(&path, content)
            .map_err(|e| format!("failed to write {}: {e}", path.display()))?;
        Ok(())
    };
    write(
        "THIRD_PARTY_LICENSES.txt",
        &render_text_notice(&components, &target),
    )?;
    write(
        "licenses.json",
        &render_json_manifest(&components, &target)?,
    )?;
    write("sbom.cyclonedx.json", &render_cyclonedx(&components)?)?;

    let mut violations = 0usize;
    for c in &components {
        if c.license_expression.is_none() || !c.license_text_found() {
            violations += 1;
            eprintln!(
                "warning: {} {} has no license expression in metadata or no license text file found",
                c.name, c.version
            );
        }
    }
    println!(
        "collected {} third-party components for target {target} -> {} \
         (THIRD_PARTY_LICENSES.txt, licenses.json, sbom.cyclonedx.json)",
        components.len(),
        args.out_dir.display()
    );

    if args.strict && violations > 0 {
        eprintln!("error: --strict: {violations} component(s) lack a license expression or text");
        return Ok(2);
    }
    Ok(0)
}

fn main() {
    match run() {
        Ok(code) => std::process::exit(code),
        Err(e) => {
            eprintln!("error: {e}");
            std::process::exit(1);
        }
    }
}
