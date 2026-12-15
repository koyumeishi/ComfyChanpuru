//! Collect third-party license notices from `cargo metadata` for binary distribution.
//!
//! Given a resolved dependency graph, this crate computes the set of external
//! packages reachable from the workspace binaries for a target triple
//! (normal dependencies only by default; `dev` dependencies are always
//! excluded because they never reach a shipped binary), discovers each
//! package's license text files in its published source archive, and renders:
//!
//! * `THIRD_PARTY_LICENSES.txt` — human-readable notices with full texts,
//! * `licenses.json` — machine-readable manifest,
//! * `sbom.cyclonedx.json` — CycloneDX 1.5 SBOM.
//!
//! Target filtering evaluates the `cfg(...)` expressions recorded in
//! `cargo metadata` against a small facts table derived from the target
//! triple. Unknown cfg keys evaluate to `true` (over-include) so that a
//! license obligation is never silently missed because of an unrecognised
//! predicate.

use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};

// ---------------------------------------------------------------------------
// `cargo metadata --format-version 1` shapes (only the fields we consume)
// ---------------------------------------------------------------------------

#[derive(Debug, Deserialize)]
pub struct Metadata {
    pub packages: Vec<Package>,
    #[serde(default)]
    pub workspace_members: Vec<String>,
    pub resolve: Option<Resolve>,
}

#[derive(Debug, Deserialize)]
pub struct Package {
    pub name: String,
    pub version: String,
    pub id: String,
    #[serde(default)]
    pub license: Option<String>,
    #[serde(default)]
    pub license_file: Option<String>,
    #[serde(default)]
    pub authors: Vec<String>,
    #[serde(default)]
    pub repository: Option<String>,
    #[serde(default)]
    pub source: Option<String>,
    #[serde(default)]
    pub checksum: Option<String>,
    pub manifest_path: String,
}

#[derive(Debug, Deserialize)]
pub struct Resolve {
    pub nodes: Vec<Node>,
}

#[derive(Debug, Deserialize)]
pub struct Node {
    pub id: String,
    #[serde(default)]
    pub deps: Vec<NodeDep>,
}

#[derive(Debug, Deserialize)]
pub struct NodeDep {
    pub pkg: String,
    #[serde(default)]
    pub dep_kinds: Vec<DepKind>,
}

#[derive(Debug, Deserialize)]
pub struct DepKind {
    #[serde(default)]
    pub kind: Option<String>,
    #[serde(default)]
    pub target: Option<String>,
}

// ---------------------------------------------------------------------------
// Collection
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct Options {
    /// Target triple to filter `cfg(...)`-gated dependencies for.
    pub target: String,
    /// Also traverse `build`-dependencies (default: normal deps only).
    pub include_build_deps: bool,
    /// Root package names (workspace members). `None` = all workspace members.
    pub roots: Option<Vec<String>>,
}

/// One external package that will be linked into a shipped binary.
#[derive(Debug, Clone, PartialEq)]
pub struct Component {
    pub name: String,
    pub version: String,
    pub license_expression: Option<String>,
    pub repository: Option<String>,
    pub authors: Vec<String>,
    pub source: Option<String>,
    pub checksum: Option<String>,
    /// `(file name, license text)` pairs discovered in the package directory,
    /// with line endings normalised to LF.
    pub license_texts: Vec<(String, String)>,
}

impl Component {
    pub fn license_text_found(&self) -> bool {
        !self.license_texts.is_empty()
    }

    /// Package URL (`pkg:cargo/<name>@<version>`).
    pub fn purl(&self) -> String {
        format!("pkg:cargo/{}@{}", self.name, self.version)
    }
}

