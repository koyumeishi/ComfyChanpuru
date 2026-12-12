    use super::*;

    #[test]
    fn topological_order_puts_dependencies_first() {
        let graph = Graph {
            nodes: vec![
                Node::new("pos", "CLIPTextEncode").with_input(
                    "clip",
                    InputValue::Link {
                        node: "ckpt".into(),
                        slot: 1,
                    },
                ),
                Node::new("ckpt", "CheckpointLoaderSimple"),
            ],
            params: Vec::new(),
            outputs: vec!["pos".into()],
            variants: Vec::new(),
        };
        let order = topological_order(&graph).expect("acyclic");
        assert_eq!(order, vec![1, 0]);
    }

    #[test]
    fn const_arith_int_semantics() {
        use comfyc_syntax::ast::BinOp;
        let i = ConstValue::Int;
        // 除算は 0 方向 trunc、剰余は Python と同じ floor-mod (除数の符号)。
        assert_eq!(
            eval_binary_const(BinOp::Div, &i(7), &i(2)),
            Ok(ConstValue::Int(3))
        );
        assert_eq!(
            eval_binary_const(BinOp::Div, &i(-7), &i(2)),
            Ok(ConstValue::Int(-3))
        );
        // `%` は Python と同じ floor-mod (除数の符号): -7 % 2 == 1、7 % -2 == -1。
        assert_eq!(
            eval_binary_const(BinOp::Mod, &i(-7), &i(2)),
            Ok(ConstValue::Int(1))
        );
        assert_eq!(
            eval_binary_const(BinOp::Mod, &i(7), &i(-2)),
            Ok(ConstValue::Int(-1))
        );
        assert_eq!(
            eval_binary_const(BinOp::Mul, &i(512), &i(2)),
            Ok(ConstValue::Int(1024))
        );
        assert_eq!(
            eval_binary_const(BinOp::Div, &i(1), &i(0)),
            Err(ConstEvalError::DivisionByZero)
        );
        assert_eq!(
            eval_binary_const(BinOp::Mod, &i(1), &i(0)),
            Err(ConstEvalError::DivisionByZero)
        );
        assert_eq!(
            eval_binary_const(BinOp::Mul, &i(i64::MAX), &i(2)),
            Err(ConstEvalError::Overflow)
        );
        assert_eq!(
            eval_binary_const(BinOp::Div, &i(i64::MIN), &i(-1)),
            Err(ConstEvalError::Overflow)
        );
    }

    #[test]
    fn const_arith_float_and_mixed() {
        use comfyc_syntax::ast::BinOp;
        let i = ConstValue::Int;
        let f = ConstValue::Float;
        // 片側 float なら float に昇格。
        assert_eq!(
            eval_binary_const(BinOp::Add, &i(1), &f(0.5)),
            Ok(ConstValue::Float(1.5))
        );
        assert_eq!(
            eval_binary_const(BinOp::Div, &f(7.0), &i(2)),
            Ok(ConstValue::Float(3.5))
        );
        assert_eq!(
            eval_binary_const(BinOp::Div, &i(1), &f(0.0)),
            Err(ConstEvalError::DivisionByZero)
        );
        assert_eq!(
            eval_binary_const(BinOp::Mul, &f(1e308), &f(10.0)),
            Err(ConstEvalError::NonFiniteResult)
        );
        // float の `%` も Python と同じ floor-mod (除数の符号)。
        assert_eq!(
            eval_binary_const(BinOp::Mod, &f(-7.0), &f(2.0)),
            Ok(ConstValue::Float(1.0))
        );
        // 文字列連結は Add のみ。
        assert_eq!(
            eval_binary_const(
                BinOp::Add,
                &ConstValue::Str("a".into()),
                &ConstValue::Str("b".into())
            ),
            Ok(ConstValue::Str("ab".into()))
        );
        assert_eq!(
            eval_binary_const(
                BinOp::Sub,
                &ConstValue::Str("a".into()),
                &ConstValue::Str("b".into())
            ),
            Err(ConstEvalError::UnsupportedOperands)
        );
    }

    #[test]
    fn math_builtin_const_eval() {
        let i = ConstValue::Int;
        let f = ConstValue::Float;
        let add = math_builtin("add").expect("add");
        assert_eq!(add.expression, "a + b");
        assert_eq!(
            eval_math_const(&add, &[i(512), i(2)]),
            Ok(ConstValue::Int(514))
        );
        let div = math_builtin("div").expect("div");
        assert_eq!(eval_math_const(&div, &[i(7), i(2)]), Ok(ConstValue::Int(3)));
        assert_eq!(
            eval_math_const(&div, &[f(7.0), i(2)]),
            Ok(ConstValue::Float(3.5))
        );
        let neg = math_builtin("neg").expect("neg");
        assert!(neg.unary);
        assert_eq!(eval_math_const(&neg, &[i(5)]), Ok(ConstValue::Int(-5)));
        assert_eq!(
            eval_math_const(&div, &[i(1), i(0)]),
            Err(ConstEvalError::DivisionByZero)
        );
        assert!(math_builtin("pow").is_none());
        assert_eq!(MATH_LIBRARY_NAMESPACE, "comfy.math");
    }

    #[test]
    fn color_int_formats_pack_rgb_rgba_argb() {
        // 24bit は alpha を落とす。32bit は rgba32 / argb32 の順序を守る。
        assert_eq!(format_color_int_value("#ff8800", "rgb24"), Some(0xFF8800));
        assert_eq!(format_color_int_value("#ff880080", "rgb24"), Some(0xFF8800));
        assert_eq!(
            format_color_int_value("#ff8800", "rgba32"),
            Some(0xFF8800FF)
        );
        assert_eq!(
            format_color_int_value("#ff880080", "rgba32"),
            Some(0xFF880080)
        );
        assert_eq!(
            format_color_int_value("#ff880080", "argb32"),
            Some(0x80FF8800)
        );
        // descriptor 形式 (`int:` 接頭辞) も受理する。
        assert_eq!(
            format_color_int_value("#2266ff", "int:rgba32"),
            Some(0x2266FFFF)
        );
        assert_eq!(format_color_int_value("#ff0000", "bogus"), None);
        assert_eq!(format_color_int_value("banana", "rgb24"), None);
    }

    #[test]
    fn detects_cycle() {
        let graph = Graph {
            nodes: vec![
                Node::new("a", "X").with_input(
                    "in",
                    InputValue::Link {
                        node: "b".into(),
                        slot: 0,
                    },
                ),
                Node::new("b", "Y").with_input(
                    "in",
                    InputValue::Link {
                        node: "a".into(),
                        slot: 0,
                    },
                ),
            ],
            params: Vec::new(),
            outputs: vec!["a".into()],
            variants: Vec::new(),
        };
        assert!(topological_order(&graph).is_err());
    }
