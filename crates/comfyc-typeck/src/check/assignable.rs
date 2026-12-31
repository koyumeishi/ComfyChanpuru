//! 代入可能性と型の部分集合判定。

use super::*;

impl<'a> Checker<'a> {
    /// 代入可能性 (代入・戻り値・fn引数・パラメータ既定値共通)。
    pub(super) fn check_assignable(
        &mut self,
        expected: &Ty,
        typed: &Typed,
        span: Span,
        code: &str,
        what: &str,
    ) {
        let exp = expected.unraw().clone();
        let act = typed.ty.unraw().clone();
        let raw = typed.ty.is_raw_like();
        if exp.is_unknown() || act.is_unknown() {
            return;
        }
        if matches!(exp, Ty::Any) || matches!(act, Ty::Any) {
            return;
        }

        // 色型への代入は色としてパース可能な定数文字列に限る (仕様 §3.4 / §7.3)。
        // 代入位置共通 (パラメータ既定値・let 注釈・引数) で CCP0317 を出す。
        if matches!(exp, Ty::Color) && matches!(act, Ty::Str) {
            if let Some(ConstValue::Str(s)) = &typed.konst {
                if is_color_string(s) {
                    return;
                }
                self.diag(
                    "CCP0317",
                    span,
                    format!("{what}: value `{s}` is not a color"),
                );
                return;
            }
        }
        if let (Ty::List(e), Ty::List(a)) = (&exp, &act) {
            if matches!(e.unraw(), Ty::Color) && matches!(a.unraw(), Ty::Str) {
                if let Some(ConstValue::List(items)) = &typed.konst {
                    if items
                        .iter()
                        .all(|v| matches!(v, ConstValue::Str(s) if is_color_string(s)))
                    {
                        return;
                    }
                    self.diag(
                        "CCP0317",
                        span,
                        format!("{what}: list elements must all be color strings"),
                    );
                    return;
                }
            }
        }

        if exp == act {
            return;
        }

        let ok = match (&exp, &act) {
            (Ty::Float, Ty::Int | Ty::Float) => true,
            (Ty::Str, Ty::Enum { .. }) => true,
            (Ty::List(e), Ty::List(a)) => {
                // 要素型の再帰検査は診断位置が同じになるため、構造一致のみで判定する
                e.unraw() == a.unraw() || self.assignable_quiet(e, a)
            }
            (Ty::Tuple(e), Ty::Tuple(a)) => {
                e.len() == a.len()
                    && e.iter()
                        .zip(a.iter())
                        .all(|(x, y)| x.unraw() == y.unraw() || self.assignable_quiet(x, y))
            }
            (Ty::Record(e), Ty::Record(a)) => e.iter().all(|(n, et)| {
                a.iter()
                    .find(|(an, _)| an.eq_ignore_ascii_case(n))
                    .is_some_and(|(_, at)| {
                        et.unraw() == at.unraw() || self.assignable_quiet(et, at)
                    })
            }),
            (Ty::Enum { options }, Ty::Enum { options: ao }) => same_options(options, ao),
            _ => false,
        };

        if ok {
            return;
        }

        // 列挙型への定数文字列のメンバー検査は専用コードにする
        if let Ty::Enum { options } = &exp {
            // 候補が空の Enum は動的候補として扱い、メンバー検査をスキップする。
            if options.is_empty() {
                let ok = matches!(act, Ty::Str | Ty::Enum { .. });
                if ok {
                    return;
                }
            }
            if let Some(ConstValue::Str(s)) = &typed.konst {
                if !raw
                    && !options
                        .iter()
                        .any(|o| schema_const_to_graph(o) == ConstValue::Str(s.clone()))
                {
                    self.diag(
                        "CCP0306",
                        span,
                        format!(
                            "{what}: `{s}` is not a valid variant{}",
                            enum_variant_suffix(s, options)
                        ),
                    );
                    return;
                }
                if raw {
                    return;
                }
            }
        }

        if (matches!(exp, Ty::Int)) && matches!(act, Ty::Float) {
            self.diag(
                "CCP0308",
                span,
                format!(
                    "{what}: expected an integer, found `{act}` (explicit conversion required)"
                ),
            );
            return;
        }

        self.diag(
            code,
            span,
            format!("type mismatch for {what}: expected `{exp}`, found `{act}`"),
        );
    }

    pub(super) fn assignable_quiet(&self, expected: &Ty, actual: &Ty) -> bool {
        // 構造的な再帰判定 (診断は出さない)。List/Tuple/Record の要素検査用。
        let exp = expected.unraw();
        let act = actual.unraw();
        if exp.is_unknown() || act.is_unknown() || exp == act {
            return true;
        }
        matches!(
            (exp, act),
            (Ty::Float, Ty::Int)
                | (Ty::Str, Ty::Enum { .. })
                // 色リテラルは文字列として書くため、list<str> への list<color> の要素は互換とする
                // (逆向き str -> color は定数リストの要素検査でのみ許可し、
                //  実行時の str 変数からは color へ変換しない。直接代入も禁止のまま)。
                | (Ty::Str, Ty::Color)
                | (Ty::Any, _)
                | (_, Ty::Any)
        )
    }
}
