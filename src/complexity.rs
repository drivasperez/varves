// r[impl complexity.structural-increment]
// r[impl complexity.logical-operators]
// r[impl complexity.nesting-penalty]
// r[impl complexity.nesting-depth]
// r[impl complexity.else-if-continuation]
// r[impl complexity.labeled-break-continue]
// r[impl complexity.function-boundaries]

//! Cognitive complexity computation following the Sonar model.
//!
//! The walker computes complexity per function by traversing the oxc AST.
//! Top-level function boundaries reset nesting to 0. Nested functions and
//! arrows contribute to the enclosing function's complexity while starting
//! their own nesting context (i.e. nesting depth increments by 1).

use oxc_ast::ast::*;
use oxc_ast_visit::walk;
use oxc_ast_visit::Visit;
use oxc_syntax::scope::ScopeFlags;
use oxc_syntax::operator::LogicalOperator;

/// Compute cognitive complexity for each top-level function in a program.
///
/// Returns a vec of complexity values, one per top-level function found.
/// Top-level functions are: function declarations/expressions at module scope,
/// class methods, and arrow functions that are not nested inside another function.
pub fn compute_complexities(program: &Program<'_>) -> Vec<u32> {
    let mut finder = TopLevelFunctionFinder {
        complexities: Vec::new(),
        depth: 0,
    };
    finder.visit_program(program);
    finder.complexities
}

/// First pass: find top-level functions and compute their complexity.
/// "Top-level" means not nested inside another function body.
struct TopLevelFunctionFinder {
    complexities: Vec<u32>,
    /// Tracks function nesting depth so we only compute complexity for depth-0 functions.
    depth: usize,
}

impl<'a> Visit<'a> for TopLevelFunctionFinder {
    fn visit_function(&mut self, it: &Function<'a>, flags: ScopeFlags) {
        if self.depth == 0 {
            // Top-level function: compute its complexity.
            let complexity = compute_body_complexity(it.body.as_ref().map(|v| &**v));
            self.complexities.push(complexity);
            // Don't recurse further — compute_body_complexity handles the full subtree.
            // But we do need to skip nested functions found by the default walk,
            // so we increment depth to suppress them.
            self.depth += 1;
            walk::walk_function(self, it, flags);
            self.depth -= 1;
        } else {
            // Nested function inside another top-level function — skip,
            // it's already accounted for by the enclosing function's complexity walker.
            self.depth += 1;
            walk::walk_function(self, it, flags);
            self.depth -= 1;
        }
    }

    fn visit_arrow_function_expression(&mut self, it: &ArrowFunctionExpression<'a>) {
        if self.depth == 0 {
            let complexity = compute_body_complexity(Some(&it.body));
            self.complexities.push(complexity);
            self.depth += 1;
            walk::walk_arrow_function_expression(self, it);
            self.depth -= 1;
        } else {
            self.depth += 1;
            walk::walk_arrow_function_expression(self, it);
            self.depth -= 1;
        }
    }
}

/// Compute cognitive complexity for a function body.
fn compute_body_complexity(body: Option<&FunctionBody<'_>>) -> u32 {
    let Some(body) = body else { return 0 };
    let mut walker = ComplexityWalker {
        complexity: 0,
        nesting: 0,
        in_logical_chain: None,
    };
    walker.walk_statements(&body.statements);
    walker.complexity
}

/// The core complexity walker. Tracks nesting depth and accumulates complexity.
struct ComplexityWalker {
    complexity: u32,
    nesting: u32,
    /// When inside a chain of the same logical operator, tracks which operator
    /// so we don't double-count `a && b && c`.
    in_logical_chain: Option<LogicalOperator>,
}

