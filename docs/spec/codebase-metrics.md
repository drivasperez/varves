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

## Per-File Extended Metrics

### metrics.comment-lines
Count of lines occupied by comments.

### metrics.ts-ignore-count
Count of `@ts-ignore` directives.

### metrics.ts-expect-error-count
Count of `@ts-expect-error` directives.

### metrics.type-cast-count
Count of `as T` type assertion expressions.

### metrics.non-null-assertion-count
Count of non-null assertion (`!.`) expressions.

### metrics.function-locs
LOC of each function in the file (one entry per function).

### metrics.export-count
Count of export declarations.

### metrics.in-cycle
Whether this file participates in a circular dependency (set by cycle detection pass).

## Import Graph — Cycle Detection

### import-graph.cycle-detection
Detect circular dependencies using Tarjan's SCC algorithm. Returns groups of files forming strongly connected components of size >= 2.

### import-graph.cycle-marking
Each file participating in a cycle has `in_cycle` set to true.

## Import Graph — Depth Analysis

### import-graph.depth-computation
Compute the transitive import chain depth for each file: `depth(f) = 0` if f has no resolved imports, otherwise `1 + max(depth(imports))`.

### import-graph.depth-cycle-handling
During depth computation, cycles are broken by returning 0 when a node is revisited during DFS traversal.

### import-graph.depth-output
Return both the maximum and mean import depth across all files.

## Statistical Functions

### stats.percentile
Percentile of a pre-sorted slice using linear interpolation. `p` is in 0–100. Returns 0.0 for an empty slice.

### stats.median
Median of a pre-sorted slice, computed as the 50th percentile.

### stats.mean
Arithmetic mean. Returns 0.0 for an empty slice.

### stats.variance
Sample variance with Bessel's correction (n−1 denominator). Returns 0.0 if fewer than 2 values.

### stats.pearson-skewness
Pearson's second skewness coefficient: `3(mean − median) / stddev`. Returns 0.0 if stddev is zero or fewer than 2 values.

### stats.histogram
Build a histogram from 0 to max_val with a given bin width. Values >= max_val are clamped to the last bin.

### stats.gini-coefficient
Gini coefficient of a pre-sorted ascending slice. 0.0 = perfectly equal, 1.0 = maximum inequality. Returns 0.0 for empty, single-element, or all-zero slices. Uses the formula: `G = (2·Σ(i·xᵢ) − (n+1)·Σxᵢ) / (n·Σxᵢ)`.

### stats.pareto-ratio
Fraction of items (sorted descending) accounting for a given threshold of the total value. Returns 0.0 for empty or all-zero slices.

### stats.ols-regression
Ordinary least squares regression returning slope, intercept, R², and slope standard error. Returns None if n < 3 or x has no variance.

### stats.trend-fitting
OLS regression with a 95% confidence interval on the slope, using a t-distribution lookup table.

### stats.bootstrap-ci
Bootstrap confidence interval (95%, percentile method) with 1,000 resamples. Uses a deterministic seeded Xorshift32 PRNG (seed = 42 + n). Requires >= 2 values.

### stats.cohens-d
Pooled Cohen's d effect size: `(mean_b − mean_a) / pooled_sd`. Returns 0.0 if either group has fewer than 2 values or pooled SD is zero.

### stats.rolling-average
Trailing rolling average with a given window size. None entries are skipped; if all values in a window are None, the result is None.

### stats.changepoint-detection
Detect changepoints using binary segmentation with BIC. For each candidate split, fit two OLS segments and accept only if the BIC improves by at least 10 units over a single line (very strong evidence on the Kass–Raftery scale). Minimum segment size is 3 points. Recurse on each half for up to `max_changepoints` breakpoints.

### stats.changepoint-bic
The BIC score penalises model complexity: `BIC = n·ln(RSS/n) + k·ln(n)`, where k=2 for a single line and k=5 for a two-segment model.

## Test Metrics

### test-metrics.file-detection
Test files are detected by filename patterns: `*.test.ts`, `*.test.tsx`, `*.spec.ts`, `*.spec.tsx`, and files under `__tests__/` directories.

