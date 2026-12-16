use super::*;

fn root(source: &str) -> (SyntaxNode, Vec<Diagnostic>) {
    let (green, diags) = parse_cst(source);
    (SyntaxNode::new_root(green), diags)
}

const SAMPLE: &str = r#"use comfy.nodes as n;

/// 2 パス txt2img
pub graph txt2img(prompt: str, width: int<64..=2048> = 512, seed: seed = random) -> Image {
    let ckpt = n.CheckpointLoaderSimple(ckpt_name = "v1-5-pruned-emaonly.safetensors");
    // hires fix
    let latent = n.KSampler(model = ckpt.model, positive = prompt, seed = seed, steps = 20);
    for scale in [1.5, 2.0] {
        n.SaveImage(images = latent, filename_prefix = f"x{scale}");
    }
    @bypass(if = true)
    let image = n.VAEDecode(samples = latent, vae = ckpt.vae);
    image
}
"#;

#[test]
fn cst_is_lossless() {
    let (node, diags) = root(SAMPLE);
    assert!(diags.is_empty(), "{diags:?}");
    assert_eq!(node.text().to_string(), SAMPLE);
}

#[test]
fn cst_preserves_comments_as_trivia() {
    let (node, _diags) = root(SAMPLE);
    let comments: Vec<String> = node
        .descendants_with_tokens()
        .filter_map(|e| e.into_token())
        .filter(|t| t.kind() == SyntaxKind::Comment)
        .map(|t| t.text().to_owned())
        .collect();
    assert!(
        comments.iter().any(|c| c.contains("hires fix")),
        "{comments:?}"
    );
    assert!(
        comments.iter().any(|c| c.contains("2 パス")),
        "{comments:?}"
    );
}

#[test]
fn cst_structure_spot_checks() {
    let (node, _diags) = root(SAMPLE);
    assert_eq!(node.kind(), SyntaxKind::File);
    let decl = node
        .descendants()
        .find(|n| n.kind() == SyntaxKind::Decl)
        .expect("DECL node");
    let decl_text = decl.text().to_string();
    assert!(decl_text.contains("pub graph txt2img"), "{decl_text}");
    assert!(decl.descendants().any(|n| n.kind() == SyntaxKind::Params));
    assert!(decl.descendants().any(|n| n.kind() == SyntaxKind::Type));
    assert!(decl.descendants().any(|n| n.kind() == SyntaxKind::Block));
    assert!(decl.descendants().any(|n| n.kind() == SyntaxKind::CallExpr));
    assert!(decl
        .descendants()
        .any(|n| n.kind() == SyntaxKind::FieldExpr));
    assert!(decl.descendants().any(|n| n.kind() == SyntaxKind::Attr));
}

#[test]
fn cst_error_input_still_builds_tree() {
    let src = "pub graph g( { ";
    let (node, diags) = root(src);
    assert!(!diags.is_empty());
    assert_eq!(node.text().to_string(), src);
}

#[test]
fn deeply_nested_input_is_ccp0109_not_a_stack_overflow() {
    // 括弧ネスト / 単項チェーン / 二項チェーンのいずれも CCP0109 で落とす。
    let cases: Vec<String> = vec![
        format!(
            "pub graph g() -> int {{ {}1{} }}",
            "(".repeat(300),
            ")".repeat(300)
        ),
        format!(
            "pub graph g() -> bool {{ let x = {}true; x }}",
            "!".repeat(300)
        ),
        format!(
            "pub graph g() -> int {{ let x = {}; x }}",
            (0..300).map(|_| "1 +").collect::<String>() + "1"
        ),
        // else if ラダー (括弧深さでは検出できない形)
        {
            let mut s = String::from("pub graph g() -> int { let x = if true { 1 }");
            for _ in 0..300 {
                s.push_str(" else if true { 2 }");
            }
            s.push_str(" else { 3 }; x }");
            s
        },
        // 後置インデックスチェーン
        format!(
            "pub graph g() -> int {{ let x = a{}; x }}",
            "[0]".repeat(300)
        ),
        // `..=` チェーン
        format!(
            "pub graph g() -> int {{ let x = {}; x }}",
            (0..300).map(|_| "1..=").collect::<String>() + "2"
        ),
    ];
    for src in cases {
        let (_file, diags) = crate::parse_source(&src);
        assert!(
            diags.iter().any(|d| d.code == "CCP0109"),
            "expected CCP0109 for deep input, got {diags:?}"
        );
    }
    // 適度な深さは従来どおり受理される。
    let ok = format!(
        "pub graph g() -> int {{ let x = {}1{}; x }}",
        "(".repeat(50),
        ")".repeat(50)
    );
    let (_f, diags) = crate::parse_source(&ok);
    assert!(diags.is_empty(), "{diags:?}");
}

#[test]
fn cst_significant_tokens_match_lexer() {
    let (node, _diags) = root(SAMPLE);
    let cst_count = node
        .descendants_with_tokens()
        .filter_map(|e| e.into_token())
        .filter(|t| !t.kind().is_trivia())
        .count();
    let (tokens, _) = lex(SAMPLE);
    let lex_count = tokens.iter().filter(|t| t.kind != TokenKind::Eof).count();
    assert_eq!(cst_count, lex_count);
}