impl ComplexityWalker {
    fn walk_statements(&mut self, stmts: &[Statement<'_>]) {
        for stmt in stmts {
            self.walk_statement(stmt);
        }
    }

    fn walk_statement(&mut self, stmt: &Statement<'_>) {
        match stmt {
            Statement::BlockStatement(s) => self.walk_statements(&s.body),
            Statement::IfStatement(s) => self.walk_if(s, ElseIfStatus::IsIf),
            Statement::SwitchStatement(s) => self.walk_switch(s),
            Statement::ForStatement(s) => self.walk_for(s),
            Statement::ForInStatement(s) => self.walk_for_in(s),
            Statement::ForOfStatement(s) => self.walk_for_of(s),
            Statement::WhileStatement(s) => self.walk_while(s),
            Statement::DoWhileStatement(s) => self.walk_do_while(s),
            Statement::TryStatement(s) => self.walk_try(s),
            Statement::LabeledStatement(s) => {
                self.walk_statement(&s.body);
            }
            Statement::BreakStatement(s) => {
                // break to a label: +1
                if s.label.is_some() {
                    self.complexity += 1;
                }
            }
            Statement::ContinueStatement(s) => {
                // continue to a label: +1
                if s.label.is_some() {
                    self.complexity += 1;
                }
            }
            Statement::ExpressionStatement(s) => self.walk_expression(&s.expression),
            Statement::ReturnStatement(s) => {
                if let Some(arg) = &s.argument {
                    self.walk_expression(arg);
                }
            }
            Statement::ThrowStatement(s) => self.walk_expression(&s.argument),
            Statement::VariableDeclaration(decl) => {
                for declarator in &decl.declarations {
                    if let Some(init) = &declarator.init {
                        self.walk_expression(init);
                    }
                }
            }
            Statement::ExportDefaultDeclaration(d) => {
                match &d.declaration {
                    ExportDefaultDeclarationKind::FunctionDeclaration(f) => {
                        self.walk_nested_function(f.body.as_ref().map(|v| &**v));
                    }
                    ExportDefaultDeclarationKind::ArrowFunctionExpression(a) => {
                        self.walk_nested_arrow(&a.body);
                    }
                    _ => {
                        if let Some(expr) = d.declaration.as_expression() {
                            self.walk_expression(expr);
                        }
                    }
                }
            }
            Statement::ExportNamedDeclaration(d) => {
                if let Some(decl) = &d.declaration {
                    self.walk_declaration(decl);
                }
            }
            _ => {
                // Other statements (empty, debugger, with, etc.) — no complexity contribution.
            }
        }
    }

    fn walk_declaration(&mut self, decl: &Declaration<'_>) {
        match decl {
            Declaration::VariableDeclaration(v) => {
                for declarator in &v.declarations {
                    if let Some(init) = &declarator.init {
                        self.walk_expression(init);
                    }
                }
            }
            Declaration::FunctionDeclaration(f) => {
                self.walk_nested_function(f.body.as_ref().map(|v| &**v));
            }
            Declaration::ClassDeclaration(c) => self.walk_class_body(&c.body),
            _ => {}
        }
    }

    fn walk_class_body(&mut self, body: &ClassBody<'_>) {
        for element in &body.body {
            match element {
                ClassElement::MethodDefinition(m) => {
                    self.walk_nested_function(m.value.body.as_ref().map(|v| &**v));
                }
                ClassElement::PropertyDefinition(p) => {
                    if let Some(val) = &p.value {
                        self.walk_expression(val);
                    }
                }
                ClassElement::StaticBlock(b) => {
                    self.walk_statements(&b.body);
                }
                _ => {}
            }
        }
    }

    /// Handle `if` / `else if` / `else` chains.
    ///
    /// - `if`: +1 structural + nesting penalty. Body increases nesting.
    /// - `else if`: +1 structural only. Body at same nesting as the `if` body.
    /// - `else`: +1 structural only. Body increases nesting.
    fn walk_if(&mut self, if_stmt: &IfStatement<'_>, status: ElseIfStatus) {
        match status {
            ElseIfStatus::IsIf => {
                // `if`: +1 + nesting penalty
                self.complexity += 1 + self.nesting;
            }
            ElseIfStatus::IsElseIf => {
                // `else if`: +1, no nesting penalty
                self.complexity += 1;
            }
        }

        // Walk the condition (may contain ternaries, logical ops, etc.)
        self.walk_expression(&if_stmt.test);

        // Walk consequent with increased nesting depth
        self.nesting += 1;
        self.walk_statement(&if_stmt.consequent);
        self.nesting -= 1;

        // Handle alternate
        if let Some(alt) = &if_stmt.alternate {
            match alt {
                Statement::IfStatement(nested_if) => {
                    // else-if: continuation, don't increase nesting
                    self.walk_if(nested_if, ElseIfStatus::IsElseIf);
                }
                _ => {
                    // else block: +1, no nesting penalty, but body has increased nesting
                    self.complexity += 1;
                    self.nesting += 1;
                    self.walk_statement(alt);
                    self.nesting -= 1;
                }
            }
        }
    }

    /// `switch`: +1 + nesting penalty, body increases nesting.
    fn walk_switch(&mut self, s: &SwitchStatement<'_>) {
        self.complexity += 1 + self.nesting;
        self.walk_expression(&s.discriminant);
        self.nesting += 1;
        for case in &s.cases {
            if let Some(test) = &case.test {
                self.walk_expression(test);
            }
            self.walk_statements(&case.consequent);
        }
        self.nesting -= 1;
    }

    /// `for`: +1 + nesting penalty, body increases nesting.
    fn walk_for(&mut self, s: &ForStatement<'_>) {
        self.complexity += 1 + self.nesting;
        if let Some(init) = &s.init {
            match init {
                ForStatementInit::VariableDeclaration(v) => {
                    for d in &v.declarations {
                        if let Some(init) = &d.init {
                            self.walk_expression(init);
                        }
                    }
                }
                _ => {
                    if let Some(expr) = init.as_expression() {
                        self.walk_expression(expr);
                    }
                }
            }
        }
        if let Some(test) = &s.test {
            self.walk_expression(test);
        }
        if let Some(update) = &s.update {
            self.walk_expression(update);
        }
        self.nesting += 1;
        self.walk_statement(&s.body);
        self.nesting -= 1;
    }

    /// `for..in`: +1 + nesting penalty, body increases nesting.
    fn walk_for_in(&mut self, s: &ForInStatement<'_>) {
        self.complexity += 1 + self.nesting;
        self.walk_expression(&s.right);
        self.nesting += 1;
        self.walk_statement(&s.body);
        self.nesting -= 1;
    }

    /// `for..of`: +1 + nesting penalty, body increases nesting.
    fn walk_for_of(&mut self, s: &ForOfStatement<'_>) {
        self.complexity += 1 + self.nesting;
        self.walk_expression(&s.right);
        self.nesting += 1;
        self.walk_statement(&s.body);
        self.nesting -= 1;
    }

    /// `while`: +1 + nesting penalty, body increases nesting.
    fn walk_while(&mut self, s: &WhileStatement<'_>) {
        self.complexity += 1 + self.nesting;
        self.walk_expression(&s.test);
        self.nesting += 1;
        self.walk_statement(&s.body);
        self.nesting -= 1;
    }

    /// `do..while`: +1 + nesting penalty, body increases nesting.
    fn walk_do_while(&mut self, s: &DoWhileStatement<'_>) {
        self.complexity += 1 + self.nesting;
        self.nesting += 1;
        self.walk_statement(&s.body);
        self.nesting -= 1;
        self.walk_expression(&s.test);
    }

    /// `try`: walk block, handle catch (+1 + nesting, increases nesting), walk finally.
    fn walk_try(&mut self, s: &TryStatement<'_>) {
        self.walk_statements(&s.block.body);
        if let Some(handler) = &s.handler {
            // catch: +1 + nesting penalty, body increases nesting
            self.complexity += 1 + self.nesting;
            self.nesting += 1;
            self.walk_statements(&handler.body.body);
            self.nesting -= 1;
        }
        if let Some(finalizer) = &s.finalizer {
            self.walk_statements(&finalizer.body);
        }
    }

    /// Walk into a nested function body. Increases nesting by 1.
    fn walk_nested_function(&mut self, body: Option<&FunctionBody<'_>>) {
        if let Some(body) = body {
            self.nesting += 1;
            self.walk_statements(&body.statements);
            self.nesting -= 1;
        }
    }

    /// Walk into a nested arrow function body. Increases nesting by 1.
    fn walk_nested_arrow(&mut self, body: &FunctionBody<'_>) {
        self.nesting += 1;
        self.walk_statements(&body.statements);
        self.nesting -= 1;
    }

    fn walk_expression(&mut self, expr: &Expression<'_>) {
        match expr {
            // Ternary: +1 + nesting penalty, but does NOT increase nesting depth.
            Expression::ConditionalExpression(c) => {
                self.complexity += 1 + self.nesting;
                let saved = self.in_logical_chain.take();
                self.walk_expression(&c.test);
                self.in_logical_chain = None;
                self.walk_expression(&c.consequent);
                self.in_logical_chain = None;
                self.walk_expression(&c.alternate);
                self.in_logical_chain = saved;
            }

            // Logical operators: +1 per new sequence of same operator.
            // `a && b && c` = +1. `a && b || c` = +2.
            Expression::LogicalExpression(le) => {
                let op = le.operator;
                if self.in_logical_chain != Some(op) {
                    // New operator or not in a chain: +1 + nesting penalty
                    self.complexity += 1 + self.nesting;
                }
                let saved = self.in_logical_chain;
                self.in_logical_chain = Some(op);
                self.walk_expression(&le.left);
                self.in_logical_chain = Some(op);
                self.walk_expression(&le.right);
                self.in_logical_chain = saved;
            }

            // Nested function: increases nesting, contributes to enclosing complexity.
            Expression::FunctionExpression(f) => {
                self.walk_nested_function(f.body.as_ref().map(|v| &**v));
            }
            Expression::ArrowFunctionExpression(a) => {
                self.walk_nested_arrow(&a.body);
            }

            // Recurse into sub-expressions.
            Expression::ParenthesizedExpression(p) => self.walk_expression(&p.expression),
            Expression::SequenceExpression(s) => {
                for e in &s.expressions {
                    self.walk_expression(e);
                }
            }
            Expression::CallExpression(c) => {
                self.walk_expression(&c.callee);
                for arg in &c.arguments {
                    self.walk_argument(arg);
                }
            }
            Expression::NewExpression(n) => {
                self.walk_expression(&n.callee);
                for arg in &n.arguments {
                    self.walk_argument(arg);
                }
            }
            Expression::TaggedTemplateExpression(t) => {
                self.walk_expression(&t.tag);
                for expr in &t.quasi.expressions {
                    self.walk_expression(expr);
                }
            }
            Expression::TemplateLiteral(t) => {
                for expr in &t.expressions {
                    self.walk_expression(expr);
                }
            }
            Expression::ArrayExpression(a) => {
                for elem in &a.elements {
                    match elem {
                        ArrayExpressionElement::SpreadElement(s) => {
                            self.walk_expression(&s.argument);
                        }
                        _ => {
                            if let Some(expr) = elem.as_expression() {
                                self.walk_expression(expr);
                            }
                        }
                    }
                }
            }
            Expression::ObjectExpression(o) => {
                for prop in &o.properties {
                    match prop {
                        ObjectPropertyKind::ObjectProperty(p) => {
                            self.walk_expression(&p.value);
                        }
                        ObjectPropertyKind::SpreadProperty(s) => {
                            self.walk_expression(&s.argument);
                        }
                    }
                }
            }
            Expression::AssignmentExpression(a) => {
                self.walk_expression(&a.right);
            }
            Expression::BinaryExpression(b) => {
                self.walk_expression(&b.left);
                self.walk_expression(&b.right);
            }
            Expression::UnaryExpression(u) => self.walk_expression(&u.argument),
            Expression::UpdateExpression(_) => {}
            Expression::YieldExpression(y) => {
                if let Some(arg) = &y.argument {
                    self.walk_expression(arg);
                }
            }
            Expression::AwaitExpression(a) => self.walk_expression(&a.argument),
            Expression::ClassExpression(c) => self.walk_class_body(&c.body),

            // TypeScript wrappers
            Expression::TSAsExpression(e) => self.walk_expression(&e.expression),
            Expression::TSSatisfiesExpression(e) => self.walk_expression(&e.expression),
            Expression::TSNonNullExpression(e) => self.walk_expression(&e.expression),
            Expression::TSTypeAssertion(e) => self.walk_expression(&e.expression),

            // Member expressions
            Expression::StaticMemberExpression(m) => self.walk_expression(&m.object),
            Expression::ComputedMemberExpression(m) => {
                self.walk_expression(&m.object);
                self.walk_expression(&m.expression);
            }
            Expression::PrivateFieldExpression(m) => self.walk_expression(&m.object),

            // Leaves or uninteresting nodes for complexity purposes.
            _ => {}
        }
    }

    fn walk_argument(&mut self, arg: &Argument<'_>) {
        match arg {
            Argument::SpreadElement(s) => self.walk_expression(&s.argument),
            _ => {
                if let Some(expr) = arg.as_expression() {
                    self.walk_expression(expr);
                }
            }
        }
    }
}

/// Whether an if-statement is a standalone `if` or an `else if` continuation.
enum ElseIfStatus {
    IsIf,
    IsElseIf,
}

#[cfg(test)]
mod tests {
    use super::*;
    use oxc_allocator::Allocator;
    use oxc_parser::Parser;
    use oxc_span::SourceType;

