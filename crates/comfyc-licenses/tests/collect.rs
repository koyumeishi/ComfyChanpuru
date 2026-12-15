//! Integration tests for `comfyc_licenses::collect` / renderers using a
//! synthetic `cargo metadata` graph and fake package directories on disk.

use std::path::{Path, PathBuf};

use comfyc_licenses::{
    collect, render_cyclonedx, render_json_manifest, render_text_notice, Metadata, Options,
};

fn temp_root(tag: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    std::env::temp_dir().join(format!(
        "comfyc-licenses-test-{}-{nanos}-{tag}",
        std::process::id()
    ))
}

fn write_file(path: &Path, content: &str) {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).unwrap();
    }
    std::fs::write(path, content).unwrap();
}

/// Build a fake workspace:
///
/// ```text
/// rootapp (workspace) ─ normal ─► alpha ─ cfg(windows) ─► zeta
///                     ├ normal ─► beta      (cfg(target_os = "windows"))
///                     ├ dev ────► gamma
///                     ├ build ──► delta
///                     └ normal ─► epsilon   (license_file = "COPYRIGHT")
/// otherapp (workspace) ─ normal ─► gamma
/// ```
///
/// Returns `(metadata, temp_root)`.
fn fixture(tag: &str) -> (Metadata, PathBuf) {
    let root = temp_root(tag);
    let pkg_dir = |rel: &str| root.join("pkgs").join(rel);

    // Workspace roots.
    write_file(&root.join("rootapp/Cargo.toml"), "");
    write_file(&root.join("otherapp/Cargo.toml"), "");
    write_file(&root.join("rootapp/LICENSE"), "MIT rootapp\n");

    // External packages with license texts.
    write_file(&pkg_dir("alpha-1.0.0/Cargo.toml"), "");
    write_file(&pkg_dir("alpha-1.0.0/LICENSE-MIT"), "MIT alpha text\n");
    write_file(
        &pkg_dir("alpha-1.0.0/LICENSE-APACHE"),
        "Apache alpha text\n",
    );

    write_file(&pkg_dir("beta-2.0.0/Cargo.toml"), "");
    write_file(&pkg_dir("beta-2.0.0/LICENSE"), "Beta license text\n");

    write_file(&pkg_dir("gamma-0.1.0/Cargo.toml"), "");
    write_file(&pkg_dir("gamma-0.1.0/LICENSE"), "Gamma license text\n");

    write_file(&pkg_dir("delta-0.1.0/Cargo.toml"), "");
    write_file(&pkg_dir("delta-0.1.0/LICENSE"), "Delta license text\n");

    write_file(&pkg_dir("epsilon-0.1.0/Cargo.toml"), "");
    write_file(
        &pkg_dir("epsilon-0.1.0/COPYRIGHT"),
        "Epsilon copyright text\n",
    );

    write_file(&pkg_dir("zeta-0.1.0/Cargo.toml"), "");
    write_file(&pkg_dir("zeta-0.1.0/LICENSE"), "Zeta license text\n");

    let manifest = |rel: &str| {
        root.join("pkgs")
            .join(rel)
            .join("Cargo.toml")
            .to_string_lossy()
            .into_owned()
    };
    let root_manifest = root
        .join("rootapp/Cargo.toml")
        .to_string_lossy()
        .into_owned();
    let other_manifest = root
        .join("otherapp/Cargo.toml")
        .to_string_lossy()
        .into_owned();
    let registry = "registry+https://github.com/rust-lang/crates.io-index";

    let json = serde_json::json!({
        "packages": [
            {"name": "rootapp", "version": "0.1.0", "id": "rootapp-0.1.0",
             "license": "MIT", "license_file": null, "authors": [], "repository": null,
             "source": null, "checksum": null, "manifest_path": root_manifest},
            {"name": "otherapp", "version": "0.1.0", "id": "otherapp-0.1.0",
             "license": "MIT", "license_file": null, "authors": [], "repository": null,
             "source": null, "checksum": null, "manifest_path": other_manifest},
            {"name": "alpha", "version": "1.0.0", "id": "alpha-1.0.0",
             "license": "MIT OR Apache-2.0", "license_file": null,
             "authors": ["A U Thor"], "repository": "https://example.invalid/alpha",
             "source": registry, "checksum": "aaaa", "manifest_path": manifest("alpha-1.0.0")},
            {"name": "beta", "version": "2.0.0", "id": "beta-2.0.0",
             "license": "MIT", "license_file": null, "authors": [],
             "repository": "https://example.invalid/beta",
             "source": registry, "checksum": null, "manifest_path": manifest("beta-2.0.0")},
            {"name": "gamma", "version": "0.1.0", "id": "gamma-0.1.0",
             "license": "MIT", "license_file": null, "authors": [], "repository": null,
             "source": registry, "checksum": null, "manifest_path": manifest("gamma-0.1.0")},
            {"name": "delta", "version": "0.1.0", "id": "delta-0.1.0",
             "license": "MIT", "license_file": null, "authors": [], "repository": null,
             "source": registry, "checksum": null, "manifest_path": manifest("delta-0.1.0")},
            {"name": "epsilon", "version": "0.1.0", "id": "epsilon-0.1.0",
             "license": null, "license_file": "COPYRIGHT", "authors": [], "repository": null,
             "source": registry, "checksum": null, "manifest_path": manifest("epsilon-0.1.0")},
            {"name": "zeta", "version": "0.1.0", "id": "zeta-0.1.0",
             "license": "MIT", "license_file": null, "authors": [], "repository": null,
             "source": registry, "checksum": null, "manifest_path": manifest("zeta-0.1.0")},
        ],
        "workspace_members": ["rootapp-0.1.0", "otherapp-0.1.0"],
        "resolve": {
            "nodes": [
                {"id": "rootapp-0.1.0", "deps": [
                    {"pkg": "alpha-1.0.0", "dep_kinds": [{"kind": null, "target": null}]},
                    {"pkg": "beta-2.0.0", "dep_kinds": [{"kind": null, "target": "cfg(target_os = \"windows\")"}]},
                    {"pkg": "gamma-0.1.0", "dep_kinds": [{"kind": "dev", "target": null}]},
                    {"pkg": "delta-0.1.0", "dep_kinds": [{"kind": "build", "target": null}]},
                    {"pkg": "epsilon-0.1.0", "dep_kinds": [{"kind": null, "target": null}]},
                ]},
                {"id": "otherapp-0.1.0", "deps": [
                    {"pkg": "gamma-0.1.0", "dep_kinds": [{"kind": null, "target": null}]},
                ]},
                {"id": "alpha-1.0.0", "deps": [
                    {"pkg": "zeta-0.1.0", "dep_kinds": [{"kind": null, "target": "cfg(windows)"}]},
                ]},
                {"id": "beta-2.0.0", "deps": []},
                {"id": "gamma-0.1.0", "deps": []},
                {"id": "delta-0.1.0", "deps": []},
                {"id": "epsilon-0.1.0", "deps": []},
                {"id": "zeta-0.1.0", "deps": []},
            ]
        }
    });

    let meta: Metadata = serde_json::from_value(json).unwrap();
    (meta, root)
}

