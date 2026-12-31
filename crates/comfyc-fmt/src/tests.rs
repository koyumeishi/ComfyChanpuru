use super::*;

fn fmt(src: &str) -> String {
    format_source(src).unwrap_or_else(|d| panic!("must format: {d:?}"))
}

#[test]
fn record_literal_formats_inline() {
    let src =
        "pub fn pair() -> {image: IMAGE, path: str} {\n    {image: img, path: \"x.png\"}\n}\n";
    let expected =
        "pub fn pair() -> {image: IMAGE, path: str} {\n    {image: img, path: \"x.png\"}\n}\n";
    assert_eq!(fmt(src), expected);
    assert_eq!(fmt(expected), expected, "canonical form must be idempotent");
}

#[test]
fn comments_are_preserved_in_place() {
    let src = r#"use comfy.nodes as n;

/// 2 パス txt2img の例
pub graph txt2img(prompt: str) -> Image {
    // checkpoint を読む
    let ckpt = n.CheckpointLoaderSimple(ckpt_name = "m.safetensors");  // モデル指定
    // 空白行前のコメント
    let pos = n.CLIPTextEncode(text = prompt, clip = ckpt.clip);
    pos  // 末尾補足
}
"#;
    let expected = r#"use comfy.nodes as n;

/// 2 パス txt2img の例
pub graph txt2img(prompt: str) -> Image {
    // checkpoint を読む
    let ckpt = n.CheckpointLoaderSimple(ckpt_name = "m.safetensors");  // モデル指定
    // 空白行前のコメント
    let pos = n.CLIPTextEncode(text = prompt, clip = ckpt.clip);
    pos  // 末尾補足
}
"#;
    assert_eq!(fmt(src), expected);
    assert_eq!(fmt(expected), expected, "canonical form must be idempotent");
}

#[test]
fn comments_survive_in_all_positions() {
    let src = concat!(
            "// ファイル冒頭\n",
            "use comfy.nodes as n // 標準ノード\n",
            "\n",
            "pub graph g() -> Image {\n",
            "    // 最初の文の前\n",
            "    let img = n.LoadImage(image = \"x.png\")\n",
            "    for i in 0..2 {\n",
            "        // ループ内\n",
            "        let up = n.ImageScaleBy(image = img.image, upscale_method = \"nearest-exact\", scale_by = 2.0) // 拡大\n",
            "    }\n",
            "    img\n",
            "}\n",
            "// ファイル末尾のコメント\n",
        );
    let once = fmt(src);
    for c in [
        "// ファイル冒頭",
        "// 標準ノード",
        "// 最初の文の前",
        "// ループ内",
        "// 拡大",
        "// ファイル末尾のコメント",
    ] {
        assert_eq!(
            once.matches(c).count(),
            1,
            "{c} must appear once in:\n{once}"
        );
    }
    assert_eq!(fmt(&once), once, "formatting must be idempotent");
}

#[test]
fn comments_in_empty_blocks_and_comment_only_files() {
    let out = fmt("pub fn f() {\n    // 何もしない\n}\n");
    assert!(out.contains("// 何もしない"), "{out}");
    assert_eq!(fmt(&out), out, "empty-block comment must be idempotent");

    let only = fmt("// コメントだけ\n// 2 行目\n");
    assert_eq!(only, "// コメントだけ\n// 2 行目\n");
}

#[test]
fn param_comments_stay_with_params_in_multiline_header() {
    let src = "pub graph g(\n    // プロンプト本体\n    prompt: str,\n    negative_prompt: str = \"\",\n    width: int<64..=2048> = 512,\n    height: int<64..=2048> = 512,\n    steps: int = 20,\n) -> Image {\n    prompt\n}\n";
    let out = fmt(src);
    assert!(
        out.contains("    // プロンプト本体\n    prompt: str,"),
        "param comment must stay above its param:\n{out}"
    );
    assert_eq!(fmt(&out), out, "formatting must be idempotent");
}

