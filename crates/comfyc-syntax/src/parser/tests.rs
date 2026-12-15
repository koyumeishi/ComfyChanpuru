use super::*;

const SAMPLE: &str = r##"
use comfy.nodes as n;

/// 2 パス txt2img
pub graph txt2img(
    prompt: str,
    negative: str = "",
    width: int<64..=2048> = 512,
    seed: seed = random,
) -> Image {
    let ckpt = n.CheckpointLoaderSimple(ckpt_name = "v1-5-pruned-emaonly.safetensors");
    let pos = n.CLIPTextEncode(text = prompt, clip = ckpt.clip);
    let latent = n.EmptyLatentImage(width = width, height = 512, batch_size = 1);
    let latent = n.KSampler(model = ckpt.model, positive = pos, latent_image = latent,
                        seed = seed, steps = 20, cfg = 8.0,
                        sampler_name = "euler", scheduler = "normal", denoise = 1.0);
    for scale in [1.5, 2.0] {
        let up = n.LatentUpscaleBy(samples = latent, scale_by = scale);
        n.SaveImage(images = n.VAEDecode(samples = up, vae = ckpt.vae), filename_prefix = f"x{scale}");
    }
    if prompt == "x" {
        let latent = n.KSampler(model = ckpt.model, positive = pos, latent_image = latent,
                            seed = seed, steps = 1, cfg = 1.0,
                            sampler_name = "euler", scheduler = "normal", denoise = 1.0);
    }
    @bypass(if = true)
    let image = n.VAEDecode(samples = latent, vae = ckpt.vae);
    n.SaveImage(images = image, filename_prefix = "hires");
    image
}
"##;

fn sample_decl() -> (File, Vec<Diagnostic>) {
    crate::parse_source(SAMPLE)
}

fn the_decl(file: &File) -> &Decl {
    file.items
        .iter()
        .find_map(|i| match i {
            Item::Decl(d) => Some(d),
            _ => None,
        })
        .expect("decl must exist")
}

fn arg_value<'a>(args: &'a [Arg], name: &str) -> &'a Expr {
    &args
        .iter()
        .find(|a| a.name.as_deref() == Some(name))
        .unwrap_or_else(|| panic!("arg {name} must exist"))
        .value
}

#[test]
fn dotted_arg_name_parses_as_single_name() {
    // DYNAMICCOMBO サブ入力用のドット付き kwarg 名 (`size_mode.width`) と
    // 通常のフィールドアクセス値 (`ckpt.model`) が混在する場合の切り分け。
    let src = r#"use comfy.nodes as n;
pub graph g() {
    let ckpt = n.CheckpointLoaderSimple(ckpt_name = "m.safetensors");
    let out = n.GLSLShader(size_mode.width = 512, size_mode.height = 256,
                           size_mode = "custom", model = ckpt.model);
    out
}
"#;
    let (file, diags) = crate::parse_source(src);
    assert!(diags.is_empty(), "{diags:?}");
    let decl = the_decl(&file);
    let stmt = &decl.body.stmts[1];
    let args = match &stmt.kind {
        StmtKind::Let { value, .. } => match &value.kind {
            ExprKind::Call { args, .. } => args,
            other => panic!("expected call, got {other:?}"),
        },
        other => panic!("expected let, got {other:?}"),
    };
    assert!(matches!(
        arg_value(args, "size_mode.width").kind,
        ExprKind::Int(512)
    ));
    assert!(matches!(
        arg_value(args, "size_mode.height").kind,
        ExprKind::Int(256)
    ));
    assert!(matches!(
        arg_value(args, "size_mode").kind,
        ExprKind::Str(ref s) if s == "custom"
    ));
    // フィールドアクセス値はドット名として取り込まれない
    assert!(matches!(
        arg_value(args, "model").kind,
        ExprKind::Field { .. }
    ));
}

