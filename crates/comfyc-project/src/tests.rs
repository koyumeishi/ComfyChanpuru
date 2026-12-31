use super::*;
use std::io::Write;

fn test_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("comfyc-project-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn write(dir: &Path, rel: &str, content: &str) -> PathBuf {
    let path = dir.join(rel);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).expect("create parent");
    }
    let mut f = std::fs::File::create(&path).expect("create file");
    f.write_all(content.as_bytes()).expect("write file");
    path
}

fn codes(project: &Project) -> Vec<String> {
    project
        .diagnostics
        .iter()
        .map(|d| d.diag.code.clone())
        .collect()
}

fn decl_names(project: &Project) -> Vec<String> {
    project
        .merged
        .items
        .iter()
        .filter_map(|i| match i {
            Item::Decl(d) => Some(d.name.clone()),
            _ => None,
        })
        .collect()
}

const IMAGE_OPS: &str = r#"use comfy.nodes as n;
fn clamp_factor(f: float) -> float {
    f
}
pub fn scale_by(img: Image, factor: float) -> Image {
    let f = clamp_factor(f = factor);
    n.ImageScaleBy(image = img, upscale_method = "nearest-exact", scale_by = f)
}
"#;

#[test]
fn sibling_and_transitive_imports_merge() {
    let dir = test_dir("transitive");
    write(&dir, "image_ops.chanpuru", IMAGE_OPS);
    write(
            &dir,
            "pipeline.chanpuru",
            "use comfy.nodes as n;\nuse image_ops as ops;\npub fn go(img: Image) -> Image {\n    ops.scale_by(img = img, factor = 2.0)\n}\n",
        );
    let entry = write(
            &dir,
            "app.chanpuru",
            "use comfy.nodes as n;\nuse pipeline as pipe;\npub graph app() -> Image {\n    let img = n.LoadImage(image = \"x.png\");\n    pipe.go(img = img.image)\n}\n",
        );
    let project = load_project(&entry, &[]).expect("load project");
    assert_eq!(project.files.len(), 3, "files: {:?}", codes(&project));
    assert!(
        project.diagnostics.is_empty(),
        "diags: {:?}",
        project.diagnostics
    );
    let names = decl_names(&project);
    // エントリは恒等名、ライブラリ側はモジュール接頭辞つきリネーム。
    assert!(names.contains(&"app".to_string()), "{names:?}");
    assert!(names.iter().any(|n| n.ends_with("scale_by")), "{names:?}");
    assert!(
        names.iter().any(|n| n.ends_with("clamp_factor")),
        "{names:?}"
    );
    assert!(names.iter().any(|n| n.ends_with("go")), "{names:?}");
    // ユーザー モジュールの use は合成に載らない。
    for item in &project.merged.items {
        if let Item::Use(u) = item {
            assert!(
                is_builtin_namespace(&u.path),
                "user use leaked: {:?}",
                u.path
            );
        }
    }
    // find_graph はエントリを優先する。
    assert_eq!(project.find_graph(None), Some((0, "app".to_string())));
}

#[test]
fn missing_module_is_ccp0204() {
    let dir = test_dir("missing");
    let entry = write(
            &dir,
            "app.chanpuru",
            "use comfy.nodes as n;\nuse nope as nope;\npub graph app() -> Image {\n    n.LoadImage(image = \"x.png\")\n}\n",
        );
    let project = load_project(&entry, &[]).expect("load project");
    let cs = codes(&project);
    assert!(cs.contains(&"CCP0204".to_string()), "{cs:?}");
    assert_eq!(project.diagnostics[0].file_index, 0);
}

#[test]
fn bare_builtin_namespaces_do_not_resolve_to_files() {
    // `use math;` / `use string;` は組み込み名前空間であり、
    // ファイル解決の対象にならない (CCP0204 にならない)。
    let dir = test_dir("bare-builtins");
    let entry = write(
            &dir,
            "app.chanpuru",
            "use comfy.nodes as n;\nuse math;\nuse string;\npub graph app() -> Image {\n    n.LoadImage(image = \"x.png\")\n}\n",
        );
    let project = load_project(&entry, &[]).expect("load project");
    assert_eq!(project.files.len(), 1, "files: {:?}", codes(&project));
    assert!(
        project.diagnostics.is_empty(),
        "diags: {:?}",
        project.diagnostics
    );
    assert!(is_builtin_namespace(&["math".to_owned()]));
    assert!(is_builtin_namespace(&["string".to_owned()]));
    assert!(is_builtin_path_str("math"));
    assert!(is_builtin_path_str("string"));
    assert!(!is_builtin_namespace(&[
        "math".to_owned(),
        "foo".to_owned()
    ]));
}