/// Compute the external packages reachable from the workspace roots for
/// `opts.target`, reading their license texts from disk.
pub fn collect(meta: &Metadata, opts: &Options) -> Result<Vec<Component>, String> {
    let resolve = meta.resolve.as_ref().ok_or_else(|| {
        "cargo metadata returned no resolve graph (was --no-deps used?)".to_string()
    })?;

    let packages_by_id: HashMap<&str, &Package> =
        meta.packages.iter().map(|p| (p.id.as_str(), p)).collect();
    let nodes_by_id: HashMap<&str, &Node> =
        resolve.nodes.iter().map(|n| (n.id.as_str(), n)).collect();

    // Resolve root package ids.
    let root_ids: Vec<String> = match &opts.roots {
        Some(names) => {
            let mut ids = Vec::new();
            for name in names {
                match meta
                    .packages
                    .iter()
                    .find(|p| &p.name == name && meta.workspace_members.contains(&p.id))
                {
                    Some(p) => ids.push(p.id.clone()),
                    None => {
                        return Err(format!(
                            "root package '{name}' is not a workspace member (members: {})",
                            meta.packages
                                .iter()
                                .filter(|p| meta.workspace_members.contains(&p.id))
                                .map(|p| p.name.as_str())
                                .collect::<Vec<_>>()
                                .join(", ")
                        ));
                    }
                }
            }
            ids
        }
        None => meta.workspace_members.clone(),
    };
    if root_ids.is_empty() {
        return Err("no workspace members found in cargo metadata".to_string());
    }

    let facts = cfg_expr::TargetFacts::parse_triple(&opts.target);

    // Breadth-first traversal over normal (and optionally build) edges whose
    // target predicate matches the requested triple.
    let mut visited: HashSet<&str> = HashSet::new();
    let mut queue: VecDeque<&str> = VecDeque::new();
    for id in &root_ids {
        if visited.insert(id.as_str()) {
            queue.push_back(id.as_str());
        }
    }
    while let Some(id) = queue.pop_front() {
        let Some(node) = nodes_by_id.get(id) else {
            continue;
        };
        for dep in &node.deps {
            if !edge_included(dep, &facts, opts.include_build_deps) {
                continue;
            }
            if visited.insert(dep.pkg.as_str()) {
                queue.push_back(dep.pkg.as_str());
            }
        }
    }

    let mut components: Vec<Component> = visited
        .iter()
        .filter_map(|id| packages_by_id.get(id).copied())
        .filter(|p| p.source.is_some()) // external packages only
        .map(|p| Component {
            name: p.name.clone(),
            version: p.version.clone(),
            license_expression: p.license.clone(),
            repository: p.repository.clone(),
            authors: p.authors.clone(),
            source: p.source.clone(),
            checksum: p.checksum.clone(),
            license_texts: license_texts_for(p),
        })
        .collect();
    components.sort_by(|a, b| {
        (a.name.as_str(), a.version.as_str()).cmp(&(b.name.as_str(), b.version.as_str()))
    });
    Ok(components)
}

/// Whether a dependency edge should be followed for this target.
fn edge_included(dep: &NodeDep, facts: &cfg_expr::TargetFacts, include_build: bool) -> bool {
    // No dep_kinds recorded: treat as a normal, all-targets dependency.
    if dep.dep_kinds.is_empty() {
        return true;
    }
    dep.dep_kinds.iter().any(|k| {
        let kind_ok = match k.kind.as_deref() {
            None => true,
            Some("build") => include_build,
            Some(_) => false, // "dev" and anything else never ships
        };
        kind_ok && cfg_expr::target_matches(k.target.as_deref(), facts)
    })
}

/// Discover license text files in a package's published source directory.
fn license_texts_for(pkg: &Package) -> Vec<(String, String)> {
    let Some(dir) = Path::new(&pkg.manifest_path).parent() else {
        return Vec::new();
    };

    let mut names: BTreeSet<String> = BTreeSet::new();
    if let Some(file) = &pkg.license_file {
        let p = Path::new(file);
        let display = p
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| file.clone());
        names.insert(display);
    }
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let Some(name) = path.file_name().map(|s| s.to_string_lossy().into_owned()) else {
                continue;
            };
            let upper = name.to_ascii_uppercase();
            if upper.contains("LICENSE")
                || upper.contains("LICENCE")
                || upper.starts_with("COPYING")
                || upper.starts_with("NOTICE")
            {
                names.insert(name);
            }
        }
    }

    let mut texts = Vec::new();
    for name in names {
        let path: PathBuf = if Path::new(&name).is_absolute() {
            PathBuf::from(&name)
        } else {
            dir.join(&name)
        };
        if let Ok(bytes) = std::fs::read(&path) {
            let text = String::from_utf8_lossy(&bytes)
                .replace("\r\n", "\n")
                .replace('\r', "\n");
            texts.push((name, text.trim_end().to_string()));
        }
    }
    texts
}

// ---------------------------------------------------------------------------
// Rendering
// ---------------------------------------------------------------------------

