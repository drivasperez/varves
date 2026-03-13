// r[impl metrics.loc]
// r[impl metrics.blank-lines]
// r[impl metrics.functions]
// r[impl metrics.any-count]
// r[impl metrics.imports]
// r[impl metrics.max-cognitive-complexity]
// r[impl metrics.avg-cognitive-complexity]
// r[impl errors.malformed-files]

//! Per-file metric computation.
//!
//! Parses a TypeScript file with oxc and extracts: LOC, blank lines,
//! function count, `any` count, import specifiers, and cognitive complexity.

use std::path::Path;

use oxc_allocator::Allocator;
use oxc_ast::ast::*;
use oxc_ast_visit::walk;
use oxc_ast_visit::Visit;
use oxc_parser::Parser;
use oxc_span::SourceType;
use oxc_syntax::scope::ScopeFlags;

use crate::complexity::compute_complexities;
use crate::types::RawFileMetrics;

/// Parse a TypeScript file and compute all per-file metrics.
///
/// Returns `None` if the file cannot be parsed (a warning is printed to stderr).
pub fn compute_file_metrics(rel_path: &Path, source: &str) -> Option<RawFileMetrics> {
    let allocator = Allocator::default();
    let source_type = source_type_for(rel_path);
    let ret = Parser::new(&allocator, source, source_type).parse();

    if !ret.errors.is_empty() {
        eprintln!(
            "warning: {} parse error(s) in {}, skipping",
            ret.errors.len(),
            rel_path.display()
        );
        return None;
    }

    let loc = source.lines().count();
    let blank_lines = source.lines().filter(|l| l.trim().is_empty()).count();

    let mut counter = MetricCounter::new(source);
    counter.visit_program(&ret.program);

    let complexities = compute_complexities(&ret.program);
    let max_cognitive_complexity = complexities.iter().copied().max().unwrap_or(0);
    let avg_cognitive_complexity = if complexities.is_empty() {
        0.0
    } else {
        let sum: u32 = complexities.iter().sum();
        sum as f64 / complexities.len() as f64
    };

    // Comment analysis: count lines and scan for ts-ignore / ts-expect-error.
    let mut comment_lines: usize = 0;
    let mut ts_ignore_count: usize = 0;
    let mut ts_expect_error_count: usize = 0;
    for comment in &ret.program.comments {
        match comment.kind {
            CommentKind::Line => {
                comment_lines += 1;
            }
            CommentKind::SingleLineBlock => {
                comment_lines += 1;
            }
            CommentKind::MultiLineBlock => {
                let span = comment.span;
                let text = &source[span.start as usize..span.end as usize];
                comment_lines += text.lines().count();
            }
        }
        let content_span = comment.content_span();
        let content = &source[content_span.start as usize..content_span.end as usize];
        if content.contains("@ts-ignore") {
            ts_ignore_count += 1;
        }
        if content.contains("@ts-expect-error") {
            ts_expect_error_count += 1;
        }
    }

    Some(RawFileMetrics {
        file: rel_path.to_string_lossy().into_owned(),
        loc,
        blank_lines,
        functions: counter.function_count,
        max_cognitive_complexity,
        avg_cognitive_complexity,
        any_count: counter.any_count,
        imports: counter.imports,
        comment_lines,
        ts_ignore_count,
        ts_expect_error_count,
        type_cast_count: counter.type_cast_count,
        non_null_assertion_count: counter.non_null_assertion_count,
        function_locs: counter.function_locs,
        export_count: counter.export_count,
    })
}

/// Determine the oxc `SourceType` from the file extension.
fn source_type_for(path: &Path) -> SourceType {
    match path.extension().and_then(|e| e.to_str()) {
        Some("tsx") => SourceType::tsx(),
        _ => SourceType::ts(),
    }
}

/// AST visitor that counts functions, `any` annotations, import specifiers,
/// type casts, non-null assertions, and function sizes.
struct MetricCounter<'s> {
    function_count: usize,
    any_count: usize,
    imports: Vec<String>,
    type_cast_count: usize,
    non_null_assertion_count: usize,
    function_locs: Vec<usize>,
    export_count: usize,
    source: &'s str,
    /// Set when inside a method definition to avoid double-counting
    /// (MethodDefinition contains a Function node).
    in_method: bool,
}