#[test]
fn dotted_arg_name_with_index_segment_parses() {
    // DYNAMICGROUP の行フィールド (`loras.0.lora_name`) の数値セグメント。
    let src = r#"use comfy.nodes as n;
pub graph g() {
    let out = n.LoadLoraModel(loras.0.lora_name = "a.safetensors", loras.0.strength = 0.8, loras.10.enabled = true);
    out
}
"#;
    let (file, diags) = crate::parse_source(src);
    assert!(diags.is_empty(), "{diags:?}");
    let decl = the_decl(&file);
    let stmt = &decl.body.stmts[0];
    let args = match &stmt.kind {
        StmtKind::Let { value, .. } => match &value.kind {
            ExprKind::Call { args, .. } => args,
            other => panic!("expected call, got {other:?}"),
        },
        other => panic!("expected let, got {other:?}"),
    };
    assert!(matches!(
        arg_value(args, "loras.0.lora_name").kind,
        ExprKind::Str(ref s) if s == "a.safetensors"
    ));
    assert!(matches!(
        arg_value(args, "loras.10.enabled").kind,
        ExprKind::Bool(true)
    ));
}

#[test]
fn parses_design_sample_without_diagnostics() {
    let (file, diags) = sample_decl();
    assert!(diags.is_empty(), "{diags:?}");

    // use 宣言
    match &file.items[0] {
        Item::Use(u) => {
            assert_eq!(u.path, vec!["comfy", "nodes"]);
            assert_eq!(u.alias.as_deref(), Some("n"));
        }
        other => panic!("first item must be Use, got {other:?}"),
    }

    let decl = the_decl(&file);
    assert!(decl.public);
    assert_eq!(decl.kind, DeclKind::Graph);
    assert_eq!(decl.name, "txt2img");
    assert!(matches!(decl.ret_ty.as_ref().unwrap().kind, TypeKind::Name(ref n) if n == "Image"));

    // パラメータ 4件と型・既定値
    assert_eq!(decl.params.len(), 4);
    assert_eq!(decl.params[0].name, "prompt");
    assert!(decl.params[0].default.is_none());
    match &decl.params[2].ty.kind {
        TypeKind::Refined { base, refinement } => {
            assert_eq!(base, "int");
            assert_eq!(
                refinement,
                &Refinement::Range {
                    min: Some(NumLit::Int(64)),
                    max: Some(NumLit::Int(2048)),
                    inclusive_end: true,
                }
            );
        }
        other => panic!("width must be refined int, got {other:?}"),
    }
    assert!(
        matches!(&decl.params[3].default.as_ref().unwrap().kind, ExprKind::Ident(n) if n == "random")
    );

    // 本文: 代入5 + for + if + 式文1 = 8文、末尾式 image
    assert_eq!(decl.body.stmts.len(), 8);
    let trailing = decl.body.trailing.as_ref().expect("trailing expr");
    assert!(matches!(&trailing.kind, ExprKind::Ident(n) if n == "image"));
}

#[test]
fn resolves_call_and_field_shapes_in_sample() {
    let (file, diags) = sample_decl();
    assert!(diags.is_empty(), "{diags:?}");
    let decl = the_decl(&file);

    // pos = n.CLIPTextEncode(text = prompt, clip = ckpt.clip)
    let pos_stmt = &decl.body.stmts[1];
    let (callee, args) = match &pos_stmt.kind {
        StmtKind::Let {
            value:
                Expr {
                    kind: ExprKind::Call { callee, args },
                    ..
                },
            ..
        } => (callee, args),
        other => panic!("pos stmt shape mismatch: {other:?}"),
    };
    assert!(matches!(&callee.kind, ExprKind::Field { name, .. } if name == "CLIPTextEncode"));
    assert!(matches!(&arg_value(args, "text").kind, ExprKind::Ident(n) if n == "prompt"));
    let clip_arg = arg_value(args, "clip");
    assert!(matches!(&clip_arg.kind, ExprKind::Field { name, .. } if name == "clip"));

    // for 文: 反復対象は float リスト、中の SaveImage の f-string
    let for_stmt = &decl.body.stmts[4];
    let (iter, for_body) = match &for_stmt.kind {
        StmtKind::For { iter, body, .. } => (iter, body),
        other => panic!("stmt 4 must be For, got {other:?}"),
    };
    assert!(matches!(&iter.kind, ExprKind::List(items) if items.len() == 2));
    let save_stmt = &for_body.stmts[1];
    let save_expr = match &save_stmt.kind {
        StmtKind::Expr(e) => e,
        other => panic!("for body stmt 1 must be Expr, got {other:?}"),
    };
    let save_args = match &save_expr.kind {
        ExprKind::Call { args, .. } => args,
        other => panic!("expected Call, got {other:?}"),
    };
    assert!(
        matches!(&arg_value(save_args, "filename_prefix").kind, ExprKind::FString(s) if s == "x{scale}")
    );

    // @bypass(if = true) アトリビュート
    let image_stmt = &decl.body.stmts[6];
    assert_eq!(image_stmt.attrs.len(), 1);
    assert_eq!(image_stmt.attrs[0].name, "bypass");
    assert_eq!(image_stmt.attrs[0].args[0].name.as_deref(), Some("if"));
    assert!(matches!(
        &image_stmt.attrs[0].args[0].value.kind,
        ExprKind::Bool(true)
    ));
}