    /// Helper: parse TypeScript source, compute complexities, return them.
    fn complexities_of(source: &str) -> Vec<u32> {
        let allocator = Allocator::default();
        let source_type = SourceType::ts();
        let ret = Parser::new(&allocator, source, source_type).parse();
        assert!(ret.errors.is_empty(), "Parse errors: {:?}", ret.errors);
        compute_complexities(&ret.program)
    }

    #[test]
    fn empty_function() {
        let c = complexities_of("function f() {}");
        assert_eq!(c, vec![0]);
    }

    #[test]
    fn single_if() {
        // if: +1 structural + 0 nesting = 1
        let c = complexities_of("function f() { if (true) {} }");
        assert_eq!(c, vec![1]);
    }

    #[test]
    fn if_else() {
        // if: +1, else: +1 = 2
        let c = complexities_of("function f() { if (true) {} else {} }");
        assert_eq!(c, vec![2]);
    }

    #[test]
    fn if_else_if_else() {
        // if: +1, else if: +1, else: +1 = 3
        let c = complexities_of("function f() { if (a) {} else if (b) {} else {} }");
        assert_eq!(c, vec![3]);
    }

    #[test]
    fn nested_if() {
        // outer if: +1 + 0 = 1, inner if: +1 + 1 = 2. Total = 3.
        let c = complexities_of("function f() { if (a) { if (b) {} } }");
        assert_eq!(c, vec![3]);
    }