impl<'s> MetricCounter<'s> {
    fn new(source: &'s str) -> Self {
        Self {
            function_count: 0,
            any_count: 0,
            imports: Vec::new(),
            type_cast_count: 0,
            non_null_assertion_count: 0,
            function_locs: Vec::new(),
            export_count: 0,
            source,
            in_method: false,
        }
    }

    /// Count lines in a span of source text.
    fn span_lines(&self, span: oxc_span::Span) -> usize {
        let text = &self.source[span.start as usize..span.end as usize];
        text.lines().count().max(1)
    }
}

impl<'a, 's> Visit<'a> for MetricCounter<'s> {
    fn visit_function(&mut self, it: &Function<'a>, flags: ScopeFlags) {
        // Count function declarations and function expressions, but NOT the
        // Function node inside a MethodDefinition (already counted there).
        if !self.in_method {
            match it.r#type {
                FunctionType::FunctionDeclaration | FunctionType::FunctionExpression => {
                    self.function_count += 1;
                    self.function_locs.push(self.span_lines(it.span));
                }
                _ => {}
            }
        }
        let was_in_method = self.in_method;
        self.in_method = false;
        walk::walk_function(self, it, flags);
        self.in_method = was_in_method;
    }

    fn visit_arrow_function_expression(&mut self, it: &ArrowFunctionExpression<'a>) {
        self.function_count += 1;
        self.function_locs.push(self.span_lines(it.span));
        walk::walk_arrow_function_expression(self, it);
    }

    fn visit_method_definition(&mut self, it: &MethodDefinition<'a>) {
        self.function_count += 1;
        self.function_locs.push(self.span_lines(it.span));
        self.in_method = true;
        walk::walk_method_definition(self, it);
        self.in_method = false;
    }

    fn visit_ts_any_keyword(&mut self, it: &TSAnyKeyword) {
        self.any_count += 1;
        walk::walk_ts_any_keyword(self, it);
    }

    fn visit_import_declaration(&mut self, it: &ImportDeclaration<'a>) {
        self.imports.push(it.source.value.to_string());
        walk::walk_import_declaration(self, it);
    }

    fn visit_export_named_declaration(&mut self, it: &ExportNamedDeclaration<'a>) {
        self.export_count += 1;
        walk::walk_export_named_declaration(self, it);
    }

    fn visit_export_default_declaration(&mut self, it: &ExportDefaultDeclaration<'a>) {
        self.export_count += 1;
        walk::walk_export_default_declaration(self, it);
    }

    fn visit_export_all_declaration(&mut self, it: &ExportAllDeclaration<'a>) {
        self.export_count += 1;
        walk::walk_export_all_declaration(self, it);
    }

    fn visit_ts_as_expression(&mut self, it: &TSAsExpression<'a>) {
        self.type_cast_count += 1;
        walk::walk_ts_as_expression(self, it);
    }

    fn visit_ts_non_null_expression(&mut self, it: &TSNonNullExpression<'a>) {
        self.non_null_assertion_count += 1;
        walk::walk_ts_non_null_expression(self, it);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn metrics_for(source: &str) -> RawFileMetrics {
        compute_file_metrics(&PathBuf::from("test.ts"), source).unwrap()
    }

    #[test]
    fn loc_and_blank_lines() {
        let m = metrics_for("const a = 1;\n\nconst b = 2;\n");
        assert_eq!(m.loc, 3);
        assert_eq!(m.blank_lines, 1);
    }

    #[test]
    fn counts_functions() {
        let m = metrics_for(
            "function a() {}
             const b = function() {};
             const c = () => {};
             class X { m() {} }",
        );
        assert_eq!(m.functions, 4);
    }

    #[test]
    fn counts_any() {
        let m = metrics_for("let x: any; function f(a: any): any { return a; }");
        assert_eq!(m.any_count, 3);
    }

    #[test]
    fn extracts_imports() {
        let m = metrics_for(
            "import { foo } from './foo';
             import bar from 'bar';
             import * as baz from '../baz';",
        );
        assert_eq!(m.imports, vec!["./foo", "bar", "../baz"]);
    }

    #[test]
    fn complexity_metrics() {
        let m = metrics_for(
            "function simple() {}
             function complex() { if (a) { for (let i = 0; i < 10; i++) { if (b) {} } } }",
        );
        // simple: 0, complex: if(+1) + for(+1+1) + if(+1+2) = 6
        assert_eq!(m.max_cognitive_complexity, 6);
        assert_eq!(m.avg_cognitive_complexity, 3.0); // (0+6)/2
    }

    #[test]
    fn tsx_source_type() {
        let m = compute_file_metrics(
            &PathBuf::from("component.tsx"),
            "const App = () => { return <div />; };",
        );
        assert!(m.is_some());
    }

    #[test]
    fn malformed_file_returns_none() {
        // This is intentionally malformed TypeScript
        let m = compute_file_metrics(&PathBuf::from("bad.ts"), "function {{{{{");
        assert!(m.is_none());
    }

    #[test]
    fn no_functions_gives_zero_complexity() {
        let m = metrics_for("const x = 1;");
        assert_eq!(m.functions, 0);
        assert_eq!(m.max_cognitive_complexity, 0);
        assert_eq!(m.avg_cognitive_complexity, 0.0);
    }

    #[test]
    fn comment_lines_line_comments() {
        let m = metrics_for("// foo\ncode\n// bar\n");
        assert_eq!(m.comment_lines, 2);
    }

    #[test]
    fn comment_lines_block_comment() {
        let m = metrics_for("/* block */\nconst x = 1;\n");
        assert_eq!(m.comment_lines, 1);
    }

    #[test]
    fn comment_lines_multiline_block() {
        let m = metrics_for("/* a\n b\n c */\n");
        assert_eq!(m.comment_lines, 3);
    }

    #[test]
    fn type_cast_counted() {
        let m = metrics_for("const x = (1 as any) as string;\n");
        assert_eq!(m.type_cast_count, 2);
    }

    #[test]
    fn non_null_assertion_counted() {
        let m = metrics_for("const x = foo!.bar;\n");
        assert_eq!(m.non_null_assertion_count, 1);
    }

    #[test]
    fn ts_ignore_counted() {
        let m = metrics_for("// @ts-ignore\nconst x = 1;\n");
        assert_eq!(m.ts_ignore_count, 1);
    }

    #[test]
    fn ts_expect_error_counted() {
        let m = metrics_for("// @ts-expect-error\nconst x: number = 'hello';\n");
        assert_eq!(m.ts_expect_error_count, 1);
    }

    #[test]
    fn function_locs_simple() {
        let m = metrics_for("function foo() {\n  const x = 1;\n  return x;\n}\n");
        assert_eq!(m.function_locs.len(), 1);
        assert_eq!(m.function_locs[0], 4); // 4 lines
    }

    #[test]
    fn function_locs_multiple() {
        let m = metrics_for(
            "function a() { return 1; }\nfunction b() {\n  return 2;\n}\n"
        );
        assert_eq!(m.function_locs.len(), 2);
        assert_eq!(m.function_locs[0], 1); // single line
        assert_eq!(m.function_locs[1], 3); // 3 lines
    }

    #[test]
    fn function_locs_arrow() {
        let m = metrics_for("const f = () => {\n  return 1;\n};\n");
        assert_eq!(m.function_locs.len(), 1);
        assert_eq!(m.function_locs[0], 3);
    }

    #[test]
    fn function_locs_method() {
        let m = metrics_for("class X {\n  foo() {\n    return 1;\n  }\n}\n");
        assert_eq!(m.function_locs.len(), 1);
        assert_eq!(m.function_locs[0], 3); // method span
    }

    #[test]
    fn function_locs_empty_file() {
        let m = metrics_for("const x = 1;\n");
        assert!(m.function_locs.is_empty());
    }

    #[test]
    fn export_count_named() {
        let m = metrics_for("export const a = 1;\nexport function b() {}\n");
        assert_eq!(m.export_count, 2);
    }

    #[test]
    fn export_count_default() {
        let m = metrics_for("export default function main() {}\n");
        assert_eq!(m.export_count, 1);
    }

    #[test]
    fn export_count_all() {
        let m = metrics_for("export * from './other';\n");
        assert_eq!(m.export_count, 1);
    }

    #[test]
    fn export_count_none() {
        let m = metrics_for("const x = 1;\n");
        assert_eq!(m.export_count, 0);
    }
}
