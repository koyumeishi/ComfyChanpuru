//! 型検査の内部データ型・環境・Checker 状態。

use super::*;

/// `if` 条件の分類 (文・式共通)。
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum IfCond {
    /// コンパイル時定数条件 (値で枝が確定する)。
    Const(bool),
    /// 既定値の無い param の論理式 (CCP0314 診断済み。両枝を検査する)。
    Toggle,
    /// 実行時条件 (`fn` テンプレートや診断済みの定数でない式)。
    Runtime,
}

/// 型付き式 (型 + 定数値)。
#[derive(Debug, Clone)]
pub(super) struct Typed {
    pub(super) ty: Ty,
    pub(super) konst: Option<ConstValue>,
}

impl Typed {
    pub(super) fn new(ty: Ty) -> Self {
        Typed { ty, konst: None }
    }

    pub(super) fn constant(ty: Ty, value: ConstValue) -> Self {
        Typed {
            ty,
            konst: Some(value),
        }
    }

    pub(super) fn unknown() -> Self {
        Typed {
            ty: Ty::Unknown,
            konst: None,
        }
    }
}

/// ドット付き引数 (`size_mode.width`) として与えられた DYNAMICCOMBO サブ入力。
pub(super) struct DynSubArg {
    /// 親入力名 (`size_mode`)。
    pub(super) parent: String,
    /// 親名を除いた残り (`width`、`codec.encoding.crf`)。
    pub(super) rest: String,
    /// 全名 (`size_mode.width`)。
    pub(super) full: String,
    pub(super) typed: Typed,
    pub(super) name_span: Span,
    pub(super) value_span: Span,
    /// autogrow 展開が可能か (リテラル / 呼び出し / 定数リスト)。
    pub(super) expandable: bool,
}
/// 純粋式の抽象評価結果 (`fn` 呼び出しの定数伝播用)。
#[derive(Debug, Clone)]
pub(super) enum PureEval {
    /// コンパイル時に確定する値まで評価できた。
    Value(ConstValue),
    /// 定数でも失敗でもない (ノード出力など実行時の値)。
    Runtime,
    /// 定数を要求する位置に実行時の値が当たった。
    Blocked,
    /// 定数評価そのものが失敗した (0 除算・オーバーフロー等)。
    Failed(ConstEvalError),
}

/// 1 つの束縛 (未使用警告 CCP0403 用の使用追跡つき)。
pub(super) struct Binding {
    pub(super) name: String,
    pub(super) typed: Typed,
    pub(super) span: Span,
    /// メッセージ用分類 ("graph parameter" / "parameter" / "variable")。
    pub(super) what: &'static str,
    /// 未使用警告の対象か (`for` 変数は対象外)。
    pub(super) report: bool,
    pub(super) used: bool,
    /// `let mut` 束縛か (代入文の対象になれる)。
    pub(super) mutable: bool,
}

/// スコープ付き環境 (字句スコープ。仕様 language §4)。
/// `let` は常に現在のブロックに束縛する: 外側の同名束縛はシャドーイングされ、
/// ブロックを抜けると消える (外側を変更したり外に漏れたりはしない)。
/// 条件に応じた値の差し替えは `if` 式で書く。
pub(super) struct Env {
    pub(super) scopes: Vec<HashMap<String, Binding>>,
}

impl Env {
    pub(super) fn new() -> Self {
        Env {
            scopes: vec![HashMap::new()],
        }
    }

    pub(super) fn push_scope(&mut self) {
        self.scopes.push(HashMap::new());
    }

    /// スコープを捨て、消える束縛を返す (未使用判定用)。
    pub(super) fn pop_scope(&mut self) -> Vec<Binding> {
        self.scopes
            .pop()
            .map(|s| s.into_values().collect())
            .unwrap_or_default()
    }

    /// 残りすべてのスコープを捨てる (宣言終了時の未使用判定用)。
    pub(super) fn finish(&mut self) -> Vec<Binding> {
        let mut out = Vec::new();
        while let Some(scope) = self.scopes.pop() {
            out.extend(scope.into_values());
        }
        out
    }

    pub(super) fn lookup(&mut self, name: &str) -> Option<Typed> {
        self.lookup_binding(name).map(|b| b.typed.clone())
    }

    /// 束縛そのものを参照する (使用として数える)。param 既定値の参照判定用。
    pub(super) fn lookup_binding(&mut self, name: &str) -> Option<&Binding> {
        for scope in self.scopes.iter_mut().rev() {
            if let Some(b) = scope.get_mut(name) {
                b.used = true;
                return Some(b);
            }
        }
        None
    }

    /// 現在可視の束縛名一覧 (「did you mean」候補用)。
    pub(super) fn names(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for scope in self.scopes.iter().rev() {
            for name in scope.keys() {
                if !out.contains(name) {
                    out.push(name.clone());
                }
            }
        }
        out
    }