    #[test]
    fn logical_operator_same_chain() {
        // if: +1, `a && b && c`: +1. Total = 2.
        let c = complexities_of("function f() { if (a && b && c) {} }");
        assert_eq!(c, vec![2]);
    }

    #[test]
    fn logical_operator_mixed() {
        // if: +1, `a && b`: +1, `|| c`: +1. Total = 3.
        let c = complexities_of("function f() { if (a && b || c) {} }");
        assert_eq!(c, vec![3]);
    }

    #[test]
    fn for_loop_with_nested_if() {
        // for: +1 + 0 = 1, if: +1 + 1 = 2. Total = 3.
        let c = complexities_of("function f() { for (let i = 0; i < 10; i++) { if (i) {} } }");
        assert_eq!(c, vec![3]);
    }

    #[test]
    fn while_loop() {
        let c = complexities_of("function f() { while (true) {} }");
        assert_eq!(c, vec![1]);
    }

    #[test]
    fn do_while_loop() {
        let c = complexities_of("function f() { do {} while (true); }");
        assert_eq!(c, vec![1]);
    }

    #[test]
    fn switch_statement() {
        let c = complexities_of("function f() { switch (x) { case 1: break; } }");
        assert_eq!(c, vec![1]);
    }

    #[test]
    fn try_catch() {
        // catch: +1 + 0 = 1
        let c = complexities_of("function f() { try {} catch (e) {} }");
        assert_eq!(c, vec![1]);
    }