### test-metrics.counting
Per test file, count: test/it calls, describe blocks, expect calls, assert calls (assert/assertEqual/etc.), and mock calls (jest.mock/vi.mock/sinon.stub) using regex patterns.

### test-metrics.coverage-breadth
Fraction of source files that have a corresponding test file, matched by stem (e.g. `file.ts` matches `file.test.ts` or `file.spec.ts`). Checks same directory, `__tests__/` subdirectory, and parent directory.

## Git Churn Analysis

### churn.monthly-intervals
Churn analysis produces per-month intervals. Each interval contains per-file records with commits, lines added, lines removed, and distinct authors.

### churn.first-parent-only
Only first-parent commits are walked, giving simplified merge history.

### churn.branch-resolution
The target branch is resolved locally first, falling back to `origin/<branch>`.

### churn.per-file-stats
Per-file churn is computed by diffing each commit against its first parent. Accumulates commits, lines added, lines removed, and distinct author names.

### churn.caching
Churn intervals are cached by commit OID. Cache key: 10-character short OID of the last commit before the interval end. Skips recomputation when the cache file exists and the commit matches.

## Git Utilities

### git-utils.year-month
A `YearMonth` type representing a year and month. Supports parsing from "YYYY-MM" strings, month arithmetic (next/prev with year wraparound), and range generation.

### git-utils.bulk-commit-resolution
Resolve commits for multiple months in a single revwalk. For each month, finds the last first-parent commit before midnight UTC on the 15th.

## Snapshot Loop

### snapshot.worktree-management
For each month, create a detached git worktree at the resolved commit, run the scan, and clean up. Uses `git worktree add --detach` and `git worktree remove --force`.

### snapshot.caching
Each snapshot is cached as `{YYYY-MM}-{commit_short}.json`. A cached snapshot is reused if the commit hash matches.

### snapshot.test-backfill
Older cached snapshots without test_files are re-scanned for test metrics and the cache is updated.

### snapshot.bounded-parallelism
Snapshot scanning uses bounded parallelism (configurable worker count) via a semaphore to limit concurrent worktrees.

### snapshot.error-snapshots
If no commit exists for a month or scanning fails, an error snapshot is produced rather than aborting the entire run.

## Aggregation — Per-Month

### aggregate.basic-counts
Each month computes: file_count, total_loc, total_blank_lines, total_functions, total_any_count, any_per_kloc.

### aggregate.complexity-stats
Complexity statistics (median, P90, P99, mean, skewness) are computed from files with functions > 0.

### aggregate.import-stats
Average imports per file and average imported-by per file.

### aggregate.file-churn
New, removed, and surviving file counts relative to the previous month. Churn ratio = (new + removed) / previous count.

### aggregate.git-churn
When churn data is available: total_commits, files_changed, total_lines_added, total_lines_removed, change_volume.

### aggregate.hotspots
Hotspot score per file = commits × max_cognitive_complexity. Top 20 retained with summary statistics (mean, median, P90).

### aggregate.code-health
LOC distribution (median, P90), orphan modules (files with no importers, excluding index files), coupling scatter (fan-in + fan-out, top 50), unsafe type operations per kLOC, comment density.

### aggregate.function-size
Function LOC statistics: average, median, P90 across all functions in all files.

### aggregate.external-deps
Count of distinct external npm packages and total import references. Package names normalised (@scope/pkg format).

### aggregate.exports
Total export declarations and exports per file.

### aggregate.cycles
Cycle count, files in cycles, and top 10 largest cycles.

### aggregate.test-metrics
When test data available: file count, LOC, test count, test-to-code ratio, coverage breadth, assertion density, mock density, average test size.

## Aggregation — Derived Statistical Metrics

### aggregate.gini
Gini coefficients for complexity and LOC distributions, computed from pre-sorted vectors already available in aggregate_month.

### aggregate.churn-concentration
Pareto ratio of commit counts: fraction of files accounting for 80% of commits. Only present when churn data is available.

### aggregate.knowledge-concentration
Single-author file count and ratio: fraction of changed files touched by only one distinct author in the month. Only present when churn data is available.