    /// 現在のブロックに束縛する (外側の同名はシャドーイングされるだけで
    /// 更新されない)。同一ブロック内の再束縛はそのブロックの束縛を置き換える。
    /// 置き換わった旧束縛を返す (未使用でも呼び出し側で警告は出さない)。
    pub(super) fn bind(
        &mut self,
        name: &str,
        value: Typed,
        span: Span,
        what: &'static str,
        report: bool,
        mutable: bool,
    ) -> Option<Binding> {
        self.bind_current(name, value, span, what, report, mutable)
    }

    /// 現在のスコープに束縛する。置き換わった旧束縛を返す。
    pub(super) fn bind_current(
        &mut self,
        name: &str,
        value: Typed,
        span: Span,
        what: &'static str,
        report: bool,
        mutable: bool,
    ) -> Option<Binding> {
        let scope = self.scopes.last_mut()?;
        scope.insert(
            name.to_owned(),
            Binding {
                name: name.to_owned(),
                typed: value,
                span,
                what,
                report,
                used: false,
                mutable,
            },
        )
    }

    /// 可視の束縛を参照する (使用として数えない)。代入検査用。
    pub(super) fn peek(&self, name: &str) -> Option<(Ty, bool)> {
        for scope in self.scopes.iter().rev() {
            if let Some(b) = scope.get(name) {
                return Some((b.typed.ty.clone(), b.mutable));
            }
        }
        None
    }

    /// `let mut` 束縛へ代入する (最も近い可視束縛を更新する)。
    /// 宣言位置や使用済みフラグは保持する。見つからなければ false。
    pub(super) fn assign(&mut self, name: &str, value: Typed) -> bool {
        for scope in self.scopes.iter_mut().rev() {
            if let Some(b) = scope.get_mut(name) {
                b.typed = value;
                return true;
            }
        }
        false
    }
}

#[derive(Debug, Clone)]
pub(super) struct Sig {
    pub(super) params: Vec<(String, Ty, bool)>, // (名前, 型, 既定値あり)
    pub(super) ret: Ty,
}

pub(super) struct Checker<'a> {
    pub(super) schema: &'a SchemaSet,
    pub(super) aliases: HashMap<String, String>,
    pub(super) sigs: HashMap<String, Sig>,
    /// 宣言名 → 宣言本体 (`fn` 呼び出しの定数伝播に使う)。
    pub(super) decls: HashMap<String, Decl>,
    pub(super) diags: Vec<Diagnostic>,
    pub(super) current_decl: String,
    pub(super) current_kind: DeclKind,
    pub(super) output_count: usize,
    /// 宣言ごとに出力ノードを含むか (呼び出し側の CCP0401 判定用、宣言順に依存しない)。
    pub(super) decl_has_output: HashMap<String, bool>,
    /// 現在の `graph` 宣言の param のうち既定値 (定数) を持つもの (issue #40)。
    /// const context 内で `Ident` を既定値として評価するために使う。
    pub(super) param_defaults: HashMap<String, ConstValue>,
    /// const context の評価中は true (param を既定値として定数伝播する)。
    pub(super) const_param_mode: bool,
    /// 現在の `graph` 宣言の bool param のうち既定値 (bool 定数) を持つもの。
    /// `if` 条件のトグル判定用 (param 自体は定数として扱わない)。
    pub(super) bool_toggle_defaults: HashMap<String, bool>,
    /// 既定値の無い bool param (トグル `if` では案内付き CCP0314)。
    pub(super) bool_toggle_missing: HashSet<String>,
    /// bool param への `let` エイリアス (名前 → param 名、既定値あり)。
    pub(super) toggle_aliases: HashMap<String, String>,
    /// 既定値の無い bool param への `let` エイリアス。
    pub(super) toggle_aliases_missing: HashSet<String>,
    /// 現在の `graph` 宣言の `color` param 名 (形式競合の型検査用)。
    pub(super) color_params: HashSet<String>,
    /// color param 名 → 確定した出力形式 (`.to_str` / `int:` 付き `.to_int`)。
    /// 同一 param への異なる形式の使用は CCP0317 (低下層と一致させる)。
    pub(super) color_formats: HashMap<String, String>,
    /// color param への `let` エイリアス (名前 → param 名)。
    pub(super) color_aliases: HashMap<String, String>,
    /// `@allow(...)` 抑制スタック (外側ほど下位)。診断コードの集合の列。
    /// 宣言・文の範囲で push/pop する (仕様 language §8)。
    pub(super) allow_stack: Vec<Vec<String>>,
    /// ファイルスコープの `const` 宣言 (宣言順)。各宣言の環境の基底に束縛され、
    /// パラメータ・ローカル `let` でシャドーイングできる (仕様 language §4)。
    pub(super) consts: Vec<(String, Typed)>,
    /// 名前付き enum 型 (issue #49): enum 名 → バリアント名一覧 (宣言順)。
    pub(super) enum_types: HashMap<String, Vec<String>>,
}

pub(super) const UNROLL_LIMIT: usize = 256;