#[test]
fn include_str_embeds_text_relative_to_chanpuru_file() {
    // issue #62: `include_str("...")` は取り込み元の `.chanpuru` と同じ
    // ディレクトリ基準で解決され、文字列リテラルへ置き換わる。
    let dir = test_dir("include-str");
    write(&dir, "prompts/base.txt", "masterpiece, best quality\n");
    let entry = write(
        &dir,
        "app.chanpuru",
        "const PROMPT: str = include_str(\"prompts/base.txt\");\npub graph app() -> Image {\n    let p = PROMPT;\n    p\n}\n",
    );
    let project = load_project(&entry, &[]).expect("load project");
    assert!(
        project.diagnostics.is_empty(),
        "diags: {:?}",
        project.diagnostics
    );
    let c = project
        .merged
        .items
        .iter()
        .find_map(|i| match i {
            Item::Const(c) if c.name == "PROMPT" => Some(c),
            _ => None,
        })
        .expect("PROMPT const in merged file");
    assert_eq!(
        c.value.kind,
        ExprKind::Str("masterpiece, best quality\n".to_owned())
    );
}

#[test]
fn include_str_in_module_resolves_relative_to_that_module_file() {
    let dir = test_dir("include-str-module");
    write(&dir, "lib/prompts.txt", "from lib\n");
    write(
        &dir,
        "lib/ops.chanpuru",
        "pub const P: str = include_str(\"prompts.txt\");\n",
    );
    let entry = write(
        &dir,
        "app.chanpuru",
        "use lib.ops as ops;\nconst Q: str = ops.P;\npub graph app() -> Image {\n    Q\n}\n",
    );
    let project = load_project(&entry, &[]).expect("load project");
    assert!(
        project.diagnostics.is_empty(),
        "diags: {:?}",
        project.diagnostics
    );
    let c = project
        .merged
        .items
        .iter()
        .find_map(|i| match i {
            Item::Const(c) if c.name == "Q" => Some(c),
            _ => None,
        })
        .expect("Q const in merged file");
    assert_eq!(c.value.kind, ExprKind::Ident("__lib_ops__P".to_owned()));
}

#[test]
fn enum_decls_merge_and_variants_rewrite() {
    // issue #49: 他モジュールの `pub enum` は `lib.Enum.Variant` で参照できる。
    // 合成後はリネーム済み enum 名へのバリアント参照に書き換わる。
    let dir = test_dir("enum-mod");
    write(
        &dir,
        "lib.chanpuru",
        "pub enum Style { Pop, Anime }\nfn pick(s: Style) -> float {\n    1.0\n}\npub fn use_style() -> float {\n    pick(s = Style.Pop)\n}\n",
    );
    let entry = write(
        &dir,
        "app.chanpuru",
        "use lib as lib;\npub graph app() -> float {\n    lib.use_style() + if lib.Style.Pop == lib.Style.Anime { 1.0 } else { 0.0 }\n}\n",
    );
    let project = load_project(&entry, &[]).expect("load project");
    assert!(
        project.diagnostics.is_empty(),
        "diags: {:?}",
        project.diagnostics
    );
    // enum 宣言と fn が合成に含まれ、バリアント参照がリネーム済み名を指す。
    let has_enum = project.merged.items.iter().any(|i| matches!(
        i,
        Item::Enum(e) if e.name == "__lib__Style"
            && e.variants.iter().map(|(v, _)| v.as_str()).collect::<Vec<_>>() == ["Pop", "Anime"]
    ));
    assert!(
        has_enum,
        "renamed enum in merged: {:?}",
        decl_names(&project)
    );
    // `lib.Style.Pop` → `__lib__Style.Pop` (Field base の Ident がリネームされる)。
    let uses_renamed_variant = project.merged.items.iter().any(|i| match i {
        Item::Decl(d) => {
            format!("{:?}", d.body).contains("__lib__Style")
                && format!("{:?}", d.body).contains("Pop")
        }
        _ => false,
    });
    assert!(uses_renamed_variant);
}