### aggregate.test-complexity-ratio
Test LOC divided by total cognitive complexity. Only present when test data is available and total complexity > 0.

### aggregate.import-depth
Maximum and average transitive import chain depth, computed via `compute_import_depths`.

## Aggregation — Cross-Month Analysis

### aggregate.code-age
Cumulative tracking of last-touched month per file across all churn intervals. Computes median and P90 file age, stale-complex count (age >= 6 months and complexity > median), and top 20 stale files by risk score (age × complexity).

### aggregate.bootstrap-cis
95% bootstrap confidence intervals (1,000 resamples) for: complexity_median, complexity_p90, complexity_mean, any_per_kloc, avg_imports_per_file.

### aggregate.rolling-averages
3-month trailing rolling averages for all trend metrics.

### aggregate.distributions
Complexity and file-size histograms at selected months (first, last, yearly intervals).

### aggregate.leaderboard
Track top-10 complex files across months: newcomers (entered top 10), departures (left top 10 with reason: refactored, displaced, or deleted), and persistent entries with history.

### aggregate.persistent-hotspots
Files appearing in top 20 hotspots for >= 3 months, with total commits, average complexity, and peak score.

### aggregate.trends
OLS trend lines for all trend metrics across the full time range.

### aggregate.changepoints
Changepoint detection (binary segmentation + BIC) on key metrics, finding up to 3 slope-change breakpoints per metric.

### aggregate.segment-trends
When events are provided, divide the timeline into segments (between events) and fit OLS per segment with confidence intervals.

### aggregate.effect-sizes
Cohen's d effect sizes: first-vs-last month, and per-event (6 months before vs 6 months after each event). Measures practical significance of complexity shifts.

### aggregate.groups
Group files by directory at a configurable depth. Per-group per-month aggregation with group-level OLS trends.

### aggregate.simpsons-paradox
Detect Simpson's paradox: warn when the overall trend direction disagrees with the majority of per-group trend directions.

## Report Pipeline

### report.orchestration
The `report` subcommand runs the full pipeline: snapshot loop, churn analysis (in parallel), aggregation, and HTML embedding.

### report.month-range
If `--since` is not specified, auto-detect the first commit month. If `--until` is not specified, use the previous completed month (the current partial month is excluded).

### report.parallel-execution
Snapshot scanning and churn analysis run in separate threads. Both complete before aggregation begins.

### report.output-modes
JSON mode prints aggregated data to stdout. HTML mode embeds JSON in the template and writes a self-contained HTML file.

## HTML Embedding

### embed.template-injection
Replace the data placeholder in the compiled HTML template with the aggregated JSON data.

### embed.image-inlining
Replace all `src="img/..."` references with inline base64 data URIs so the HTML file is fully self-contained.

## Dashboard

### dashboard.tab-navigation
The dashboard has a tab bar with "Dashboard" and "Statistics primer" tabs. Tab switching toggles panel visibility.

### dashboard.time-series-charts
Time series charts render monthly metric data using Observable Plot. Each chart supports toggleable overlays: 3-month rolling average, OLS trend line, 95% CI bands, and changepoint markers.

### dashboard.changepoint-markers
When the "Changepoints" toggle is active, vertical dashed lines appear at detected trend discontinuities, annotated with the slope before and after the break.

### dashboard.date-range-filter
A dual-handle slider filters the displayed month range. Trends and distributions are recomputed client-side for the filtered range.

### dashboard.table-of-contents
A collapsible table of contents is generated from chapter headings with scroll-spy highlighting.

### dashboard.statistics-primer
A static prose tab explaining the statistical methods used in the dashboard, structured to build from foundational concepts (mean, median, percentiles) through intermediate (OLS, bootstrap CI, Gini) to advanced (changepoint detection, Cohen's d, Simpson's paradox). Each concept includes the formula (rendered via KaTeX) and a callout connecting it to the specific dashboard feature where it appears.

## Error Handling

### errors.malformed-files
Malformed files are warned to stderr and skipped, never causing a panic.

### errors.graceful
The tool uses `anyhow` for error handling and does not panic on recoverable errors.
