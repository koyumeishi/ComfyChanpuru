    use super::*;
    use serde_json::json;

    fn fixture() -> Value {
        json!({
            "KSampler": {
                "input": {
                    "required": {
                        "model": ["MODEL", {}],
                        "seed": ["INT", {"default": 0, "min": 0, "max": 18446744073709551615u64, "control_after_generate": true}],
                        "steps": ["INT", {"default": 20, "min": 1, "max": 10000}],
                        "cfg": ["FLOAT", {"default": 8.0, "min": 0.0, "max": 100.0, "step": 0.1}],
                        "sampler_name": [["euler", "heun", "dpmpp_2m"]],
                        "scheduler": ["COMBO", {"options": ["normal", "karras"]}],
                        "denoise": ["FLOAT", {"default": 1.0, "min": 0.0, "max": 1.0, "step": 0.01}],
                        "positive": ["CONDITIONING", {}]
                    },
                    "optional": {
                        "latent_image": ["LATENT", {}],
                        "enable_preview": [["enable", "disable"]]
                    },
                    "hidden": {
                        "unique_id": ["STRING", {}],
                        "prompt": ["STRING", {}]
                    }
                },
                "input_order": {
                    "required": ["model", "seed", "steps", "cfg", "sampler_name", "scheduler", "denoise", "positive"],
                    "optional": ["latent_image", "enable_preview"]
                },
                "output": ["LATENT"],
                "output_name": ["LATENT"],
                "name": "KSampler",
                "display_name": "KSampler",
                "category": "sampling"
            },
            "LoadImageOutput": {
                "input": {
                    "required": {
                        "image": ["COMBO", {"remote": {"route": "/internal/files/output"}}]
                    }
                },
                "output": ["IMAGE"],
                "output_name": ["IMAGE"]
            }
        })
    }

    fn input<'a>(set: &'a SchemaSet, class: &str, name: &str) -> &'a InputSpec {
        let node = set.get(class).expect("node must exist");
        node.inputs_required
            .iter()
            .chain(node.inputs_optional.iter())
            .find(|i| i.name == name)
            .unwrap_or_else(|| panic!("input {name} must exist"))
    }

    #[test]
    fn normalizes_int_range_and_control_after_generate() {
        let set = normalize_object_info(&fixture());
        match &input(&set, "KSampler", "seed").kind {
            InputKind::Widget {
                ty: TypeRef::Int,
                spec,
            } => {
                assert!(spec.control_after_generate);
                assert_eq!(spec.default, Some(ConstValue::Int(0)));
                let range = spec.range.as_ref().expect("range");
                assert_eq!(range.min, Some(ConstValue::Int(0)));
            }
            other => panic!("seed should be INT widget, got {other:?}"),
        }
    }

    #[test]
    fn normalizes_old_and_new_combo_forms() {
        let set = normalize_object_info(&fixture());
        let old = &input(&set, "KSampler", "sampler_name").kind;
        let new = &input(&set, "KSampler", "scheduler").kind;
        for kind in [old, new] {
            assert!(
                matches!(
                    kind,
                    InputKind::Widget {
                        ty: TypeRef::Enum { .. },
                        ..
                    }
                ),
                "combo must normalize to Enum, got {kind:?}"
            );
        }
    }

    #[test]
    fn absorbs_bool_enum_combo() {
        let set = normalize_object_info(&fixture());
        match &input(&set, "KSampler", "enable_preview").kind {
            InputKind::Widget {
                ty: TypeRef::Bool,
                spec,
            } => {
                let map = spec.bool_map.as_ref().expect("bool_map");
                assert_eq!(map.on, "enable");
                assert_eq!(map.off, "disable");
            }
            other => panic!("enable/disable combo should absorb to bool, got {other:?}"),
        }
    }

    #[test]
    fn remote_combo_becomes_remote_type() {
        let set = normalize_object_info(&fixture());
        match &input(&set, "LoadImageOutput", "image").kind {
            InputKind::Widget {
                ty: TypeRef::RemoteCombo,
                spec,
            } => {
                assert!(spec.remote && spec.dynamic);
            }
            other => panic!("remote COMBO expected, got {other:?}"),
        }
    }

    #[test]
    fn socket_and_hidden_inputs_are_classified() {
        let set = normalize_object_info(&fixture());
        assert_eq!(
            input(&set, "KSampler", "model").kind,
            InputKind::Socket {
                ty: "MODEL".to_owned()
            }
        );
        let node = set.get("KSampler").expect("KSampler");
        assert!(node.inputs_hidden.contains(&"unique_id".to_owned()));
        assert_eq!(node.input_order[0], "model");
        assert_eq!(node.outputs, vec!["LATENT".to_owned()]);
    }

    #[test]
    fn fingerprint_is_stable_and_sensitive() {
        let base = normalize_object_info(&fixture());
        let again = normalize_object_info(&fixture());
        let fp = base.fingerprint();
        assert!(fp.starts_with("sha256:"));
        assert_eq!(fp.len(), 7 + 64);
        assert_eq!(fp, again.fingerprint());
        assert_eq!(fp, fingerprint(&base));

        let mut changed = base.clone();
        let node = changed.nodes.get_mut("KSampler").expect("KSampler");
        for input in &mut node.inputs_required {
            if input.name == "steps" {
                if let InputKind::Widget { spec, .. } = &mut input.kind {
                    spec.default = Some(ConstValue::Int(30));
                }
            }
        }
        assert_ne!(fp, changed.fingerprint());
    }

    #[test]
    fn normalizes_autogrow_dynamiccombo_and_socketless() {
        let set = normalize_object_info(&json!({
            "GLSLShader": {
                "input": { "required": {
                    "fragment_shader": ["STRING", {"default": "void main(){}"}],
                    "size_mode": ["COMFY_DYNAMICCOMBO_V3", {"options": [
                        {"key": "from_input", "inputs": {"required": {}}},
                        {"key": "custom", "inputs": {"required": {"width": ["INT", {"default": 512}]}}}
                    ]}],
                    "images": ["COMFY_AUTOGROW_V3", {"template": {
                        "input": {"required": {"image": ["IMAGE", {}]}},
                        "prefix": "image", "min": 1, "max": 5
                    }}],
                    "floats": ["COMFY_AUTOGROW_V3", {"template": {
                        "input": {"required": {"float": ["FLOAT", {"default": 0.0, "forceInput": true}]}},
                        "prefix": "u_float", "min": 0, "max": 20
                    }}]
                }},
                "output": ["IMAGE"],
                "output_name": ["IMAGE0"]
            },
            "CurveEditor": {
                "input": { "required": {
                    "curve": ["CURVE", {"default": {"points": [[0.0, 0.0], [1.0, 1.0]]}, "socketless": true}]
                }},
                "output": ["CURVE"],
                "output_name": ["curve"]
            }
        }));

        let glsl = set.get("GLSLShader").expect("GLSLShader");
        let images = input(&set, "GLSLShader", "images");
        let tpl = images.autogrow_template().expect("images autogrow");
        assert_eq!(tpl.prefix, "image");
        assert_eq!(tpl.min, 1);
        assert_eq!(tpl.max, 5);
        assert_eq!(tpl.element_ty, "IMAGE");
        assert!(
            images.ty_is_image() == false,
            "base autogrow itself is a list widget"
        );

        let floats = input(&set, "GLSLShader", "floats");
        let ftpl = floats.autogrow_template().expect("floats autogrow");
        assert_eq!(ftpl.element_ty, "FLOAT");
        assert_eq!(ftpl.min, 0);
        assert_eq!(ftpl.expanded_name(2), "u_float2");

        // `names` 形式 (ComfyMathExpression): prefix は無く展開名は列挙から取る。
        let set2 = normalize_object_info(&json!({
            "ComfyMathExpression": {
                "input": { "required": {
                    "expression": ["STRING", {"default": "a + b"}],
                    "values": ["COMFY_AUTOGROW_V3", {"template": {
                        "input": {"required": {}, "optional": {"value": ["FLOAT,INT,BOOLEAN", {}]}},
                        "names": ["a", "b", "c"], "min": 1
                    }}]
                }},
                "output": ["FLOAT", "INT", "BOOLEAN"],
                "output_name": ["FLOAT", "INT", "BOOL"]
            }
        }));
        let values = input(&set2, "ComfyMathExpression", "values");
        let vtpl = values.autogrow_template().expect("values autogrow");
        assert_eq!(vtpl.names, vec!["a", "b", "c"]);
        assert_eq!(vtpl.expanded_name(0), "a");
        assert_eq!(vtpl.expanded_name(2), "c");
        assert_eq!(vtpl.max, 3);
        assert_eq!(vtpl.element_ty, "FLOAT,INT,BOOLEAN");

        match &input(&set, "GLSLShader", "size_mode").kind {
            InputKind::Widget {
                ty: TypeRef::Enum { options },
                spec,
            } => {
                assert!(spec.dynamic_choices.is_some());
                assert_eq!(options.len(), 2);
                // サブ入力の完全な仕様 (型・必須区分・既定値) が保持されること。
                let custom = spec.dynamic_choice("custom").expect("custom choice");
                assert_eq!(custom.inputs.len(), 1);
                let width = &custom.inputs[0];
                assert_eq!(width.name, "width");
                assert!(width.required);
                match &width.kind {
                    InputKind::Widget {
                        ty: TypeRef::Int,
                        spec: w,
                    } => {
                        assert_eq!(w.default, Some(ConstValue::Int(512)));
                    }
                    other => panic!("width must be INT widget, got {other:?}"),
                }
                let from_input = spec
                    .dynamic_choice("from_input")
                    .expect("from_input choice");
                assert!(from_input.inputs.is_empty());
                // ドットパスの和集合解決。
                assert!(matches!(
                    spec.dynamic_sub_kind(&["width"]),
                    Some(InputKind::Widget {
                        ty: TypeRef::Int,
                        ..
                    })
                ));
            }
            other => panic!("size_mode must be a dynamiccombo Enum widget, got {other:?}"),
        }

        match &input(&set, "CurveEditor", "curve").kind {
            InputKind::Widget {
                ty: TypeRef::Any,
                spec,
            } => {
                assert!(spec.socketless, "CURVE must be socketless widget");
            }
            other => panic!("CurveEditor.curve must be socketless Any widget, got {other:?}"),
        }
        let _ = glsl;
    }

    /// DYNAMICCOMBO のキーが bool ペアでも bool 吸収されず、入れ子サブ入力と
    /// 世代違いの型名 (V4) も同じ形で保持されること。
    #[test]
    fn dynamiccombo_bool_pair_keys_not_absorbed_and_nested() {
        let set = normalize_object_info(&json!({
            "TextGen": {
                "input": { "required": {
                    "sampling_mode": ["COMFY_DYNAMICCOMBO_V3", {"options": [
                        {"key": "on", "inputs": {"required": {"temperature": ["FLOAT", {"default": 0.7}]}}},
                        {"key": "off", "inputs": {"required": {}}}
                    ]}],
                    "format": ["COMFY_DYNAMICCOMBO_V4", {"options": [
                        {"key": "mp4", "inputs": {"required": {"codec": ["COMFY_DYNAMICCOMBO_V3", {"options": [
                            {"key": "h264", "inputs": {"required": {"crf": ["INT", {"default": 18}]}, "optional": {"preset": ["STRING", {}]}}}
                        ]}]}}}
                    ]}]
                }},
                "output": ["IMAGE"],
                "output_name": ["IMAGE"]
            }
        }));
        match &input(&set, "TextGen", "sampling_mode").kind {
            InputKind::Widget {
                ty: TypeRef::Enum { options },
                spec,
            } => {
                assert_eq!(options.len(), 2);
                assert!(
                    spec.bool_map.is_none(),
                    "dynamiccombo keys must not absorb to bool"
                );
            }
            other => panic!("sampling_mode must stay Enum, got {other:?}"),
        }
        let format_spec = match &input(&set, "TextGen", "format").kind {
            InputKind::Widget { spec, .. } => spec,
            other => panic!("format must be widget, got {other:?}"),
        };
        // 入れ子: format.codec.encoding 相当のドットパス解決 (codec の選択肢 h264 の子)。
        assert!(matches!(
            format_spec.dynamic_sub_kind(&["codec"]),
            Some(InputKind::Widget { spec, .. }) if spec.dynamic_choices.is_some()
        ));
        assert!(matches!(
            format_spec.dynamic_sub_kind(&["codec", "crf"]),
            Some(InputKind::Widget {
                ty: TypeRef::Int,
                ..
            })
        ));
        assert!(matches!(
            format_spec.dynamic_sub_kind(&["codec", "preset"]),
            Some(InputKind::Widget {
                ty: TypeRef::Str,
                ..
            })
        ));
        let codec_choice = format_spec
            .dynamic_sub_kind(&["codec"])
            .expect("codec kind");
        match codec_choice {
            InputKind::Widget { spec, .. } => {
                let h264 = spec.dynamic_choice("h264").expect("h264 choice");
                assert!(h264.inputs[0].required, "crf is required");
                assert!(!h264.inputs[1].required, "preset is optional");
            }
            other => panic!("codec must be widget, got {other:?}"),
        }
    }

    /// COMFY_MATCHTYPE_V3 の出力が output_matchtypes で入力に連携されること。
    #[test]
    fn matchtype_output_linkage_is_recorded() {
        let set = normalize_object_info(&json!({
            "ImageBlur": {
                "input": { "required": {
                    "image": ["COMFY_MATCHTYPE_V3", {"template": {"template_id": "input_type", "allowed_types": "IMAGE,MASK"}}]
                }},
                "output": ["COMFY_MATCHTYPE_V3"],
                "output_name": ["blurred"],
                "output_matchtypes": ["input_type"]
            }
        }));
        let node = set.get("ImageBlur").expect("ImageBlur");
        assert_eq!(node.outputs, vec!["*"]);
        assert_eq!(
            node.matchtype_outputs,
            vec![(0, vec!["image".to_owned()])]
        );
        match &node.inputs_required[0].kind {
            InputKind::Socket { ty } => assert_eq!(ty, "IMAGE,MASK"),
            other => panic!("matchtype input must stay multi-type socket, got {other:?}"),
        }
    }

    /// COMFY_DYNAMICGROUP_V3 のテンプレートが保持されること。
    #[test]
    fn dynamicgroup_template_is_retained() {
        let set = normalize_object_info(&json!({
            "LoadLoraModel": {
                "input": { "required": {
                    "model": ["MODEL", {}],
                    "loras": ["COMFY_DYNAMICGROUP_V3", {"template": {"required": {
                        "lora_name": ["COMBO", {"options": []}],
                        "strength": ["FLOAT", {"default": 1.0, "min": -100.0, "max": 100.0}],
                        "enabled": ["BOOLEAN", {"default": true}]
                    }}, "min": 1, "max": 20}]
                }},
                "output": ["MODEL"],
                "output_name": ["MODEL"]
            }
        }));
        match &input(&set, "LoadLoraModel", "loras").kind {
            InputKind::Widget { ty: TypeRef::Any, spec } => {
                let tpl = spec.dynamic_group.as_ref().expect("dynamic_group template");
                assert_eq!(tpl.min, 1);
                assert_eq!(tpl.max, 20);
                assert_eq!(tpl.fields.len(), 3);
                let strength = tpl
                    .fields
                    .iter()
                    .find(|f| f.name == "strength")
                    .expect("strength field");
                assert!(strength.required);
                match &strength.kind {
                    InputKind::Widget { ty: TypeRef::Float, spec: w } => {
                        assert_eq!(w.default, Some(ConstValue::Float(1.0)));
                    }
                    other => panic!("strength must be FLOAT widget, got {other:?}"),
                }
            }
            other => panic!("loras must be Any widget with dynamic_group, got {other:?}"),
        }
    }

    /// 実機の `object_info` (docs/research/fixtures) で正規化が壊れないこと。
    /// フィクスチャは `comfyc nodes sync` で再生成できる。
    #[test]
    fn normalizes_real_object_info_fixture() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../docs/research/fixtures/object_info.json"
        );
        let text = std::fs::read_to_string(path)
            .expect("real object_info fixture must exist (run: comfyc nodes sync)");
        let v: Value = serde_json::from_str(&text).expect("fixture must be valid JSON");
        let set = normalize_object_info(&v);
        assert!(
            set.len() > 1000,
            "expected >1000 classes, got {}",
            set.len()
        );

        // KSampler.seed: control_after_generate が保持される
        let ks = set.get("KSampler").expect("KSampler");
        let seed = ks
            .inputs_required
            .iter()
            .find(|i| i.name == "seed")
            .expect("seed input");
        match &seed.kind {
            InputKind::Widget {
                ty: TypeRef::Int,
                spec,
            } => {
                assert!(
                    spec.control_after_generate,
                    "seed must keep control_after_generate"
                );
            }
            other => panic!("KSampler.seed must be an INT widget, got {other:?}"),
        }

        // LoadImage.image: [[files...], {image_upload: true}] の第2要素が保持される
        let li = set.get("LoadImage").expect("LoadImage");
        let image = li
            .inputs_required
            .iter()
            .find(|i| i.name == "image")
            .expect("image input");
        match &image.kind {
            InputKind::Widget {
                ty: TypeRef::Enum { options },
                spec,
            } => {
                assert!(spec.upload, "LoadImage.image must keep image_upload");
                assert!(
                    options
                        .iter()
                        .any(|o| matches!(o, ConstValue::Str(s) if s == "example.png")),
                    "LoadImage options must contain example.png"
                );
            }
            other => panic!("LoadImage.image must be an enum widget, got {other:?}"),
        }
    }