#[test]
fn enum_visibility_and_missing_module_enum() {
    let dir = test_dir("enum-priv");
    write(
        &dir,
        "lib.chanpuru",
        "enum Hidden { A }\npub enum Open { A }\n",
    );
    let entry = write(
        &dir,
        "app.chanpuru",
        "use lib as lib;\nconst X: float = if lib.Hidden.A == lib.Hidden.A { 1.0 } else { 0.0 };\npub graph app() -> float {\n    X\n}\n",
    );
    let project = load_project(&entry, &[]).expect("load project");
    assert!(
        codes(&project).contains(&"CCP0205".to_owned()),
        "{:?}",
        project.diagnostics
    );
    // 無い enum への参照は CCP0202。
    let entry2 = write(
        &dir,
        "app2.chanpuru",
        "use lib as lib;\nconst Y: float = if lib.Nothing.A == lib.Nothing.A { 1.0 } else { 0.0 };\npub graph app2() -> float {\n    Y\n}\n",
    );
    let project = load_project(&entry2, &[]).expect("load project");
    assert!(
        codes(&project).contains(&"CCP0202".to_owned()),
        "{:?}",
        project.diagnostics
    );
    // pub な enum は通る。
    let entry3 = write(
        &dir,
        "app3.chanpuru",
        "use lib as lib;\nconst Z: float = if lib.Open.A == lib.Open.A { 1.0 } else { 0.0 };\npub graph app3() -> float {\n    Z\n}\n",
    );
    let project = load_project(&entry3, &[]).expect("load project");
    assert!(
        project.diagnostics.is_empty(),
        "diags: {:?}",
        project.diagnostics
    );
}

#[test]
fn include_str_missing_or_escaping_is_ccp0204() {
    let dir = test_dir("include-str-missing");
    write(&dir, "secret.txt", "secret\n");
    write(&dir, "sub/secret.txt", "in sub\n");
    // 存在しないファイル。
    let entry = write(
        &dir,
        "app.chanpuru",
        "const P: str = include_str(\"nope.txt\");\npub graph app() -> Image {\n    P\n}\n",
    );
    let project = load_project(&entry, &[]).expect("load project");
    assert!(
        codes(&project).iter().all(|c| c == "CCP0204"),
        "{:?}",
        project.diagnostics
    );
    // `..` で取り込み元ディレクトリの外へ抜けるパスは拒否する。
    let entry2 = write(
        &dir,
        "sub/app.chanpuru",
        "const P: str = include_str(\"../secret.txt\");\npub graph app() -> Image {\n    P\n}\n",
    );
    let project = load_project(&entry2, &[]).expect("load project");
    assert_eq!(codes(&project), vec!["CCP0204".to_owned()]);
    // 絶対パスも拒否する。
    let abs = dir.join("secret.txt").to_string_lossy().replace('\\', "/");
    let entry3 = write(
        &dir,
        "abs.chanpuru",
        &format!(
            "const P: str = include_str(\"{abs}\");\npub graph app() -> Image {{\n    P\n}}\n"
        ),
    );
    let project = load_project(&entry3, &[]).expect("load project");
    assert_eq!(codes(&project), vec!["CCP0204".to_owned()]);
}

#[test]
fn private_access_is_ccp0205_and_missing_export_is_ccp0202() {
    let dir = test_dir("visibility");
    write(&dir, "lib.chanpuru", IMAGE_OPS);
    let entry = write(
            &dir,
            "app.chanpuru",
            "use comfy.nodes as n;\nuse lib as lib;\npub graph app() -> Image {\n    let img = n.LoadImage(image = \"x.png\");\n    lib.clamp_factor(f = 1.0);\n    lib.no_such(f = 1.0)\n}\n",
        );
    let project = load_project(&entry, &[]).expect("load project");
    let cs = codes(&project);
    assert!(cs.contains(&"CCP0205".to_string()), "{cs:?}");
    assert!(cs.contains(&"CCP0202".to_string()), "{cs:?}");
    let msg = project
        .diagnostics
        .iter()
        .find(|d| d.diag.code == "CCP0202")
        .map(|d| d.diag.message.clone())
        .unwrap_or_default();
    assert!(msg.contains("scale_by"), "available pub listed: {msg}");
}

#[test]
fn lib_path_resolution() {
    let dir = test_dir("libpath");
    let libroot = dir.join("shared");
    write(
        &libroot,
        "shared_ops.chanpuru",
        "pub fn answer() -> int {\n    42\n}\n",
    );
    let entry = write(
        &dir,
        "app.chanpuru",
        "use shared_ops as ops;\npub graph app() -> int {\n    ops.answer()\n}\n",
    );
    // lib-path 無しでは解決できない。
    let proj = load_project(&entry, &[]).expect("load project");
    let cs = codes(&proj);
    assert!(cs.contains(&"CCP0204".to_string()), "{cs:?}");
    // lib-path を渡すと解決する。
    let proj = load_project(&entry, &[libroot]).expect("load project");
    assert!(proj.diagnostics.is_empty(), "diags: {:?}", proj.diagnostics);
    assert_eq!(proj.files.len(), 2);
}