const SEPARATOR: &str =
    "------------------------------------------------------------------------------";

/// Render the human-readable `THIRD_PARTY_LICENSES.txt` (with full texts).
pub fn render_text_notice(components: &[Component], target: &str) -> String {
    let mut out = String::new();
    out.push_str("ComfyChanpuru third-party license notices\n");
    out.push_str("=========================================\n\n");
    out.push_str(&format!(
        "Generated by comfyc-licenses from `cargo metadata` (locked).\n"
    ));
    out.push_str(&format!("Target: {target}\n"));
    out.push_str(&format!("Components: {}\n\n", components.len()));
    out.push_str(
        "ComfyChanpuru itself is distributed under the MIT License (see the\n\
         bundled LICENSE file). The components below are included in the\n\
         binaries under their own licenses; their license texts are reproduced\n\
         verbatim in this file.\n",
    );

    for c in components {
        out.push_str(&format!("\n{SEPARATOR}\n"));
        out.push_str(&format!("{} {}\n", c.name, c.version));
        if let Some(expr) = &c.license_expression {
            out.push_str(&format!("  License: {expr}\n"));
        }
        if let Some(repo) = &c.repository {
            out.push_str(&format!("  Repository: {repo}\n"));
        }
        if !c.authors.is_empty() {
            out.push_str(&format!("  Authors: {}\n", c.authors.join(", ")));
        }
        if c.license_texts.is_empty() {
            out.push_str(&format!("  Package-URL: {}\n", c.purl()));
            out.push_str(
                "  (No license text file was found in the published package archive;\n\
                 \x20  see the repository URL above.)\n",
            );
            continue;
        }
        for (file, text) in &c.license_texts {
            out.push_str(&format!("  --- {file} ---\n"));
            for line in text.lines() {
                out.push_str("  ");
                out.push_str(line);
                out.push('\n');
            }
            out.push_str(&format!("  --- end {file} ---\n"));
        }
    }
    out.push_str(&format!("\n{SEPARATOR}\n"));
    out.push_str("End of third-party license notices.\n");
    out
}

#[derive(Serialize)]
struct Manifest<'a> {
    generated_by: &'a str,
    target: &'a str,
    component_count: usize,
    components: Vec<ManifestComponent>,
}

#[derive(Serialize)]
struct ManifestComponent {
    name: String,
    version: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    license_expression: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    repository: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    authors: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    source: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    checksum: Option<String>,
    purl: String,
    license_files: Vec<String>,
    license_text_found: bool,
}

/// Render the machine-readable `licenses.json` manifest.
pub fn render_json_manifest(components: &[Component], target: &str) -> Result<String, String> {
    let manifest = Manifest {
        generated_by: "comfyc-licenses",
        target,
        component_count: components.len(),
        components: components
            .iter()
            .map(|c| ManifestComponent {
                name: c.name.clone(),
                version: c.version.clone(),
                license_expression: c.license_expression.clone(),
                repository: c.repository.clone(),
                authors: c.authors.clone(),
                source: c.source.clone(),
                checksum: c.checksum.clone(),
                purl: c.purl(),
                license_files: c.license_texts.iter().map(|(f, _)| f.clone()).collect(),
                license_text_found: c.license_text_found(),
            })
            .collect(),
    };
    serde_json::to_string_pretty(&manifest)
        .map_err(|e| format!("failed to serialise licenses.json: {e}"))
}

// --- CycloneDX 1.5 SBOM ----------------------------------------------------

#[derive(Serialize)]
struct Bom<'a> {
    #[serde(rename = "bomFormat")]
    bom_format: &'a str,
    #[serde(rename = "specVersion")]
    spec_version: &'a str,
    version: u32,
    metadata: BomMetadata,
    components: Vec<BomComponent>,
}

#[derive(Serialize)]
struct BomMetadata {
    tools: Vec<BomTool>,
}

#[derive(Serialize)]
struct BomTool {
    vendor: String,
    name: String,
    version: String,
}

#[derive(Serialize)]
struct BomComponent {
    #[serde(rename = "type")]
    type_: &'static str,
    name: String,
    version: String,
    purl: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    licenses: Option<Vec<BomLicense>>,
}

#[derive(Serialize)]
struct BomLicense {
    expression: String,
}

