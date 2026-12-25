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
        return_outputs: Vec::new(),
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
fn const_concat_size_limit() {
    use comfyc_syntax::ast::BinOp;
    // 倍々連結で制限を超えたら ResultTooLarge (メモリ枯渇対策)。
    let big = ConstValue::Str("x".repeat(MAX_CONST_STR_BYTES));
    assert_eq!(
        eval_binary_const(BinOp::Add, &big, &ConstValue::Str("y".into())),
        Err(ConstEvalError::ResultTooLarge)
    );
    let big_list = ConstValue::List(vec![ConstValue::Int(0); MAX_CONST_LIST_ITEMS]);
    assert_eq!(
        eval_binary_const(BinOp::Add, &big_list, &ConstValue::List(vec![])),
        Ok(big_list.clone())
    );
    assert_eq!(
        eval_binary_const(
            BinOp::Add,
            &big_list,
            &ConstValue::List(vec![ConstValue::Int(1)])
        ),
        Err(ConstEvalError::ResultTooLarge)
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
    assert_eq!(neg.params, &["a"]);
    assert_eq!(eval_math_const(&neg, &[i(5)]), Ok(ConstValue::Int(-5)));
    assert_eq!(
        eval_math_const(&div, &[i(1), i(0)]),
        Err(ConstEvalError::DivisionByZero)
    );
    let pow = math_builtin("pow").expect("pow");
    assert_eq!(pow.expression, "pow(a, b)");
    assert_eq!(MATH_LIBRARY_NAMESPACE, "math");
    assert_eq!(STRING_LIBRARY_NAMESPACE, "string");
}

#[test]
fn math_expanded_builtins_const_eval() {
    let i = ConstValue::Int;
    let f = ConstValue::Float;
    let ev =
        |name: &str, args: &[ConstValue]| eval_math_const(&math_builtin(name).expect(name), args);
    // abs / min / max / clamp は型を保ち、混合時は float へ昇格する。
    assert_eq!(ev("abs", &[i(-3)]), Ok(i(3)));
    assert_eq!(ev("abs", &[f(-1.5)]), Ok(f(1.5)));
    assert_eq!(ev("abs", &[i(i64::MIN)]), Err(ConstEvalError::Overflow));
    assert_eq!(ev("min", &[i(2), i(3)]), Ok(i(2)));
    assert_eq!(ev("min", &[i(2), f(1.5)]), Ok(f(1.5)));
    assert_eq!(ev("max", &[f(2.0), i(3)]), Ok(f(3.0)));
    assert_eq!(ev("clamp", &[i(15), i(0), i(10)]), Ok(i(10)));
    assert_eq!(ev("clamp", &[f(-1.0), i(0), i(10)]), Ok(f(0.0)));
    assert_eq!(ev("clamp", &[i(5), i(0), i(10)]), Ok(i(5)));
    // sqrt / pow / 三角・対数は常に float。
    assert_eq!(ev("sqrt", &[i(16)]), Ok(f(4.0)));
    assert_eq!(ev("sqrt", &[i(-1)]), Err(ConstEvalError::NonFiniteResult));
    assert_eq!(ev("pow", &[i(2), i(10)]), Ok(f(1024.0)));
    assert_eq!(ev("log2", &[i(8)]), Ok(f(3.0)));
    assert_eq!(ev("sin", &[i(0)]), Ok(f(0.0)));
    // floor / ceil / round は int。round は Python と同じ ties-to-even。
    assert_eq!(ev("floor", &[f(-1.5)]), Ok(i(-2)));
    assert_eq!(ev("ceil", &[f(-1.5)]), Ok(i(-1)));
    assert_eq!(ev("round", &[f(2.5)]), Ok(i(2)));
    assert_eq!(ev("round", &[f(3.5)]), Ok(i(4)));
    assert_eq!(ev("floor", &[f(1e30)]), Err(ConstEvalError::Overflow));
    // gcd / lcm は int 専用 (定数専用)。
    assert_eq!(ev("gcd", &[i(12), i(18)]), Ok(i(6)));
    assert_eq!(ev("gcd", &[i(-12), i(18)]), Ok(i(6)));
    assert_eq!(ev("gcd", &[i(0), i(0)]), Ok(i(0)));
    assert_eq!(ev("lcm", &[i(4), i(6)]), Ok(i(12)));
    assert_eq!(ev("lcm", &[i(0), i(6)]), Ok(i(0)));
    assert_eq!(
        ev("lcm", &[i(i64::MAX), i(2)]),
        Err(ConstEvalError::Overflow)
    );
    assert_eq!(
        ev("gcd", &[f(1.0), i(2)]),
        Err(ConstEvalError::UnsupportedOperands)
    );
    // 結果型規則。
    assert!(math_builtin("sqrt").unwrap().kind.result_is_float(false));
    assert!(!math_builtin("floor").unwrap().kind.result_is_float(true));
    assert!(math_builtin("abs").unwrap().kind.result_is_float(true));
    assert!(!math_builtin("abs").unwrap().kind.result_is_float(false));
    assert!(math_builtin("gcd").unwrap().kind.const_only());
    assert_eq!(math_builtin("clamp").unwrap().params, &["a", "b", "c"]);
}

#[test]
fn string_builtin_const_eval() {
    let s = |v: &str| ConstValue::Str(v.to_owned());
    let ev = |name: &str, args: &[ConstValue]| {
        let b = string_builtin(name).expect(name);
        eval_string_const(b.kind, args)
    };
    assert_eq!(ev("concat", &[s("a"), s("b"), s("-")]), Some(Ok(s("a-b"))));
    // substring は Python スライス (負添字・範囲外クランプ)。
    assert_eq!(
        ev(
            "substring",
            &[s("hello"), ConstValue::Int(1), ConstValue::Int(3)]
        ),
        Some(Ok(s("el")))
    );
    assert_eq!(
        ev(
            "substring",
            &[s("hello"), ConstValue::Int(-3), ConstValue::Int(99)]
        ),
        Some(Ok(s("llo")))
    );
    assert_eq!(
        ev(
            "substring",
            &[s("hello"), ConstValue::Int(3), ConstValue::Int(1)]
        ),
        Some(Ok(s("")))
    );
    // length はコードポイント数。
    assert_eq!(ev("length", &[s("あいう")]), Some(Ok(ConstValue::Int(3))));
    assert_eq!(ev("trim", &[s("  x\n"), s("Both")]), Some(Ok(s("x"))));
    assert_eq!(ev("trim", &[s("  x  "), s("Left")]), Some(Ok(s("x  "))));
    assert_eq!(
        ev("convert_case", &[s("AbC"), s("lowercase")]),
        Some(Ok(s("abc")))
    );
    assert_eq!(
        ev("convert_case", &[s("aBC"), s("UPPERCASE")]),
        Some(Ok(s("ABC")))
    );
    assert_eq!(
        ev("convert_case", &[s("hELLO"), s("Capitalize")]),
        Some(Ok(s("Hello")))
    );
    // Title Case は畳まない (ノードへ低下)。
    assert_eq!(ev("convert_case", &[s("hi there"), s("Title Case")]), None);
    assert_eq!(
        ev("replace", &[s("aaa"), s("a"), s("b")]),
        Some(Ok(s("bbb")))
    );
    assert_eq!(
        ev("contains", &[s("Hello"), s("ELL"), ConstValue::Bool(false)]),
        Some(Ok(ConstValue::Bool(true)))
    );
    assert_eq!(
        ev(
            "compare",
            &[s("abc"), s("ab"), s("Starts With"), ConstValue::Bool(true)]
        ),
        Some(Ok(ConstValue::Bool(true)))
    );
    assert_eq!(
        ev("join", &[ConstValue::List(vec![s("a"), s("b")]), s(", ")]),
        Some(Ok(s("a, b")))
    );
    // format は単純プレースホルダのみ畳む。書式指定は畳まない。
    assert_eq!(
        ev(
            "format",
            &[s("{a} and {b}"), ConstValue::List(vec![s("x"), s("y")])]
        ),
        Some(Ok(s("x and y")))
    );
    assert_eq!(
        ev("format", &[s("{{a}}"), ConstValue::List(vec![])]),
        Some(Ok(s("{a}")))
    );
    assert_eq!(
        ev("format", &[s("{a:>5}"), ConstValue::List(vec![s("x")])]),
        None
    );
    // 正規表現系は常にノード低下。
    assert_eq!(
        ev("regex_match", &[s("abc"), s("b"), ConstValue::Bool(true)]),
        None
    );
    // パラメータ既定値と mode 語彙。
    assert_eq!(
        string_param_default(StringKind::Trim, "mode"),
        Some(s("Both"))
    );
    assert_eq!(
        string_mode_options(StringKind::Compare),
        Some(&["Starts With", "Ends With", "Equal"][..])
    );
    assert!(string_param_is_list(StringKind::Join, "values"));
    assert_eq!(
        string_node_input_name(StringKind::Replace, "replacement"),
        "replace"
    );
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
        return_outputs: Vec::new(),
    };
    assert!(topological_order(&graph).is_err());
}