#[test]
fn same_named_decls_in_two_libs_do_not_collide() {
    let dir = test_dir("collision");
    write(
        &dir,
        "a.chanpuru",
        "pub fn helper(x: int) -> int {\n    x\n}\n",
    );
    write(
        &dir,
        "b.chanpuru",
        "pub fn helper(x: int) -> int {\n    x + 1\n}\n",
    );
    let entry = write(
            &dir,
            "app.chanpuru",
            "use a as a;\nuse b as b;\npub fn both() -> int {\n    a.helper(x = 1)\n}\nfn unused() -> int {\n    b.helper(x = 2)\n}\n",
        );
    let project = load_project(&entry, &[]).expect("load project");
    assert!(
        project.diagnostics.is_empty(),
        "diags: {:?}",
        project.diagnostics
    );
    let names = decl_names(&project);
    let helpers: Vec<&String> = names.iter().filter(|n| n.contains("helper")).collect();
    assert_eq!(helpers.len(), 2, "{names:?}");
    assert_ne!(helpers[0], helpers[1]);
}

#[test]
fn load_from_source_resolves_disk_siblings() {
    // LSP / Web 用: エントリはバッファ中のテキスト。仮想パスは実在しない名前でもよいが、
    // 依存モジュールはそのディレクトリの実ファイルから読まれる。
    let dir = test_dir("from-source");
    write(&dir, "image_ops.chanpuru", IMAGE_OPS);
    let entry_text = "use comfy.nodes as n;\nuse image_ops as ops;\npub graph app() -> Image {\n    ops.scale_by(img = n.LoadImage(image = \"x.png\"), factor = 2.0)\n}\n".to_string();
    let project =
        load_project_from_source(dir.join("virtual_main.chanpuru"), entry_text.clone(), &[]);
    assert_eq!(project.files.len(), 2, "diags: {:?}", project.diagnostics);
    assert!(
        project.diagnostics.is_empty(),
        "diags: {:?}",
        project.diagnostics
    );
    assert_eq!(project.entry().text, entry_text);
    assert_eq!(project.entry().path, dir.join("virtual_main.chanpuru"));
    assert_eq!(project.files[1].module, "image_ops");
}