/// Render a CycloneDX 1.5 SBOM (`sbom.cyclonedx.json`).
pub fn render_cyclonedx(components: &[Component]) -> Result<String, String> {
    let bom = Bom {
        bom_format: "CycloneDX",
        spec_version: "1.5",
        version: 1,
        metadata: BomMetadata {
            tools: vec![BomTool {
                vendor: "ComfyChanpuru".to_string(),
                name: "comfyc-licenses".to_string(),
                version: env!("CARGO_PKG_VERSION").to_string(),
            }],
        },
        components: components
            .iter()
            .map(|c| BomComponent {
                type_: "library",
                name: c.name.clone(),
                version: c.version.clone(),
                purl: c.purl(),
                licenses: c.license_expression.as_ref().map(|expr| {
                    vec![BomLicense {
                        // SPDX permits "MIT OR Apache-2.0"; crates.io also
                        // records the legacy slash form ("MIT/Apache-2.0").
                        expression: expr.replace('/', " OR "),
                    }]
                }),
            })
            .collect(),
    };
    serde_json::to_string_pretty(&bom).map_err(|e| format!("failed to serialise SBOM: {e}"))
}

// ---------------------------------------------------------------------------
// cfg(...) evaluation against a target triple
// ---------------------------------------------------------------------------

pub mod cfg_expr {
    /// Facts about a target triple used to evaluate `cfg(...)` predicates.
    #[derive(Debug, Clone, PartialEq)]
    pub struct TargetFacts {
        pub triple: String,
        pub arch: String,
        pub vendor: String,
        pub os: String,
        pub env: String,
        pub families: Vec<String>,
        pub pointer_width: String,
        pub endian: String,
    }

    impl TargetFacts {
        /// Derive facts from a target triple such as
        /// `x86_64-pc-windows-msvc`, `x86_64-unknown-linux-gnu` or
        /// `aarch64-apple-darwin`. Unknown triples get a best-effort parse.
        pub fn parse_triple(triple: &str) -> Self {
            let parts: Vec<&str> = triple.split('-').collect();
            let arch = parts.first().copied().unwrap_or("").to_string();
            let vendor = parts.get(1).copied().unwrap_or("").to_string();

            let os = if triple.contains("-windows") || triple.ends_with("-windows") {
                "windows".to_string()
            } else if triple.contains("linux") {
                "linux".to_string()
            } else if triple.contains("darwin") {
                "macos".to_string()
            } else if triple.contains("android") {
                "android".to_string()
            } else if triple.contains("ios") {
                "ios".to_string()
            } else if triple.contains("wasi") {
                "wasi".to_string()
            } else if triple.contains("redox") {
                "redox".to_string()
            } else if triple.contains("freebsd") {
                "freebsd".to_string()
            } else if triple.contains("netbsd") {
                "netbsd".to_string()
            } else if triple.contains("openbsd") {
                "openbsd".to_string()
            } else if triple.contains("solaris") {
                "solaris".to_string()
            } else if triple.contains("illumos") {
                "illumos".to_string()
            } else if triple.contains("emscripten") {
                "emscripten".to_string()
            } else if triple.contains("haiku") {
                "haiku".to_string()
            } else {
                parts.get(2).copied().unwrap_or("").to_string()
            };

            let env = if parts.len() >= 4 {
                parts[3..].join("-")
            } else {
                String::new()
            };

            let families: Vec<String> = if os == "windows" {
                vec!["windows".to_string()]
            } else if arch.starts_with("wasm") || os == "wasi" {
                vec!["wasm".to_string()]
            } else {
                vec!["unix".to_string()]
            };

            let pointer_width = if arch.starts_with("x86_64")
                || arch.starts_with("aarch64")
                || arch.starts_with("powerpc64")
                || arch.starts_with("riscv64")
                || arch.starts_with("s390x")
                || arch.starts_with("loongarch64")
                || arch.starts_with("mips64")
                || arch.starts_with("sparc64")
            {
                "64".to_string()
            } else {
                "32".to_string()
            };

            let endian = if arch.starts_with("s390x")
                || arch.starts_with("sparc")
                || arch.starts_with("powerpc")
                || arch == "mips"
                || arch == "mips32"
            {
                "big".to_string()
            } else {
                "little".to_string()
            };

            TargetFacts {
                triple: triple.to_string(),
                arch,
                vendor,
                os,
                env,
                families,
                pointer_width,
                endian,
            }
        }