#[test]
fn wrapped_call_args_are_indented() {
    // 折り返した呼び出しの引数が文頭インデント+4で揃うこと (実機報告の再現)
    let src = r#"pub graph img2img(prompt: str, denoise: float = 0.6, seed: seed = random) -> Image {
    let ckpt = n.CheckpointLoaderSimple(ckpt_name = "v1-5-pruned-emaonly.safetensors");
    let img = n.LoadImage(image = "example.png");
    let pos = n.CLIPTextEncode(text = prompt, clip = ckpt.clip);
    let neg = n.CLIPTextEncode(text = "blurry, low quality", clip = ckpt.clip);
    let latent = n.VAEEncode(pixels = img.image, vae = ckpt.vae);
    let latent = n.KSampler(
        model = ckpt.model,
        positive = pos,
        negative = neg,
        latent_image = latent,
        seed = seed,
        steps = 20,
        cfg = 7.0,
        sampler_name = "euler",
        scheduler = "normal",
        denoise = denoise,
    );
    let image = n.VAEDecode(samples = latent, vae = ckpt.vae);
    n.SaveImage(images = image, filename_prefix = "img2img");
    image
}
"#;
    let out = fmt(src);
    assert!(
        out.contains(
            "    let latent = n.KSampler(\n        model = ckpt.model,\n        positive = pos,\n"
        ),
        "wrapped args must be indented by 8:\n{out}"
    );
    assert!(
        out.contains("        denoise = denoise,\n    );\n"),
        "closing paren back at statement indent:\n{out}"
    );
    assert_eq!(fmt(&out), out, "formatted output must be idempotent");
}

#[test]
fn let_is_required_and_type_hint_is_preserved() {
    // 型注釈は let でのみ書ける。欠けた `;` は補われる。
    // 裸の代入 (`b = 2;`) は代入文としてそのまま整形される (let は補われない)。
    let src = "pub graph g() -> int {\n    let mut b = 1\n    b = 2\n    let steps: int = 20\n    let a = b + steps\n    a\n}\n";
    let expected = r"pub graph g() -> int {
    let mut b = 1;
    b = 2;
    let steps: int = 20;
    let a = b + steps;
    a
}
";
    assert_eq!(fmt(src), expected);
    assert_eq!(fmt(expected), expected, "canonical form must be idempotent");
}

#[test]
fn messy_input_becomes_canonical() {
    let src = "use comfy.nodes as n\npub graph g( a:str,b:int=3 )->Image{let ckpt=n.CheckpointLoaderSimple(ckpt_name=\"x\") let image=n.VAEDecode(samples=ckpt.clip,vae=ckpt.vae) image}";
    let expected = r#"use comfy.nodes as n;

pub graph g(a: str, b: int = 3) -> Image {
    let ckpt = n.CheckpointLoaderSimple(ckpt_name = "x");
    let image = n.VAEDecode(samples = ckpt.clip, vae = ckpt.vae);
    image
}
"#;
    assert_eq!(fmt(src), expected);
}

const SAMPLE: &str = r#"use comfy.nodes as n;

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
    let latent = n.KSampler(
        model = ckpt.model,
        positive = pos,
        latent_image = latent,
        seed = seed,
        steps = 20,
        cfg = 8.0,
        sampler_name = "euler",
        scheduler = "normal",
        denoise = 1.0,
    );
    for scale in [1.5, 2.0] {
        let up = n.LatentUpscaleBy(samples = latent, scale_by = scale);
        n.SaveImage(
            images = n.VAEDecode(samples = up, vae = ckpt.vae),
            filename_prefix = f"x{scale}",
        );
    }
    @bypass(if = true)
    let image = n.VAEDecode(samples = latent, vae = ckpt.vae);
    n.SaveImage(images = image, filename_prefix = "hires");
    image
}
"#;