#[test]
fn positional_argument_parses_without_name() {
    // 位置引数の禁止 (CCP0106) は呼び出し先依存のため型検査層で判定する。
    // 構文層では名前なし引数として保持するだけに留める。
    let (file, diags) = crate::parse_source("pub fn f() { let y = g(1, x = 2);\n y }");
    assert!(
        diags.is_empty(),
        "positional arg must parse cleanly: {diags:?}"
    );
    let decl = the_decl(&file);
    let stmt = &decl.body.stmts[0];
    let args = match &stmt.kind {
        StmtKind::Let { value, .. } => match &value.kind {
            ExprKind::Call { args, .. } => args,
            other => panic!("expected Call, got {other:?}"),
        },
        other => panic!("expected Let stmt, got {other:?}"),
    };
    assert_eq!(args.len(), 2);
    assert!(args[0].name.is_none(), "first arg must be positional");
    assert_eq!(args[1].name.as_deref(), Some("x"));
}

#[test]
fn bare_assignment_parses_as_assign_stmt() {
    // 裸の代入は構文としては受理される (`let mut` 束縛への代入)。
    // 束縛の有無・可変性は型検査で判定する (CCP0107 は型検査側)。
    let (file, diags) = crate::parse_source("pub graph g() { x = 1;\n y }");
    assert!(
        diags.is_empty(),
        "parse must accept assignment stmt: {diags:?}"
    );
    let decl = the_decl(&file);
    assert_eq!(decl.body.stmts.len(), 1);
    assert!(matches!(&decl.body.stmts[0].kind, StmtKind::Assign { name, .. } if name == "x"));
}

#[test]
fn parses_let_mut() {
    let (file, diags) = crate::parse_source("pub graph g() { let mut x = 1;\n x = x + 1;\n x }");
    assert!(diags.is_empty(), "{diags:?}");
    let decl = the_decl(&file);
    assert!(matches!(
        &decl.body.stmts[0].kind,
        StmtKind::Let { mutable: true, .. }
    ));
    assert!(matches!(&decl.body.stmts[1].kind, StmtKind::Assign { name, .. } if name == "x"));
    // `let mut` 無しの通常 let は mutable=false
    let (file, diags) = crate::parse_source("pub graph g() { let x = 1;\n x }");
    assert!(diags.is_empty(), "{diags:?}");
    let decl = the_decl(&file);
    assert!(matches!(
        &decl.body.stmts[0].kind,
        StmtKind::Let { mutable: false, .. }
    ));
}

#[test]
fn bom_prefixed_source_parses() {
    // Windows エディタ由来の BOM 付きファイルで panic しないこと
    let src = "\u{feff}pub graph g() { let x = 1;\n x }";
    let (file, diags) = crate::parse_source(src);
    assert!(diags.is_empty(), "{diags:?}");
    assert_eq!(file.items.len(), 1);
    let (green, cdiags) = crate::cst::parse_cst(src);
    assert!(cdiags.is_empty(), "{cdiags:?}");
    let root = crate::cst::SyntaxNode::new_root(green);
    assert_eq!(
        root.text().to_string(),
        src,
        "CST must stay lossless with BOM"
    );
}