        fn flag_value(&self, flag: &str) -> bool {
            match flag {
                "windows" => self.os == "windows",
                "unix" => self.families.iter().any(|f| f == "unix"),
                "wasm" => self.families.iter().any(|f| f == "wasm"),
                // Unknown flags: over-include (never drop a license notice
                // because of a predicate we do not understand).
                _ => true,
            }
        }

        fn key_value(&self, key: &str, value: &str) -> bool {
            match key {
                "target_arch" => self.arch == value,
                "target_os" => self.os == value,
                "target_env" => self.env == value,
                "target_vendor" => self.vendor == value,
                "target_family" => self.families.iter().any(|f| f == value),
                "target_pointer_width" => self.pointer_width == value,
                "target_endian" => self.endian == value,
                // Unknown keys (feature, target_feature, ...): over-include.
                _ => true,
            }
        }
    }

    /// Does a `dep_kinds[].target` entry match these facts?
    ///
    /// `None` matches everything; `cfg(...)` expressions are evaluated;
    /// any other string is a literal triple name.
    pub fn target_matches(target: Option<&str>, facts: &TargetFacts) -> bool {
        let Some(target) = target else {
            return true;
        };
        let t = target.trim();
        if t == facts.triple {
            return true;
        }
        if let Some(inner) = t.strip_prefix("cfg(").and_then(|s| s.strip_suffix(')')) {
            return eval_cfg(inner, facts);
        }
        // A literal triple that is not ours.
        false
    }

    #[derive(Debug, PartialEq)]
    enum Expr {
        All(Vec<Expr>),
        Any(Vec<Expr>),
        Not(Box<Expr>),
        Flag(String),
        KeyValue(String, String),
    }

    fn eval_cfg(input: &str, facts: &TargetFacts) -> bool {
        let mut parser = Parser {
            chars: input.chars().collect(),
            pos: 0,
        };
        match parser.parse_expr() {
            Some(expr) => eval_expr(&expr, facts),
            // Unparseable predicate: over-include rather than drop notices.
            None => true,
        }
    }

    fn eval_expr(expr: &Expr, facts: &TargetFacts) -> bool {
        match expr {
            Expr::All(list) => list.iter().all(|e| eval_expr(e, facts)),
            Expr::Any(list) => list.iter().any(|e| eval_expr(e, facts)),
            Expr::Not(inner) => !eval_expr(inner, facts),
            Expr::Flag(flag) => facts.flag_value(flag),
            Expr::KeyValue(key, value) => facts.key_value(key, value),
        }
    }

    struct Parser {
        chars: Vec<char>,
        pos: usize,
    }

    impl Parser {
        fn peek(&self) -> Option<char> {
            self.chars.get(self.pos).copied()
        }

        fn skip_ws(&mut self) {
            while matches!(self.peek(), Some(c) if c.is_whitespace()) {
                self.pos += 1;
            }
        }

        fn expect(&mut self, c: char) -> bool {
            self.skip_ws();
            if self.peek() == Some(c) {
                self.pos += 1;
                true
            } else {
                false
            }
        }

        fn parse_ident(&mut self) -> Option<String> {
            self.skip_ws();
            let start = self.pos;
            while matches!(self.peek(), Some(c) if c.is_ascii_alphanumeric() || c == '_' || c == '-')
            {
                self.pos += 1;
            }
            if self.pos == start {
                None
            } else {
                Some(self.chars[start..self.pos].iter().collect())
            }
        }

        fn parse_value(&mut self) -> Option<String> {
            self.skip_ws();
            if self.peek() == Some('"') {
                self.pos += 1;
                let start = self.pos;
                while matches!(self.peek(), Some(c) if c != '"') {
                    self.pos += 1;
                }
                let value: String = self.chars[start..self.pos].iter().collect();
                if self.peek() == Some('"') {
                    self.pos += 1;
                }
                Some(value)
            } else {
                self.parse_ident()
            }
        }

