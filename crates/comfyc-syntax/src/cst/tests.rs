    use super::*;

    fn root(source: &str) -> (SyntaxNode, Vec<Diagnostic>) {
        let (green, diags) = parse_cst(source);
        (SyntaxNode::new_root(green), diags)
    }

    const SAMPLE: &str = r#"use comfy.std as n;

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
