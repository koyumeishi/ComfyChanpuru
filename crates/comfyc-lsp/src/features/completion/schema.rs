//! スキーマ (ノードクラス・引数名・列挙値) に基づく補完候補。

use std::collections::HashSet;

use comfyc_schema::{
    ConstValue as SchemaConst, InputKind, InputSpec, SchemaSet, TypeRef as SchemaTypeRef,
};
use comfyc_syntax::cst::{SyntaxKind, SyntaxNode};
use rowan::NodeOrToken;
use tower_lsp_server::ls_types::*;

use crate::features::cst::{ancestor_of_kind, arg_name, callee_class, sig_children};
use crate::features::display::markdown_doc;
use crate::features::schema_info::{spec_detail, spec_of, spec_of_dotted};

pub(crate) fn class_items(schema: &SchemaSet, prefix: &str) -> Vec<CompletionItem> {
    schema
        .nodes
        .values()
        .filter(|n| n.class.starts_with(prefix))
        .map(|n| {
            let detail = if n.display_name == n.class {
                n.category.clone()
            } else {
                format!("{} · {}", n.display_name, n.category)
            };
            CompletionItem {
                label: n.class.clone(),
                kind: Some(CompletionItemKind::CLASS),
                detail: Some(detail),
                documentation: markdown_doc(&n.description),
                ..Default::default()
            }
        })
        .collect()
}

pub(crate) fn arg_name_items(
    arg_list: &SyntaxNode,
    class: &str,
    schema: &SchemaSet,
) -> Vec<CompletionItem> {
    let Some(ns) = schema.get(class) else {
        return Vec::new();
    };
    let mut used: HashSet<String> = HashSet::new();
    for elem in sig_children(arg_list) {
        if let NodeOrToken::Node(n) = &elem {
            if n.kind() == SyntaxKind::Arg {
                if let Some((name, _)) = arg_name(n) {
                    used.insert(name);
                }
            }
        }
    }
    let mut items = Vec::new();
    let mut pushed: HashSet<String> = HashSet::new();
    for (spec, required) in ns
        .inputs_required
        .iter()
        .map(|s| (s, true))
        .chain(ns.inputs_optional.iter().map(|s| (s, false)))
    {
        if !used.contains(&spec.name) {
            let tooltip = match &spec.kind {
                InputKind::Widget { spec: w, .. } => w.tooltip.clone(),
                _ => None,
            };
            pushed.insert(spec.name.clone());
            items.push(CompletionItem {
                label: spec.name.clone(),
                kind: Some(CompletionItemKind::PROPERTY),
                detail: Some(spec_detail(spec, required)),
                documentation: tooltip.and_then(|t| markdown_doc(&t)),
                ..Default::default()
            });
        }
        // DYNAMICGROUP の行フィールドもドット名で提案する (`loras.0.strength` 等)。
        if let InputKind::Widget { spec: w, .. } = &spec.kind {
            if let Some(tpl) = &w.dynamic_group {
                for idx in [0u32, 1] {
                    if idx >= tpl.max {
                        break;
                    }
                    for f in &tpl.fields {
                        let label = format!("{}.{idx}.{}", spec.name, f.name);
                        if used.contains(&label) || !pushed.insert(label.clone()) {
                            continue;
                        }
                        let tmp = InputSpec {
                            name: label.clone(),
                            kind: f.kind.clone(),
                        };
                        let tooltip = match &f.kind {
                            InputKind::Widget { spec: sw, .. } => sw.tooltip.clone(),
                            _ => None,
                        };
                        items.push(CompletionItem {
                            label,
                            kind: Some(CompletionItemKind::PROPERTY),
                            detail: Some(spec_detail(&tmp, f.required)),
                            documentation: tooltip.and_then(|t| markdown_doc(&t)),
                            ..Default::default()
                        });
                    }
                }
            }
        }
        // DYNAMICCOMBO のサブ入力もドット名で提案する (全選択肢の和集合, 入れ子含む)。
        if let InputKind::Widget { spec: w, .. } = &spec.kind {
            if w.dynamic_choices.is_some() {
                let mut subs: Vec<(String, InputKind, bool, Option<String>)> = Vec::new();
                collect_dynamic_sub_items(w, &spec.name, &mut subs);
                for (label, kind, sub_required, tooltip) in subs {
                    if used.contains(&label) || !pushed.insert(label.clone()) {
                        continue;
                    }
                    let tmp = InputSpec {
                        name: label.clone(),
                        kind,
                    };
                    items.push(CompletionItem {
                        label,
                        kind: Some(CompletionItemKind::PROPERTY),
                        detail: Some(spec_detail(&tmp, sub_required)),
                        documentation: tooltip.and_then(|t| markdown_doc(&t)),
                        ..Default::default()
                    });
                }
            }
        }
    }
    items
}

/// DYNAMICCOMBO のサブ入力 (ドット名, 入れ子含む) を重複除去して集める。
fn collect_dynamic_sub_items(
    w: &comfyc_schema::WidgetSpec,
    prefix: &str,
    out: &mut Vec<(String, InputKind, bool, Option<String>)>,
) {
    let Some(choices) = &w.dynamic_choices else {
        return;
    };
    let mut seen: HashSet<&str> = HashSet::new();
    for choice in choices {
        for sub in &choice.inputs {
            if !seen.insert(sub.name.as_str()) {
                continue;
            }
            let label = format!("{prefix}.{}", sub.name);
            let tooltip = match &sub.kind {
                InputKind::Widget { spec: sw, .. } => sw.tooltip.clone(),
                _ => None,
            };
            out.push((label.clone(), sub.kind.clone(), sub.required, tooltip));
            if let InputKind::Widget { spec: sw, .. } = &sub.kind {
                if sw.dynamic_choices.is_some() {
                    collect_dynamic_sub_items(sw, &label, out);
                }
            }
        }
    }
}

pub(crate) fn enum_items_for_spec(spec: &InputSpec) -> Option<Vec<CompletionItem>> {
    let InputKind::Widget {
        ty: SchemaTypeRef::Enum { options },
        ..
    } = &spec.kind
    else {
        return None;
    };
    let items = options
        .iter()
        .filter_map(|o| match o {
            SchemaConst::Str(s) => Some(CompletionItem {
                label: s.clone(),
                kind: Some(CompletionItemKind::ENUM_MEMBER),
                ..Default::default()
            }),
            _ => None,
        })
        .collect();
    Some(items)
}

pub(crate) fn enum_value_items(
    path: &[SyntaxNode],
    schema: Option<&SchemaSet>,
) -> Option<Vec<CompletionItem>> {
    let schema = schema?;
    let class = ancestor_of_kind(path, SyntaxKind::CallExpr).and_then(callee_class)?;
    let arg = ancestor_of_kind(path, SyntaxKind::Arg)?;
    let (arg_name, _) = arg_name(arg)?;
    let spec = spec_of(schema, &class, &arg_name)
        .cloned()
        .or_else(|| spec_of_dotted(schema, &class, &arg_name))?;
    enum_items_for_spec(&spec)
}