        fn parse_expr(&mut self) -> Option<Expr> {
            let ident = self.parse_ident()?;
            match ident.as_str() {
                "all" | "any" => {
                    if !self.expect('(') {
                        return None;
                    }
                    let mut list = Vec::new();
                    loop {
                        self.skip_ws();
                        if self.peek() == Some(')') {
                            self.pos += 1;
                            break;
                        }
                        list.push(self.parse_expr()?);
                        self.skip_ws();
                        if self.peek() == Some(',') {
                            self.pos += 1;
                        }
                    }
                    Some(if ident == "all" {
                        Expr::All(list)
                    } else {
                        Expr::Any(list)
                    })
                }
                "not" => {
                    if !self.expect('(') {
                        return None;
                    }
                    let inner = self.parse_expr()?;
                    if !self.expect(')') {
                        return None;
                    }
                    Some(Expr::Not(Box::new(inner)))
                }
                _ => {
                    self.skip_ws();
                    if self.peek() == Some('=') {
                        self.pos += 1;
                        let value = self.parse_value()?;
                        Some(Expr::KeyValue(ident, value))
                    } else if self.peek() == Some('(')
                        && (ident == "target_has_atomic" || ident == "target_feature")
                    {
                        // e.g. target_feature = "sse2" is the usual form, but
                        // tolerate a call-like spelling by consuming it.
                        let mut depth = 0i32;
                        while let Some(c) = self.peek() {
                            self.pos += 1;
                            if c == '(' {
                                depth += 1;
                            } else if c == ')' {
                                depth -= 1;
                                if depth == 0 {
                                    break;
                                }
                            }
                        }
                        Some(Expr::KeyValue(ident, String::new()))
                    } else {
                        Some(Expr::Flag(ident))
                    }
                }
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        fn win() -> TargetFacts {
            TargetFacts::parse_triple("x86_64-pc-windows-msvc")
        }
        fn linux() -> TargetFacts {
            TargetFacts::parse_triple("x86_64-unknown-linux-gnu")
        }
        fn macos() -> TargetFacts {
            TargetFacts::parse_triple("aarch64-apple-darwin")
        }

        #[test]
        fn flag_windows_and_unix() {
            assert!(target_matches(Some("cfg(windows)"), &win()));
            assert!(!target_matches(Some("cfg(windows)"), &linux()));
            assert!(target_matches(Some("cfg(unix)"), &linux()));
            assert!(target_matches(Some("cfg(unix)"), &macos()));
            assert!(!target_matches(Some("cfg(unix)"), &win()));
        }

        #[test]
        fn key_value_predicates() {
            assert!(target_matches(Some("cfg(target_os = \"windows\")"), &win()));
            assert!(!target_matches(
                Some("cfg(target_os = \"windows\")"),
                &linux()
            ));
            assert!(target_matches(
                Some("cfg(target_family = \"unix\")"),
                &linux()
            ));
            assert!(!target_matches(
                Some("cfg(target_family = \"unix\")"),
                &win()
            ));
            assert!(target_matches(
                Some("cfg(target_pointer_width = \"64\")"),
                &win()
            ));
            assert!(target_matches(Some("cfg(target_env = \"msvc\")"), &win()));
            assert!(!target_matches(
                Some("cfg(target_env = \"msvc\")"),
                &TargetFacts::parse_triple("x86_64-pc-windows-gnu")
            ));
            assert!(target_matches(
                Some("cfg(target_arch = \"aarch64\")"),
                &macos()
            ));
        }

        #[test]
        fn combinators() {
            assert!(target_matches(
                Some("cfg(all(windows, target_pointer_width = \"64\"))"),
                &win()
            ));
            assert!(!target_matches(
                Some("cfg(all(windows, target_pointer_width = \"32\"))"),
                &win()
            ));
            assert!(target_matches(
                Some("cfg(any(target_os = \"macos\", target_os = \"linux\"))"),
                &linux()
            ));
            assert!(target_matches(Some("cfg(not(windows))"), &linux()));
            assert!(!target_matches(Some("cfg(not(windows))"), &win()));
            assert!(target_matches(
                Some("cfg(all(unix, not(any(target_os = \"android\", target_os = \"ios\"))))"),
                &linux()
            ));
        }

        #[test]
        fn none_and_literal_triples() {
            assert!(target_matches(None, &win()));
            assert!(target_matches(Some("x86_64-pc-windows-msvc"), &win()));
            assert!(!target_matches(Some("x86_64-pc-windows-msvc"), &linux()));
        }

        #[test]
        fn unknown_predicates_over_include() {
            assert!(target_matches(Some("cfg(feature = \"std\")"), &win()));
            assert!(target_matches(
                Some("cfg(target_feature = \"sse2\")"),
                &win()
            ));
        }
    }
}
