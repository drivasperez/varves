# Codebase Metrics Specification

## CLI Interface

### cli.positional-root
The tool accepts an optional positional argument for the project root directory, defaulting to the current working directory.

### cli.exclude-flag
The `--exclude <glob>` flag is repeatable and adds additional exclusion patterns beyond the defaults.

### cli.json-flag
The `--json` flag writes full JSON output to stdout. Without it, only the summary is printed.

### cli.default-exclusions
The following patterns are excluded by default:
- `**/*.test.ts`, `**/*.test.tsx`, `**/*.spec.ts`, `**/*.spec.tsx`
- `**/__tests__/**`
- `**/*.generated.ts`, `**/*.generated.tsx`
- `**/generated/**`
- `**/node_modules/**`
- `**/dist/**`, `**/build/**`

## File Discovery

### walk.ts-files
The walker collects all `.ts` and `.tsx` files under the project root.

### walk.respects-gitignore
The walker respects `.gitignore` files via the `ignore` crate's `WalkBuilder`.

### walk.applies-exclusions
Files matching any exclusion glob (default or user-supplied) are filtered out.

## Per-File Metrics

### metrics.loc
Total line count for the file.

### metrics.blank-lines
Count of blank (empty or whitespace-only) lines.

### metrics.functions
Count of function declarations, function expressions, arrow functions, and method definitions.

### metrics.any-count
Count of explicit `any` type annotations (TSAnyKeyword nodes in the oxc AST).

### metrics.imports
List of module specifier strings from import declarations.

### metrics.max-cognitive-complexity
Highest cognitive complexity among functions in the file.

### metrics.avg-cognitive-complexity
Mean cognitive complexity across functions, 0.0 if no functions.

## Cognitive Complexity

### complexity.structural-increment
Each of the following adds +1: `if`, `else if`, `else`, ternary/conditional expressions, `switch`, `for`, `for...in`, `for...of`, `while`, `do...while`, `catch`.

### complexity.logical-operators
Logical expressions `&&`, `||`, `??` add +1 per sequence of the same operator. A chain like `a && b && c` is +1; `a && b || c` is +2.

### complexity.nesting-penalty
Each structural increment (except `else if` and `else`) also adds the current nesting depth as a penalty.

### complexity.nesting-depth
Nesting depth increases when entering the body of: `if`, `else if`, `else`, `switch`, `for`, `for...in`, `for...of`, `while`, `do...while`, `catch`, lambdas/arrow functions, and nested function declarations.

### complexity.else-if-continuation
`else if` does NOT increase nesting depth — it is treated as a continuation of the `if` chain.

### complexity.labeled-break-continue
`break` or `continue` to a label adds +1.

### complexity.function-boundaries
Top-level function boundaries reset nesting to 0. Nested functions/arrows contribute to the enclosing function's complexity AND start their own nesting context.

## Import Graph

### import-graph.imported-by
After all files are parsed, build an `imported_by` map: for each file, list the files whose imports resolve to it.

### import-graph.relative-resolution
Normalise relative import specifiers against the importing file's directory. Handle `.ts`/`.tsx` extension resolution.

### import-graph.skip-bare-specifiers
Bare specifiers (node_modules packages) are skipped — only relative paths are resolved.

## Output

### output.json-format
JSON output has the shape: `{ "generated_at": "ISO timestamp", "project_root": "...", "file_count": N, "files": [...] }`.

### output.summary
Summary printed to stderr includes: file count, total LOC, top 10 files by max_cognitive_complexity, and time elapsed.

## Error Handling

### errors.malformed-files
Malformed files are warned to stderr and skipped, never causing a panic.

### errors.graceful
The tool uses `anyhow` for error handling and does not panic on recoverable errors.