    #[test]
    fn ternary_expression() {
        // ternary: +1 + 0 = 1
        let c = complexities_of("function f() { return a ? b : c; }");
        assert_eq!(c, vec![1]);
    }

    #[test]
    fn nested_ternary_no_extra_nesting() {
        // Ternary does NOT increase nesting depth, so nested ternaries are +1 each at same depth.
        // outer ternary: +1 + 0 = 1, inner ternary: +1 + 0 = 1. Total = 2.
        let c = complexities_of("function f() { return a ? (b ? c : d) : e; }");
        assert_eq!(c, vec![2]);
    }

    #[test]
    fn labeled_break() {
        // for: +1, labeled break: +1 = 2
        let c = complexities_of(
            "function f() { outer: for (let i = 0; i < 10; i++) { break outer; } }",
        );
        assert_eq!(c, vec![2]);
    }

    #[test]
    fn labeled_continue() {
        let c = complexities_of(
            "function f() { outer: for (let i = 0; i < 10; i++) { continue outer; } }",
        );
        assert_eq!(c, vec![2]);
    }

    #[test]
    fn unlabeled_break_no_increment() {
        // for: +1, unlabeled break: +0 = 1
        let c = complexities_of("function f() { for (let i = 0; i < 10; i++) { break; } }");
        assert_eq!(c, vec![1]);
    }

