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

        // 絞り込み型への定数の値域検査 (範囲内ならそのまま受理する)
        match (&exp, &typed.konst) {
            (Ty::RefinedInt { min, max }, Some(ConstValue::Int(v))) => {
                if out_of_range_i64(*v, *min, *max) {
                    self.diag(
                        "CCP0307",
                        span,
                        format!(
                            "{what}: value `{v}` is out of range {}",
                            fmt_range_i64(*min, *max)
                        ),
                    );
                    return;
                }
                return;
            }
            (
                Ty::RefinedFloat {
                    min,
                    max,
                    max_exclusive,
                },
                Some(ConstValue::Float(v)),
            ) => {
                let at_excl_hi = *max_exclusive && max.is_some_and(|m| *v == m);
                if out_of_range_f64(*v, *min, *max) || at_excl_hi {
                    self.diag(
                        "CCP0307",
                        span,
                        format!(
                            "{what}: value `{v}` is out of range {}",
                            fmt_range_f64(*min, *max, *max_exclusive)
                        ),
                    );
                    return;
                }
                return;
            }
            (
                Ty::RefinedFloat {
                    min,
                    max,
                    max_exclusive,
                },
                Some(ConstValue::Int(v)),
            ) => {
                let at_excl_hi = *max_exclusive && max.is_some_and(|m| *v as f64 == m);
                if out_of_range_f64(*v as f64, *min, *max) || at_excl_hi {
                    self.diag(
                        "CCP0307",
                        span,
                        format!(
                            "{what}: value `{v}` is out of range {}",
                            fmt_range_f64(*min, *max, *max_exclusive)
                        ),
                    );
                    return;
                }
                return;
            }
            (Ty::RefinedStr { min_len, max_len }, Some(ConstValue::Str(s))) => {
                let len = s.chars().count();
                let lo_ok = min_len.is_none_or(|m| len >= m);
                let hi_ok = max_len.is_none_or(|m| len <= m);
                if !(lo_ok && hi_ok) {
                    self.diag(
                        "CCP0307",
                        span,
                        format!("{what}: string length {len} is out of range"),
                    );
                    return;
                }
                return;
            }
            _ => {}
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
            (Ty::Int, Ty::RefinedInt { .. }) => true,
            // 定数でない平たい int/float/str から絞り込み型への代入は不可 (証明できない)。
            (
                Ty::RefinedInt {
                    min: emin,
                    max: emax,
                },
                Ty::RefinedInt {
                    min: amin,
                    max: amax,
                },
            ) => i64_subset(*amin, *amax, *emin, *emax),
            (Ty::Float, Ty::Int | Ty::RefinedInt { .. } | Ty::RefinedFloat { .. } | Ty::Float) => {
                true
            }
            (
                Ty::RefinedFloat {
                    min: emin,
                    max: emax,
                    max_exclusive: eexcl,
                },
                Ty::RefinedInt {
                    min: amin,
                    max: amax,
                },
            ) => refined_float_subset(
                amin.map(|v| v as f64),
                amax.map(|v| v as f64),
                false,
                *emin,
                *emax,
                *eexcl,
            ),
            (
                Ty::RefinedFloat {
                    min: emin,
                    max: emax,
                    max_exclusive: eexcl,
                },
                Ty::RefinedFloat {
                    min: amin,
                    max: amax,
                    max_exclusive: aexcl,
                },
            ) => refined_float_subset(*amin, *amax, *aexcl, *emin, *emax, *eexcl),
            (Ty::Str, Ty::RefinedStr { .. }) => true,
            (Ty::Str, Ty::Enum { .. }) => true,
            (
                Ty::RefinedStr {
                    min_len: emin,
                    max_len: emax,
                },
                Ty::RefinedStr {
                    min_len: amin,
                    max_len: amax,
                },
            ) => {
                let lo_ok = match (amin, emin) {
                    (_, None) => true,
                    (Some(a), Some(e)) => a >= e,
                    (None, Some(_)) => false,
                };
                let hi_ok = match (amax, emax) {
                    (_, None) => true,
                    (Some(a), Some(e)) => a <= e,
                    (None, Some(_)) => false,
                };
                lo_ok && hi_ok
            }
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
                let ok = matches!(act, Ty::Str | Ty::RefinedStr { .. } | Ty::Enum { .. });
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

        if (matches!(exp, Ty::Int | Ty::RefinedInt { .. }))
            && matches!(act, Ty::Float | Ty::RefinedFloat { .. })
        {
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
                | (Ty::Float, Ty::RefinedInt { .. })
                | (Ty::Float, Ty::RefinedFloat { .. })
                | (Ty::Int, Ty::RefinedInt { .. })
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