#[test]
fn range_binds_looser_than_arithmetic() {
    // `0..2 * 2` は `0..(2 * 2)`、`0..n + 1` は `0..(n + 1)` (範囲が最弱)。
    let (file, diags) = crate::parse_source(
        "pub graph g() { for i in 0..2 * 2 { let x = i; } for j in 0..k + 1 { let y = j; } }",
    );
    assert!(diags.is_empty(), "{diags:?}");
    let decl = the_decl(&file);
    let first = &decl.body.stmts[0];
    let iter = match &first.kind {
        StmtKind::For { iter, .. } => iter,
        other => panic!("stmt 0 must be For, got {other:?}"),
    };
    match &iter.kind {
        ExprKind::Range {
            start,
            end,
            inclusive,
        } => {
            assert!(!inclusive);
            assert!(matches!(&start.kind, ExprKind::Int(0)));
            assert!(
                matches!(&end.kind, ExprKind::Binary { op: BinOp::Mul, .. }),
                "range end must be `2 * 2`, got {:?}",
                end.kind
            );
        }
        other => panic!("iter must be Range, got {other:?}"),
    }
    let second = &decl.body.stmts[1];
    let iter = match &second.kind {
        StmtKind::For { iter, .. } => iter,
        other => panic!("stmt 1 must be For, got {other:?}"),
    };
    assert!(
        matches!(&iter.kind, ExprKind::Range { end, .. } if matches!(&end.kind, ExprKind::Binary { op: BinOp::Add, .. })),
        "range end must be `k + 1`, got {iter:?}"
    );
}

#[test]
fn exponent_float_literals_parse_as_float() {
    let (file, diags) =
        crate::parse_source("pub graph g() { let a = 1.5e-3;\n let b = 1e3;\n let c = 2E+2;\n a }");
    assert!(diags.is_empty(), "{diags:?}");
    let decl = the_decl(&file);
    let float_of = |i: usize| match &decl.body.stmts[i].kind {
        StmtKind::Let { value, .. } => match value.kind {
            ExprKind::Float(v) => v,
            ref other => panic!("stmt {i} must be Float, got {other:?}"),
        },
        other => panic!("stmt {i} must be Let, got {other:?}"),
    };
    assert_eq!(float_of(0), 0.0015);
    assert_eq!(float_of(1), 1000.0);
    assert_eq!(float_of(2), 200.0);
}

#[test]
fn hex_int_literals_parse() {
    let src = "pub fn f() -> int { let a = 0x1F; let b = 0Xff_00; let c = 1_000; a + b + c }";
    let (file, diags) = crate::parse_source(src);
    assert!(diags.is_empty(), "{diags:?}");
    let decl = the_decl(&file);
    let int_of = |i: usize| {
        let stmt = &decl.body.stmts[i];
        match &stmt.kind {
            StmtKind::Let { value, .. } => match &value.kind {
                ExprKind::Int(v) => *v,
                other => panic!("expected int literal, got {other:?}"),
            },
            other => panic!("expected let, got {other:?}"),
        }
    };
    assert_eq!(int_of(0), 31);
    assert_eq!(int_of(1), 0xff_00);
    assert_eq!(int_of(2), 1000);
    // 桁なし・末尾アンダースコアは CCP0104。
    for bad in ["0x", "0x1F_", "0x_FF"] {
        let src = format!("pub fn f() -> int {{ {bad} }}");
        let (_f, diags) = crate::parse_source(&src);
        assert!(
            diags.iter().any(|d| d.code == "CCP0104"),
            "{bad} must be CCP0104: {diags:?}"
        );
    }
}

#[test]
fn bare_statement_span_starts_at_statement() {
    // 裸の式文の span は前行のトリビアを含まず、文自身から始まる。
    let src = "use comfy.nodes as n;\n\npub graph g() -> Image {\n    let img = n.LoadImage(image = \"x.png\");\n    n.SaveImage(images = img.image);\n    img.image\n}\n";
    let (file, diags) = crate::parse_source(src);
    assert!(diags.is_empty(), "{diags:?}");
    let decl = the_decl(&file);
    let stmt = &decl.body.stmts[1];
    let expect = src.find("n.SaveImage").unwrap();
    assert_eq!(stmt.span.start, expect, "stmt span must start at the call");
    match &stmt.kind {
        StmtKind::Expr(e) => assert_eq!(e.span.start, expect),
        other => panic!("expected expr stmt, got {other:?}"),
    }
}

#[test]
fn garbage_recovers_with_diagnostics() {
    let (file, diags) = crate::parse_source("pub graph g( { ");
    assert!(!diags.is_empty(), "garbage must produce diagnostics");
    // クラッシュせず File を返すこと
    let _ = file.items.len();
}