#[test]
fn formatting_is_idempotent_and_preserves_shape() {
    let once = fmt(SAMPLE);
    let twice = fmt(&once);
    assert_eq!(once, twice, "formatting must be idempotent");
    // 再パースも診断なし
    let (file, diags) = comfyc_syntax::parse_source(&once);
    assert!(diags.is_empty(), "{diags:?}");
    assert_eq!(file.items.len(), 2);
    // 構造が残っていること
    for needle in [
        "/// 2 パス txt2img\npub graph txt2img(",
        "pub graph txt2img(",
        "for scale in [1.5, 2.0] {",
        "@bypass(if = true)",
        "f\"x{scale}\"",
        "    image\n}",
    ] {
        assert!(once.contains(needle), "missing {needle:?} in:\n{once}");
    }
}

#[test]
fn long_calls_wrap_one_arg_per_line() {
    let out = fmt(SAMPLE);
    // KSampler の長い呼び出しは複数行になること
    assert!(
        out.contains("model = ckpt.model,\n"),
        "args must wrap:\n{out}"
    );
    assert!(
        out.contains("sampler_name = \"euler\""),
        "args must be present:\n{out}"
    );
}

#[test]
fn precedence_parens_are_preserved() {
    let src = r"pub fn f(a: int, b: int, c: int) {
    let x = (a + b) * c;
}
";
    let out = fmt(src);
    assert!(out.contains("(a + b) * c"), "parens must be kept: {out}");
    let src2 = r"pub fn f(a: int, b: int, c: int) {
    let x = a + b * c;
}
";
    let out2 = fmt(src2);
    assert!(out2.contains("a + b * c"), "no parens needed: {out2}");
    assert!(
        !out2.contains("(b * c)"),
        "redundant parens must be dropped: {out2}"
    );
}

#[test]
fn range_arithmetic_roundtrips() {
    // 範囲は最弱に結合する: `0..2 * 2` は `0..(2 * 2)` のまま保たれる
    let src = r"pub graph g() -> int {
    for i in 0 .. (2 * 2) {
        let x = i;
    }
    1
}
";
    let out = fmt(src);
    assert!(
        out.contains("for i in 0 .. (2 * 2) {"),
        "range end arithmetic: {out}"
    );
    assert_eq!(fmt(&out), out, "formatted output must be idempotent");
    // 範囲自体が被演算子の場合は括弧が残る (`(0..3) * 2` は再解釈されない)
    let src2 = r"pub fn f() {
    let x = (0 .. 3) * 2;
}
";
    let out2 = fmt(src2);
    assert!(
        out2.contains("(0 .. 3) * 2"),
        "range operand parens: {out2}"
    );
    assert_eq!(fmt(&out2), out2, "formatted output must be idempotent");
}

#[test]
fn math_positional_arguments_roundtrip() {
    let src = "pub graph g(width: int) -> int {\n    math.add(width, 768)\n}\n";
    let out = fmt(src);
    assert!(
        out.contains("math.add(width, 768)"),
        "positional math args: {out}"
    );
    assert_eq!(fmt(&out), out, "formatted output must be idempotent");
}

#[test]
fn if_expression_and_const_format_stably() {
    let src = r#"use comfy.nodes as n;
const CKPT="m.safetensors";
pub graph g(flag: bool = true) -> Image {
let latent = n.EmptyLatentImage(width = 512, height = 512, batch_size = 1);
let latent = if flag { n.LatentUpscaleBy(samples = latent, upscale_method = "nearest-exact", scale_by = 1.5) } else { latent };
let ckpt = n.CheckpointLoaderSimple(ckpt_name = CKPT);
let image = n.VAEDecode(samples = latent, vae = ckpt.vae);
n.SaveImage(images = image, filename_prefix = "x");
image
}
"#;
    let expected = r#"use comfy.nodes as n;

const CKPT = "m.safetensors";

pub graph g(flag: bool = true) -> Image {
    let latent = n.EmptyLatentImage(width = 512, height = 512, batch_size = 1);
    let latent = if flag {
        n.LatentUpscaleBy(samples = latent, upscale_method = "nearest-exact", scale_by = 1.5)
    } else {
        latent
    };
    let ckpt = n.CheckpointLoaderSimple(ckpt_name = CKPT);
    let image = n.VAEDecode(samples = latent, vae = ckpt.vae);
    n.SaveImage(images = image, filename_prefix = "x");
    image
}
"#;
    assert_eq!(fmt(src), expected);
    assert_eq!(fmt(expected), expected, "canonical form must be idempotent");
}

