//! 診断の emitted / @allow 抑制 / 未使用束縛の警告。

use super::*;

impl<'a> Checker<'a> {
    /// `@allow` スタックのいずれかがこのコードを抑制しているか。
    pub(super) fn is_suppressed(&self, code: &str) -> bool {
        self.allow_stack
            .iter()
            .any(|layer| layer.iter().any(|c| c == code))
    }

    pub(super) fn diag(&mut self, code: &str, span: Span, message: String) {
        if self.is_suppressed(code) {
            return;
        }
        // 同一診断の重複 (回復経路の二重発行など) は 1 件に畳む。
        let d = Diagnostic::error(code, span, message);
        if !self.diags.contains(&d) {
            self.diags.push(d);
        }
    }

    /// 未使用の束縛への警告 (CCP0403)。`_` 始まりは黙示の意図として許す。
    pub(super) fn warn_unused_binding(&mut self, b: &Binding) {
        if !b.report || b.used || b.name.starts_with('_') {
            return;
        }
        self.warn(
            "CCP0403",
            b.span,
            format!("{} `{}` is never used", b.what, b.name),
        );
    }

    /// 捨てられる束縛群への未使用警告。
    pub(super) fn warn_unused_bindings(&mut self, bindings: Vec<Binding>) {
        for b in &bindings {
            self.warn_unused_binding(b);
        }
    }

    /// 位置引数の禁止 (CCP0106)。math ライブラリ関数と `fixed`/`increment` を除く
    /// すべての呼び出しで使う (呼び出し先が分かる型検査層で判定する)。
    pub(super) fn diag_positional(&mut self, span: Span) {
        self.diag(
            "CCP0106",
            span,
            "positional arguments are not allowed; use name = value".to_owned(),
        );
    }

    pub(super) fn warn(&mut self, code: &str, span: Span, message: String) {
        if self.is_suppressed(code) {
            return;
        }
        let d = Diagnostic {
            code: code.to_owned(),
            span,
            message,
            severity: Severity::Warning,
        };
        if !self.diags.contains(&d) {
            self.diags.push(d);
        }
    }
}