#[test]
fn parses_generic_and_tuple_and_record_types() {
    let (file, diags) = crate::parse_source(
            "pub graph g(a: list<IMAGE>, b: (MODEL, CLIP), c: {model: MODEL, vae: VAE}, d: str<len>=1>) -> Image { a }",
        );
    assert!(diags.is_empty(), "{diags:?}");
    let decl = the_decl(&file);
    assert!(matches!(&decl.params[0].ty.kind, TypeKind::Generic { base, .. } if base == "list"));
    assert!(matches!(&decl.params[1].ty.kind, TypeKind::Tuple(items) if items.len() == 2));
    assert!(matches!(&decl.params[2].ty.kind, TypeKind::Record(fields) if fields.len() == 2));
    assert!(
        matches!(&decl.params[3].ty.kind, TypeKind::Refined { base, refinement: Refinement::LenCmp { op: CmpOp::Ge, value: NumLit::Int(1) } } if base == "str")
    );
}

#[test]
fn parses_if_expression_in_let_and_trailing() {
    // `let` の右辺と宣言の末尾式のどちらでも `if` 式が読める。
    let src = r#"pub graph g(flag: bool = true) -> int {
    let x = if flag { 1 } else { 2 };
    if flag { x } else { 0 }
}
"#;
    let (file, diags) = crate::parse_source(src);
    assert!(diags.is_empty(), "{diags:?}");
    let decl = the_decl(&file);
    let value = match &decl.body.stmts[0].kind {
        StmtKind::Let { value, .. } => value,
        other => panic!("expected let, got {other:?}"),
    };
    match &value.kind {
        ExprKind::If {
            then_block,
            else_block,
            ..
        } => {
            assert!(matches!(
                &then_block.trailing.as_ref().unwrap().kind,
                ExprKind::Int(1)
            ));
            assert!(matches!(
                &else_block.trailing.as_ref().unwrap().kind,
                ExprKind::Int(2)
            ));
        }
        other => panic!("expected if expr, got {other:?}"),
    }
    let trailing = decl.body.trailing.as_ref().expect("trailing if expr");
    assert!(matches!(trailing.kind, ExprKind::If { .. }));
}

#[test]
fn parses_else_if_chain_as_nested_if_expression() {
    let src = "pub fn f(a: bool, b: bool) -> int { if a { 1 } else if b { 2 } else { 3 } }";
    let (file, diags) = crate::parse_source(src);
    assert!(diags.is_empty(), "{diags:?}");
    let decl = the_decl(&file);
    let trailing = decl.body.trailing.as_ref().expect("trailing if expr");
    let ExprKind::If { else_block, .. } = &trailing.kind else {
        panic!("expected if expr");
    };
    let inner = else_block.trailing.as_ref().expect("else-if trailing");
    assert!(matches!(inner.kind, ExprKind::If { .. }));
}

#[test]
fn if_expression_without_else_is_ccp0101() {
    let (file, diags) = crate::parse_source("pub fn f(a: bool) -> int { let x = if a { 1 }; x }");
    assert!(
        diags.iter().any(|d| d.code == "CCP0101"),
        "expected CCP0101: {diags:?}"
    );
    let _ = file;
}

#[test]
fn parses_const_declaration() {
    let src = "pub const CKPT = \"m.safetensors\";\nconst STEPS: int<1..=50> = 28;\npub graph g() -> int { STEPS }";
    let (file, diags) = crate::parse_source(src);
    assert!(diags.is_empty(), "{diags:?}");
    let consts: Vec<&ConstDecl> = file
        .items
        .iter()
        .filter_map(|i| match i {
            Item::Const(c) => Some(c),
            _ => None,
        })
        .collect();
    assert_eq!(consts.len(), 2);
    assert!(consts[0].public);
    assert_eq!(consts[0].name, "CKPT");
    assert!(consts[1].ty.is_some());
    assert!(matches!(consts[1].value.kind, ExprKind::Int(28)));
}

#[test]
fn parses_record_literal_expression() {
    let (file, diags) = crate::parse_source(
            "pub fn pair() -> {image: IMAGE, path: str} { let r = load(); {image: r.image, path: \"x.png\",} }",
        );
    assert!(diags.is_empty(), "{diags:?}");
    let decl = the_decl(&file);
    let trailing = decl
        .body
        .trailing
        .as_ref()
        .expect("trailing record literal");
    match &trailing.kind {
        ExprKind::Record(fields) => {
            assert_eq!(fields.len(), 2);
            assert_eq!(fields[0].0, "image");
            assert_eq!(fields[1].0, "path");
            assert!(matches!(&fields[1].2.kind, ExprKind::Str(s) if s == "x.png"));
        }
        other => panic!("expected record literal, got {other:?}"),
    }
}