#[test]
fn enum_decl_formats_stably() {
    // issue #49: enum 宣言は正規形に整形され、冪等でもある。
    let src = "use comfy.nodes as n;\nenum Style{Pop,Realistic, Anime}\npub graph g(s: Style = Style.Pop) -> Image {\n    s\n}\n";
    let expected = "use comfy.nodes as n;\n\nenum Style {\n    Pop,\n    Realistic,\n    Anime,\n}\n\npub graph g(s: Style = Style.Pop) -> Image {\n    s\n}\n";
    assert_eq!(fmt(src), expected);
    assert_eq!(fmt(expected), expected, "canonical form must be idempotent");
}

#[test]
fn else_if_chain_flattens_in_if_expression() {
    let src = "pub fn f(a: bool, b: bool) -> int {\n    if a {\n        1\n    } else if b {\n        2\n    } else {\n        3\n    }\n}\n";
    let out = fmt(src);
    assert!(out.contains("} else if b {"), "else-if flatten: {out}");
    assert_eq!(fmt(&out), out, "formatted output must be idempotent");
}

#[test]
fn syntax_error_is_returned() {
    let err = format_source("pub graph g( { ");
    assert!(err.is_err());
}

#[test]
fn raw_string_literal_keeps_multiline_form() {
    // raw string (GLSL シェーダ等の複数行リテラル) は `\n` に潰されず
    // 原文の行構造・内容ごと維持される。
    let src = r##"use comfy.nodes as n;

pub graph g() -> str {
    let s = r#"precision highp float;
void main() {
    gl_FragColor = vec4(1.0);
}"#;
    s
}
"##;
    let expected = src;
    assert_eq!(fmt(src), expected);
    assert_eq!(fmt(expected), expected, "raw string must stay verbatim");
}

#[test]
fn raw_string_keeps_hash_count_and_single_line_form() {
    // `"#` を含む内容にはハッシュ 2 個が必要。ハッシュ数も原文のまま維持する。
    // 1 行の raw string も raw のまま (通常文字列には戻さない)。
    let src = r###"pub graph g() -> str {
    let a = r##"x"#y"##;
    let b = r"z";
    a
}
"###;
    let expected = src;
    assert_eq!(fmt(src), expected);
    assert_eq!(fmt(expected), expected, "raw string must stay verbatim");
}

#[test]
fn regular_string_with_newline_escape_stays_escaped() {
    // raw string でない通常文字列の `\n` は従来どおりエスケープのまま。
    let src = "pub graph g() -> str {\n    let s = \"a\\nb\";\n    s\n}\n";
    let expected = src;
    assert_eq!(fmt(src), expected);
    assert_eq!(fmt(expected), expected, "canonical form must be idempotent");
}

#[test]
fn raw_string_argument_wraps_call_and_keeps_lines() {
    // raw string を含む呼び出しは折り返し形式になり、引数の raw string は維持される。
    let src = r##"pub graph g() -> Image {
    let out = n.GLSLShader(
        fragment_shader = r#"void main() {
    gl_FragColor = vec4(1.0);
}"#,
    );
    out
}
"##;
    let expected = src;
    assert_eq!(fmt(src), expected);
    assert_eq!(fmt(expected), expected, "raw string must stay verbatim");
}
