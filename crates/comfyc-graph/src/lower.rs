//! AST → グラフ IR の低下 (lowering)。
//!
//! 仕様: `docs/en/agent/design/01-language.md` §5.2〜§5.7、`02-architecture.md` §5。
//! - 前提: 型検査済み (`comfyc-typeck`)。おかしな入力でも診断を出して続行するが、
//!   正常系では診断ゼロを想定する
//! - `for` / `if` はコンパイル時に展開する。展開上限は既定 256
//!   (`@limit(unroll = N)` アトリビュートで変更可)。超過分は CCP0404
//! - node id はパスベースで決定的: `<graph>/<文脈>/<Class>#<番号>`
//!   (例: `txt2img/for[1]/LatentUpscaleBy#0`)
//! - CSE は別レイヤ (`cse`)。`@no_cse` のノードは対象外
//! - 到達不能ノードは剪定し CCP0402 を出す
//! - bool-enum 吸収済み widget (`bool_map`) はこの段階で文字列へ変換する
//!   (emit 層がスキーマ非依存でいられるようにする)
//! - `seed` 値: `random` → 入力省略、`fixed(n)` / `increment(from)` → 定数化。
//!   ランタイムでの変化は recipe / アプリ側の責務 (M5)
//! - `@bypass(if = …)` は同型の入力を素通しし、`@mute(if = …)` はノードを消す
//!   (条件はコンパイル時定数のみ評価。非定数は CCP0314)
//!
//! モジュール構成:
//! - [`cse`] / 到達不能剪定: グラフ IR の後処理
//! - [`value`]: 低下中の内部値 (`Value`)・環境 (`Env`)・bool 論理式
//! - [`builder`]: `Builder` の状態と低下ライフサイクル (バリアント生成込み)
//! - [`stmt`]: 文・ブロックの低下
//! - [`expr`] / [`call`]: 式の評価と呼び出し式 (メソッド・ライブラリ・ノード)
//! - [`builtins`]: math / string ライブラリ呼び出しと実行時ノード生成
//! - [`node`]: ノード呼び出しの低下と属性条件
//! - [`autogrow`]: autogrow 入力の展開行生成
//! - [`params`] / [`util`]: param 宣言情報の抽出と小さな共通ヘルパ

mod autogrow;
mod builder;
mod builtins;
mod call;
mod cse;
mod expr;
mod node;
mod params;
mod stmt;
mod util;
mod value;

use std::collections::{BTreeMap, HashMap, HashSet};

use comfyc_schema::{InputKind, SchemaSet};
use comfyc_syntax::ast::*;

use crate::{
    valid_widget_plugin_id, ConstValue, CustomWidget, Graph, GraphVariant, InputValue, Node, Param,
};

pub use cse::{cse, prune_unreachable};

use builder::Builder;
use params::*;
use util::*;
use value::*;

/// param 名 → 実行時の入力値 (JSON 値)。compile-per-run の単一入力形式 (issue #40)。
pub type ParamValues = HashMap<String, serde_json::Value>;

/// JSON object を [`ParamValues`] へ変換する。object 以外はエラー。
pub fn parse_param_values(v: &serde_json::Value) -> Result<ParamValues, String> {
    let obj = v
        .as_object()
        .ok_or_else(|| "values must be a JSON object of `<paramName>: <value>`".to_owned())?;
    Ok(obj.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
}

const DEFAULT_UNROLL_LIMIT: usize = 256;
const MAX_CALL_DEPTH: usize = 64;
/// コンパイル時展開の総仕事量と生成ノード数の上限。
/// ヘルパを多重にインライン展開する入力 (指数的膨張) や巨大な生成式で
/// コンパイラが無制限に時間/メモリを使うのを防ぐ (超過分は CCP0404)。
pub const MAX_EXPAND_WORK: usize = 2_000_000;
pub const MAX_GRAPH_NODES: usize = 100_000;
/// recipe toggle バリアントの上限 (`if` 条件に使える bool param の数)。
/// 全組み合わせ (2^n) を recipe に同梱するため小さく抑える。
pub const MAX_TOGGLE_PARAMS: usize = 4;

/// ファイル内の graph 宣言を1つ選び、低下して GraphIR にする。
/// `graph_name` 省略時は最初の graph 宣言。見つからなければ CCP0401。
pub fn lower_file(
    file: &File,
    schema: &SchemaSet,
    graph_name: Option<&str>,
) -> (Option<Graph>, Vec<Diagnostic>) {
    lower_file_with_values(file, schema, graph_name, &ParamValues::new())
}

/// [`lower_file`] に実行時の input values を与えて低下する (issue #40)。
/// param 表の既定値を `values` で置き換えて compile するため、構造分岐
/// (`if` / `for` / 定数演算 / f-string / `.len`) も実値に従って展開される。
pub fn lower_file_with_values(
    file: &File,
    schema: &SchemaSet,
    graph_name: Option<&str>,
    values: &ParamValues,
) -> (Option<Graph>, Vec<Diagnostic>) {
    let decls: Vec<&Decl> = file
        .items
        .iter()
        .filter_map(|i| match i {
            Item::Decl(d) if d.kind == DeclKind::Graph => Some(d),
            _ => None,
        })
        .collect();
    let chosen = match graph_name {
        Some(name) => decls.iter().find(|d| d.name == name).copied(),
        None => decls.first().copied(),
    };
    match chosen {
        Some(decl) => {
            let (graph, diags) = lower_decl_with_values(file, decl, schema, values);
            (Some(graph), diags)
        }
        None => {
            let span = file
                .items
                .first()
                .map(|i| i.span())
                .unwrap_or(Span::new(0, 0));
            (
                None,
                vec![Diagnostic::error(
                    "CCP0401",
                    span,
                    "no graph declaration found in file",
                )],
            )
        }
    }
}

/// 1つの graph 宣言を低下する (CSE + 到達不能剪定込み)。
pub fn lower_decl(file: &File, decl: &Decl, schema: &SchemaSet) -> (Graph, Vec<Diagnostic>) {
    lower_decl_with_values(file, decl, schema, &ParamValues::new())
}

/// [`lower_decl`] に実行時の input values を与えて低下する (issue #40)。
pub fn lower_decl_with_values(
    file: &File,
    decl: &Decl,
    schema: &SchemaSet,
    values: &ParamValues,
) -> (Graph, Vec<Diagnostic>) {
    let mut builder = Builder::new(file, schema, values);
    builder.run(decl)
}

#[cfg(test)]
mod tests;