fn names(components: &[comfyc_licenses::Component]) -> Vec<&str> {
    components.iter().map(|c| c.name.as_str()).collect()
}

fn opts(target: &str) -> Options {
    Options {
        target: target.to_string(),
        include_build_deps: false,
        roots: None,
    }
}

#[test]
fn windows_collects_windows_only_and_normal_deps() {
    let (meta, root) = fixture("windows");
    let components = collect(&meta, &opts("x86_64-pc-windows-msvc")).unwrap();
    // alpha (normal), beta (cfg windows), epsilon (normal, license_file),
    // zeta (cfg(windows) via alpha), gamma (normal via otherapp).
    // delta is build-only -> excluded.
    assert_eq!(
        names(&components),
        ["alpha", "beta", "epsilon", "gamma", "zeta"]
    );

    let alpha = &components[0];
    assert_eq!(
        alpha.license_expression.as_deref(),
        Some("MIT OR Apache-2.0")
    );
    let files: Vec<&str> = alpha
        .license_texts
        .iter()
        .map(|(f, _)| f.as_str())
        .collect();
    assert_eq!(files, ["LICENSE-APACHE", "LICENSE-MIT"]);
    assert_eq!(alpha.purl(), "pkg:cargo/alpha@1.0.0");

    let epsilon = components.iter().find(|c| c.name == "epsilon").unwrap();
    assert_eq!(epsilon.license_texts.len(), 1);
    assert_eq!(epsilon.license_texts[0].0, "COPYRIGHT");
    assert!(epsilon.license_texts[0]
        .1
        .contains("Epsilon copyright text"));

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn linux_excludes_windows_only_deps_and_dev_deps() {
    let (meta, root) = fixture("linux");
    let components = collect(&meta, &opts("x86_64-unknown-linux-gnu")).unwrap();
    // beta/zeta are windows-only; gamma reaches via otherapp as a normal dep.
    assert_eq!(names(&components), ["alpha", "epsilon", "gamma"]);

    // Restricting roots to rootapp drops gamma (dev-only from rootapp).
    let rooted = collect(
        &meta,
        &Options {
            roots: Some(vec!["rootapp".to_string()]),
            ..opts("x86_64-unknown-linux-gnu")
        },
    )
    .unwrap();
    assert_eq!(names(&rooted), ["alpha", "epsilon"]);

    // Build deps are opt-in.
    let with_build = collect(
        &meta,
        &Options {
            include_build_deps: true,
            ..opts("x86_64-unknown-linux-gnu")
        },
    )
    .unwrap();
    assert_eq!(names(&with_build), ["alpha", "delta", "epsilon", "gamma"]);

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn renderers_produce_expected_documents() {
    let (meta, root) = fixture("render");
    let components = collect(&meta, &opts("x86_64-pc-windows-msvc")).unwrap();

    let txt = render_text_notice(&components, "x86_64-pc-windows-msvc");
    assert!(txt.contains("ComfyChanpuru third-party license notices"));
    assert!(txt.contains("alpha 1.0.0"));
    assert!(txt.contains("MIT alpha text"));
    assert!(txt.contains("Apache alpha text"));
    assert!(txt.contains("Epsilon copyright text"));

    let manifest: serde_json::Value =
        serde_json::from_str(&render_json_manifest(&components, "x86_64-pc-windows-msvc").unwrap())
            .unwrap();
    assert_eq!(manifest["target"], "x86_64-pc-windows-msvc");
    assert_eq!(manifest["component_count"], 5);
    let alpha = &manifest["components"][0];
    assert_eq!(alpha["name"], "alpha");
    assert_eq!(alpha["purl"], "pkg:cargo/alpha@1.0.0");
    assert_eq!(
        alpha["license_files"],
        serde_json::json!(["LICENSE-APACHE", "LICENSE-MIT"])
    );

    let sbom: serde_json::Value =
        serde_json::from_str(&render_cyclonedx(&components).unwrap()).unwrap();
    assert_eq!(sbom["bomFormat"], "CycloneDX");
    assert_eq!(sbom["specVersion"], "1.5");
    assert_eq!(sbom["components"][0]["name"], "alpha");
    assert_eq!(
        sbom["components"][0]["licenses"][0]["expression"],
        "MIT OR Apache-2.0"
    );

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn unknown_root_package_is_an_error() {
    let (meta, root) = fixture("badroot");
    let err = collect(
        &meta,
        &Options {
            roots: Some(vec!["nosuchpkg".to_string()]),
            ..opts("x86_64-pc-windows-msvc")
        },
    )
    .unwrap_err();
    assert!(err.contains("nosuchpkg"), "unexpected error: {err}");
    let _ = std::fs::remove_dir_all(&root);
}