    #[test]
    fn nested_arrow_increases_nesting() {
        // Arrow inside function: nesting +1, then if inside arrow: +1 + 1 = 2. Total = 2.
        let c = complexities_of("function f() { const g = () => { if (x) {} }; }");
        assert_eq!(c, vec![2]);
    }

    #[test]
    fn deeply_nested() {
        // if: +1+0=1, for: +1+1=2, if: +1+2=3, while: +1+3=4. Total=10.
        let c = complexities_of(
            "function f() {
                if (a) {
                    for (let i = 0; i < 10; i++) {
                        if (b) {
                            while (c) {}
                        }
                    }
                }
            }",
        );
        assert_eq!(c, vec![10]);
    }

    #[test]
    fn multiple_functions() {
        let c = complexities_of(
            "function f() { if (a) {} }
             function g() { while (b) { if (c) {} } }",
        );
        // f: if = 1
        // g: while = 1, if = 1+1 = 2. Total = 3.
        assert_eq!(c, vec![1, 3]);
    }

    #[test]
    fn for_in_and_for_of() {
        let c = complexities_of(
            "function f() { for (const k in obj) {} for (const v of arr) {} }",
        );
        // for-in: +1, for-of: +1 = 2
        assert_eq!(c, vec![2]);
    }

    #[test]
    fn else_if_does_not_increase_nesting() {
        // if: +1+0=1, else if: +1, nested if inside else-if body: +1+1=2. Total=4.
        let c = complexities_of(
            "function f() {
                if (a) {
                } else if (b) {
                    if (c) {}
                }
            }",
        );
        assert_eq!(c, vec![4]);
    }

    #[test]
    fn logical_nesting_penalty() {
        // if: +1+0=1. Inside if body, a && b: +1+1=2. Total=3.
        let c = complexities_of("function f() { if (x) { const y = a && b; } }");
        assert_eq!(c, vec![3]);
    }

    #[test]
    fn arrow_function_at_top_level() {
        let c = complexities_of("const f = () => { if (x) {} };");
        assert_eq!(c, vec![1]);
    }

    #[test]
    fn class_method() {
        let c = complexities_of(
            "class Foo { bar() { if (x) {} } baz() { while (y) { if (z) {} } } }",
        );
        // bar: 1, baz: while=1, if=1+1=2 → 3
        assert_eq!(c, vec![1, 3]);
    }

    #[test]
    fn nullish_coalescing_chain() {
        // a ?? b ?? c: single chain of same op = +1
        let c = complexities_of("function f() { return a ?? b ?? c; }");
        assert_eq!(c, vec![1]);
    }

    #[test]
    fn mixed_nullish_and_logical() {
        // (a ?? b) && c: two different operators = +2
        // Note: ?? and && cannot be mixed without parentheses in TypeScript.
        let c = complexities_of("function f() { return (a ?? b) && c; }");
        assert_eq!(c, vec![2]);
    }
}
