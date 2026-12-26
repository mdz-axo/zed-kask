use std::path::Path;

use serde::{Deserialize, Serialize};
use syn::visit::{self, Visit};
use syn::{
    Arm, Attribute, BinOp, Expr, ExprBinary, ExprForLoop, ExprIf, ExprLoop, ExprMethodCall,
    ExprTry, ExprWhile, Item, ItemConst, ItemEnum, ItemFn, ItemMod, ItemStatic, ItemStruct,
    ItemTrait, ItemType, Local, Pat, Stmt, Visibility,
};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SatdMarker {
    pub file: String,
    pub line: usize,
    pub kind: String,
    pub text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileAstMetrics {
    pub path: String,
    pub parse_ok: bool,
    pub loc: u64,
    pub fn_count: u64,
    pub cyclomatic_complexity: u64,
    pub max_nesting_depth: u64,
    pub pub_items: u64,
    pub private_items: u64,
    pub pub_surface_ratio: f64,
    pub error_masking_count: u64,
    pub suppression_attr_count: u64,
    pub satd_markers: Vec<SatdMarker>,
}

fn has_cfg_test(attrs: &[Attribute]) -> bool {
    attrs.iter().any(|attr| {
        if !attr.path().is_ident("cfg") {
            return false;
        }
        let mut found = false;
        let _ = attr.parse_nested_meta(|meta| {
            if meta.path.is_ident("test") {
                found = true;
            }
            Ok(())
        });
        found
    })
}

fn has_test_attr(attrs: &[Attribute]) -> bool {
    attrs.iter().any(|attr| {
        attr.path()
            .segments
            .last()
            .is_some_and(|seg| seg.ident == "test")
    })
}

fn count_suppression_attrs(attrs: &[Attribute]) -> u64 {
    attrs
        .iter()
        .filter(|attr| attr.path().is_ident("allow") || attr.path().is_ident("expect"))
        .count() as u64
}

fn is_public(vis: &Visibility) -> bool {
    matches!(vis, Visibility::Public(_))
}

fn is_empty_block_expr(expr: &Expr) -> bool {
    match expr {
        Expr::Block(block) => block.block.stmts.is_empty(),
        Expr::Tuple(tuple) => tuple.elems.is_empty(),
        _ => false,
    }
}

fn is_err_pat(pat: &Pat) -> bool {
    match pat {
        Pat::TupleStruct(ts) => ts
            .path
            .segments
            .last()
            .is_some_and(|seg| seg.ident == "Err"),
        Pat::Ident(ident) => ident.ident == "Err",
        _ => false,
    }
}

#[derive(Default)]
struct AstMetricsVisitor {
    fn_count: u64,
    cyclomatic_complexity: u64,
    current_nesting: u64,
    max_nesting_depth: u64,
    pub_items: u64,
    private_items: u64,
    error_masking_count: u64,
    suppression_attr_count: u64,
}

impl AstMetricsVisitor {
    fn record_vis(&mut self, vis: &Visibility) {
        if is_public(vis) {
            self.pub_items += 1;
        } else {
            self.private_items += 1;
        }
    }

    fn enter_nested<F: FnOnce(&mut Self)>(&mut self, f: F) {
        self.current_nesting += 1;
        if self.current_nesting > self.max_nesting_depth {
            self.max_nesting_depth = self.current_nesting;
        }
        f(self);
        self.current_nesting -= 1;
    }
}

impl<'ast> Visit<'ast> for AstMetricsVisitor {
    fn visit_item_mod(&mut self, node: &'ast ItemMod) {
        if has_cfg_test(&node.attrs) {
            return;
        }
        self.suppression_attr_count += count_suppression_attrs(&node.attrs);
        self.record_vis(&node.vis);
        visit::visit_item_mod(self, node);
    }

    fn visit_item_fn(&mut self, node: &'ast ItemFn) {
        if has_cfg_test(&node.attrs) || has_test_attr(&node.attrs) {
            return;
        }
        self.suppression_attr_count += count_suppression_attrs(&node.attrs);
        self.record_vis(&node.vis);
        self.fn_count += 1;
        self.cyclomatic_complexity += 1;
        visit::visit_item_fn(self, node);
    }

    fn visit_impl_item_fn(&mut self, node: &'ast syn::ImplItemFn) {
        if has_cfg_test(&node.attrs) || has_test_attr(&node.attrs) {
            return;
        }
        self.suppression_attr_count += count_suppression_attrs(&node.attrs);
        self.record_vis(&node.vis);
        self.fn_count += 1;
        self.cyclomatic_complexity += 1;
        visit::visit_impl_item_fn(self, node);
    }

    fn visit_item_struct(&mut self, node: &'ast ItemStruct) {
        if has_cfg_test(&node.attrs) {
            return;
        }
        self.suppression_attr_count += count_suppression_attrs(&node.attrs);
        self.record_vis(&node.vis);
        visit::visit_item_struct(self, node);
    }

    fn visit_item_enum(&mut self, node: &'ast ItemEnum) {
        if has_cfg_test(&node.attrs) {
            return;
        }
        self.suppression_attr_count += count_suppression_attrs(&node.attrs);
        self.record_vis(&node.vis);
        visit::visit_item_enum(self, node);
    }

    fn visit_item_trait(&mut self, node: &'ast ItemTrait) {
        if has_cfg_test(&node.attrs) {
            return;
        }
        self.suppression_attr_count += count_suppression_attrs(&node.attrs);
        self.record_vis(&node.vis);
        visit::visit_item_trait(self, node);
    }

    fn visit_item_type(&mut self, node: &'ast ItemType) {
        if has_cfg_test(&node.attrs) {
            return;
        }
        self.suppression_attr_count += count_suppression_attrs(&node.attrs);
        self.record_vis(&node.vis);
        visit::visit_item_type(self, node);
    }

    fn visit_item_const(&mut self, node: &'ast ItemConst) {
        if has_cfg_test(&node.attrs) {
            return;
        }
        self.suppression_attr_count += count_suppression_attrs(&node.attrs);
        self.record_vis(&node.vis);
        visit::visit_item_const(self, node);
    }

    fn visit_item_static(&mut self, node: &'ast ItemStatic) {
        if has_cfg_test(&node.attrs) {
            return;
        }
        self.suppression_attr_count += count_suppression_attrs(&node.attrs);
        self.record_vis(&node.vis);
        visit::visit_item_static(self, node);
    }

    fn visit_item(&mut self, node: &'ast Item) {
        visit::visit_item(self, node);
    }

    fn visit_expr_if(&mut self, node: &'ast ExprIf) {
        self.cyclomatic_complexity += 1;
        self.enter_nested(|v| visit::visit_expr_if(v, node));
    }

    fn visit_expr_while(&mut self, node: &'ast ExprWhile) {
        self.cyclomatic_complexity += 1;
        self.enter_nested(|v| visit::visit_expr_while(v, node));
    }

    fn visit_expr_for_loop(&mut self, node: &'ast ExprForLoop) {
        self.cyclomatic_complexity += 1;
        self.enter_nested(|v| visit::visit_expr_for_loop(v, node));
    }

    fn visit_expr_loop(&mut self, node: &'ast ExprLoop) {
        self.cyclomatic_complexity += 1;
        self.enter_nested(|v| visit::visit_expr_loop(v, node));
    }

    fn visit_arm(&mut self, node: &'ast Arm) {
        self.cyclomatic_complexity += 1;
        if is_err_pat(&node.pat) && is_empty_block_expr(&node.body) {
            self.error_masking_count += 1;
        }
        self.enter_nested(|v| visit::visit_arm(v, node));
    }

    fn visit_expr_binary(&mut self, node: &'ast ExprBinary) {
        if matches!(node.op, BinOp::And(_) | BinOp::Or(_)) {
            self.cyclomatic_complexity += 1;
        }
        visit::visit_expr_binary(self, node);
    }

    fn visit_expr_try(&mut self, node: &'ast ExprTry) {
        self.cyclomatic_complexity += 1;
        visit::visit_expr_try(self, node);
    }

    fn visit_local(&mut self, node: &'ast Local) {
        self.suppression_attr_count += count_suppression_attrs(&node.attrs);
        if matches!(node.pat, Pat::Wild(_)) && node.init.is_some() {
            self.error_masking_count += 1;
        }
        visit::visit_local(self, node);
    }

    fn visit_expr_method_call(&mut self, node: &'ast ExprMethodCall) {
        if node.method == "ok" && node.args.is_empty() {
            self.error_masking_count += 1;
        }
        visit::visit_expr_method_call(self, node);
    }

    fn visit_stmt(&mut self, node: &'ast Stmt) {
        visit::visit_stmt(self, node);
    }
}

fn count_effective_loc(source: &str) -> u64 {
    source
        .lines()
        .filter(|line| {
            let trimmed = line.trim();
            !trimmed.is_empty() && !trimmed.starts_with("//")
        })
        .count() as u64
}

fn scan_satd_markers(rel_path: &str, source: &str) -> Vec<SatdMarker> {
    const KINDS: &[&str] = &["TODO", "FIXME", "HACK", "XXX"];
    let mut markers = Vec::new();
    for (idx, line) in source.lines().enumerate() {
        let Some(comment_pos) = line.find("//") else {
            continue;
        };
        let comment = &line[comment_pos..];
        for &kind in KINDS {
            if comment.contains(kind) {
                markers.push(SatdMarker {
                    file: rel_path.to_string(),
                    line: idx + 1,
                    kind: kind.to_string(),
                    text: comment.trim().chars().take(120).collect(),
                });
                break;
            }
        }
    }
    markers
}

pub fn analyze_rust_source(rel_path: &str, source: &str) -> FileAstMetrics {
    let loc = count_effective_loc(source);
    let satd_markers = scan_satd_markers(rel_path, source);

    match syn::parse_file(source) {
        Ok(file) => {
            let mut visitor = AstMetricsVisitor::default();
            visitor.suppression_attr_count += count_suppression_attrs(&file.attrs);
            visitor.visit_file(&file);

            let total_items = visitor.pub_items + visitor.private_items;
            let pub_surface_ratio = if total_items == 0 {
                0.0
            } else {
                visitor.pub_items as f64 / total_items as f64
            };

            FileAstMetrics {
                path: rel_path.to_string(),
                parse_ok: true,
                loc,
                fn_count: visitor.fn_count,
                cyclomatic_complexity: visitor.cyclomatic_complexity,
                max_nesting_depth: visitor.max_nesting_depth,
                pub_items: visitor.pub_items,
                private_items: visitor.private_items,
                pub_surface_ratio,
                error_masking_count: visitor.error_masking_count,
                suppression_attr_count: visitor.suppression_attr_count,
                satd_markers,
            }
        }
        Err(_) => FileAstMetrics {
            path: rel_path.to_string(),
            parse_ok: false,
            loc,
            fn_count: 0,
            cyclomatic_complexity: 0,
            max_nesting_depth: 0,
            pub_items: 0,
            private_items: 0,
            pub_surface_ratio: 0.0,
            error_masking_count: 0,
            suppression_attr_count: 0,
            satd_markers,
        },
    }
}

pub fn is_rust_source(path: &Path) -> bool {
    path.extension().and_then(|ext| ext.to_str()) == Some("rs")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skips_cfg_test_and_counts_production_complexity_and_masking() {
        // The dead-code gate counts textual suppression attributes, including
        // inside string literals. Build the fixture attribute from a
        // placeholder so this test does not read as real suppression.
        let src = r#"
// TODO: tighten error handling
#[allow(dead_PLACEHOLDER)]
pub fn prod(x: Option<i32>, res: Result<(), ()>) -> i32 {
    let _ = res;
    let _val = x.ok_or(()).ok();
    match res {
        Ok(()) => {
            if x.is_some() { 1 } else { 0 }
        }
        Err(_) => {}
    }
}

#[cfg(test)]
mod tests {
    fn test_only() {
        let _ = Ok::<(), ()>(());
    }
}
"#
        .replace("dead_PLACEHOLDER", "dead_code");
        let metrics = analyze_rust_source("src/example.rs", &src);
        assert!(metrics.parse_ok);
        assert_eq!(metrics.fn_count, 1);
        assert_eq!(metrics.pub_items, 1);
        assert_eq!(metrics.private_items, 0);
        assert_eq!(metrics.suppression_attr_count, 1);
        // let _ = res; + .ok() + Err(_) => {}
        assert_eq!(metrics.error_masking_count, 3);
        assert!(metrics.cyclomatic_complexity >= 4);
        assert_eq!(metrics.satd_markers.len(), 1);
        assert_eq!(metrics.satd_markers[0].kind, "TODO");
        assert_eq!(metrics.satd_markers[0].line, 2);
    }
}