#[test]
fn consts_are_mangled_and_qualified_refs_rewritten() {
    // `pub const` は修飾参照 (`lib.FACTOR`) で使え、合成時は一意名へ付け替わる。
    // 同一ファイル内の裸参照も付け替わる。シャドーイングは維持される。
    let dir = test_dir("const");
    write(
        &dir,
        "lib.chanpuru",
        "use comfy.nodes as n;\npub const FACTOR = 1.5;\npub fn scale_by(img: Image) -> Image {\n    let f = FACTOR;\n    n.ImageScaleBy(image = img, upscale_method = \"nearest-exact\", scale_by = f)\n}\n",
    );
    let entry = write(
            &dir,
            "app.chanpuru",
            "use comfy.nodes as n;\nuse lib as lib;\npub graph app() -> Image {\n    let img = n.LoadImage(image = \"x.png\");\n    let scaled = lib.scale_by(img = img.image);\n    let raw = n.ImageScaleBy(image = img.image, upscale_method = \"nearest-exact\", scale_by = lib.FACTOR);\n    scaled\n}\n",
        );
    let project = load_project(&entry, &[]).expect("load project");
    assert!(
        project.diagnostics.is_empty(),
        "diags: {:?}",
        project.diagnostics
    );
    let const_names: Vec<String> = project
        .merged
        .items
        .iter()
        .filter_map(|i| match i {
            Item::Const(c) => Some(c.name.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(const_names.len(), 1, "{const_names:?}");
    let mangled = &const_names[0];
    assert!(
        mangled.ends_with("FACTOR") && mangled != "FACTOR",
        "{mangled}"
    );

    // エントリ側の修飾参照は合成名の裸参照になっている。
    let app = project
        .merged
        .items
        .iter()
        .find_map(|i| match i {
            Item::Decl(d) if d.name == "app" => Some(d),
            _ => None,
        })
        .expect("app decl");
    let raw = &app.body.stmts[2];
    let StmtKind::Let { value, .. } = &raw.kind else {
        panic!("expected let");
    };
    let ExprKind::Call { args, .. } = &value.kind else {
        panic!("expected call");
    };
    let factor_arg = args.iter().find(|a| a.name.as_deref() == Some("scale_by"));
    match &factor_arg.expect("scale_by arg").value.kind {
        ExprKind::Ident(name) => assert_eq!(name, mangled),
        other => panic!("qualified const must rewrite to bare ident, got {other:?}"),
    }
}

#[test]
fn private_const_qualified_ref_is_ccp0205() {
    let dir = test_dir("const-private");
    write(
        &dir,
        "lib.chanpuru",
        "const SECRET = 2.0;\npub fn one() -> float {\n    SECRET\n}\n",
    );
    let entry = write(
        &dir,
        "app.chanpuru",
        "use lib as lib;\npub fn f() -> float {\n    lib.SECRET\n}\n",
    );
    let project = load_project(&entry, &[]).expect("load project");
    let cs = codes(&project);
    assert!(cs.contains(&"CCP0205".to_string()), "{cs:?}");
}

#[test]
fn const_initializer_can_reference_imported_pub_const() {
    // エントリ / 中間のモジュールの const 初期化式から、他モジュールの
    // `pub const` を参照できる (依存モジュールの const が先に評価される)。
    let dir = test_dir("const-import-init");
    write(
        &dir,
        "base.chanpuru",
        "pub const BASE_PROMPT: str = \"masterpiece\";\npub const BASE_SEED: int = 42;\n",
    );
    // `pipeline` が `base` より先に発見される順序でも解決できること。
    write(
        &dir,
        "pipeline.chanpuru",
        "use base as b;\npub const FULL_PROMPT: str = b.BASE_PROMPT + \", sharp\";\n",
    );
    let entry = write(
        &dir,
        "app.chanpuru",
        "use pipeline as pipe;\nuse base as b;\nconst MY_PROMPT: str = pipe.FULL_PROMPT + \"!\";\nconst MY_SEED: int = b.BASE_SEED + 1;\npub graph g(prompt: str = MY_PROMPT, seed: int = MY_SEED) -> int {\n    prompt.len() + seed\n}\n",
    );
    let project = load_project(&entry, &[]).expect("load project");
    assert!(
        project.diagnostics.is_empty(),
        "diags: {:?}",
        project.diagnostics
    );
    let const_order: Vec<String> = project
        .merged
        .items
        .iter()
        .filter_map(|i| match i {
            Item::Const(c) => Some(c.name.clone()),
            _ => None,
        })
        .collect();
    let pos = |suffix: &str| {
        const_order
            .iter()
            .position(|n| n.ends_with(suffix))
            .unwrap_or_else(|| panic!("missing const ending with {suffix}: {const_order:?}"))
    };
    assert!(pos("BASE_PROMPT") < pos("FULL_PROMPT"), "{const_order:?}");
    assert!(pos("FULL_PROMPT") < pos("MY_PROMPT"), "{const_order:?}");
    assert!(pos("BASE_SEED") < pos("MY_SEED"), "{const_order:?}");
}

#[test]
fn missing_qualified_const_is_ccp0202_with_suggestion() {
    let dir = test_dir("const-missing");
    write(
        &dir,
        "lib.chanpuru",
        "pub const BASE_PROMPT: str = \"x\";\n",
    );
    let entry = write(
        &dir,
        "app.chanpuru",
        "use lib as lib;\npub fn f() -> str {\n    lib.NOPE\n}\n",
    );
    let project = load_project(&entry, &[]).expect("load project");
    assert!(
        codes(&project).contains(&"CCP0202".to_string()),
        "{:?}",
        project.diagnostics
    );
    let msg = project
        .diagnostics
        .iter()
        .find(|d| d.diag.code == "CCP0202")
        .expect("CCP0202")
        .diag
        .message
        .clone();
    assert!(msg.contains("BASE_PROMPT"), "{msg}");
}

#[test]
fn locate_maps_shifted_spans_back() {
    let dir = test_dir("locate");
    write(&dir, "lib.chanpuru", IMAGE_OPS);
    let entry = write(
            &dir,
            "app.chanpuru",
            "use lib as lib;\npub fn f() -> int {\n    lib.scale_by(img = n_image(), factor = 1.0)\n}\nfn n_image() -> Image {\n    1\n}\n",
        );
    let project = load_project(&entry, &[]).expect("load project");
    // lib 側宣言の name_span を locate すると lib ファイル基準になる。
    let lib_decl = project
        .merged
        .items
        .iter()
        .find_map(|i| match i {
            Item::Decl(d) if d.name.ends_with("scale_by") => Some(d),
            _ => None,
        })
        .expect("merged scale_by");
    let (idx, local) = project.locate(lib_decl.name_span);
    assert_eq!(idx, 1);
    let lib_text = &project.files[1].text;
    assert_eq!(&lib_text[local.start..local.end], "scale_by");
}
