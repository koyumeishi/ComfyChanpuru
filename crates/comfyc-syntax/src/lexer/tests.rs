    use super::*;

    fn kinds(src: &str) -> Vec<TokenKind> {
        lex(src).0.iter().map(|t| t.kind).collect()
    }

    #[test]
    fn tokenizes_range_arrow_and_names() {
        let (tokens, diags) = lex("int<64..=2048> -> Image");
        assert!(diags.is_empty(), "{diags:?}");
        let ks: Vec<TokenKind> = tokens.iter().map(|t| t.kind).collect();
        assert!(ks.contains(&TokenKind::Lt));
        assert!(ks.contains(&TokenKind::DotDotEq));
        assert!(ks.contains(&TokenKind::Gt));
        assert!(ks.contains(&TokenKind::Arrow));
        assert_eq!(tokens[0].text, "int");
    }

    #[test]
    fn distinguishes_int_float_and_range_dots() {
        let (tokens, diags) = lex("42 1.5 1..=100");
        assert!(diags.is_empty(), "{diags:?}");
        assert_eq!(tokens[0].kind, TokenKind::Int);
        assert_eq!(tokens[0].text, "42");
        assert_eq!(tokens[1].kind, TokenKind::Float);
        assert_eq!(tokens[1].text, "1.5");
        assert_eq!(tokens[2].kind, TokenKind::Int);
        assert_eq!(tokens[2].text, "1");
        assert_eq!(tokens[3].kind, TokenKind::DotDotEq);
    }

    #[test]
    fn skips_comments_and_recognizes_keywords() {
        let ks = kinds("/// doc\n// note\npub graph g");
        assert_eq!(ks[0], TokenKind::Pub);
        assert_eq!(ks[1], TokenKind::Graph);
        assert_eq!(ks[2], TokenKind::Ident);
        assert_eq!(ks[3], TokenKind::Eof);
    }

    #[test]
    fn fstring_is_single_token() {
        let (tokens, diags) = lex("f\"x{scale}_str\"");
        assert!(diags.is_empty(), "{diags:?}");
        assert_eq!(tokens[0].kind, TokenKind::FStr);
        assert_eq!(tokens[0].text, "x{scale}_str");
    }

    #[test]
    fn unterminated_string_reports_ccp0103() {
        let (_tokens, diags) = lex("\"abc\nlet x = 1");
        assert!(diags.iter().any(|d| d.code == "CCP0103"), "{diags:?}");
    }

    #[test]
    fn unexpected_character_reports_ccp0101_and_recovers() {
        let (tokens, diags) = lex("x ~ y");
        assert!(diags.iter().any(|d| d.code == "CCP0101"), "{diags:?}");
        let texts: Vec<&str> = tokens.iter().map(|t| t.text.as_str()).collect();
        assert!(texts.contains(&"x") && texts.contains(&"y"));
    }

    #[test]
    fn raw_string_is_single_multiline_token() {
        let src = "r#\"a \"quoted\" line\nsecond \\n literal\"# x";
        let (tokens, diags) = lex(src);
        assert!(diags.is_empty(), "{diags:?}");
        assert_eq!(tokens[0].kind, TokenKind::Str);
        assert_eq!(tokens[0].text, "a \"quoted\" line\nsecond \\n literal");
        assert_eq!(tokens[1].kind, TokenKind::Ident);
        assert_eq!(tokens[1].text, "x");
        // CST の原文保持 (tree.text == source) も崩れない
        let src = r#"pub graph g() {
    let x = "multi\nline";
}
"#;
        let (green, cdiags) = crate::cst::parse_cst(src);
        assert!(cdiags.is_empty(), "{cdiags:?}");
        let tree = crate::cst::SyntaxNode::new_root(green);
        assert_eq!(tree.text().to_string(), src);
    }

    #[test]
    fn raw_string_no_hash_is_single_multiline_token() {
        let src = "r\"line1\nline2 #hash \\n literal\" x";
        let (tokens, diags) = lex(src);
        assert!(diags.is_empty(), "{diags:?}");
        assert_eq!(tokens[0].kind, TokenKind::Str);
        assert_eq!(tokens[0].text, "line1\nline2 #hash \\n literal");
        assert_eq!(tokens[1].kind, TokenKind::Ident);
        assert_eq!(tokens[1].text, "x");
        assert_eq!(tokens[2].kind, TokenKind::Eof);
    }

    #[test]
    fn raw_string_double_hash_does_not_terminate_on_quote_hash() {
        let src = "r##\"a \"# b\nsecond \"# line\"## x";
        let (tokens, diags) = lex(src);
        assert!(diags.is_empty(), "{diags:?}");
        assert_eq!(tokens[0].kind, TokenKind::Str);
        assert_eq!(tokens[0].text, "a \"# b\nsecond \"# line");
        assert_eq!(tokens[1].kind, TokenKind::Ident);
        assert_eq!(tokens[1].text, "x");
        assert_eq!(tokens[2].kind, TokenKind::Eof);
    }

    #[test]
    fn string_escapes_are_decoded() {
        let (tokens, diags) = lex(r##""a\nb \"q\" \\""##);
        assert!(diags.is_empty(), "{diags:?}");
        assert_eq!(tokens[0].text, "a\nb \"q\" \\");
    }
