# Varves — future metrics

## Low-hanging fruit (data already available or easy regex)

- [ ] **File size distribution & growth** — histogram of LOC per file, track median/p90 file size over time. Giant files are a refactoring signal. Per-file LOC already exists.
- [ ] **Dead code indicators** — files with zero importers (orphan modules). `imported_by` already tracked. Track orphan count and list over time.
- [ ] **Coupling / fan-out scatter** — scatter plot of fan-in (`imported_by.len()`) vs fan-out (`imports.len()`) per file. Surfaces god modules (high fan-in) and shotgun-surgery risks (high fan-out). Data already exists per file.
- [ ] **Type safety beyond `any`** — regex-count `@ts-ignore`, `@ts-expect-error`, `as` type casts, `!` non-null assertions. Same approach as test metrics. Track per-kLOC over time.
- [ ] **Comment density** — ratio of comment lines (`//` and `/* */`) to code lines over time.

## Medium effort (needs new data collection)

- [ ] **Function size distribution** — functions already parsed for complexity; add LOC-per-function tracking. Report avg/median/p90 function length. Long functions correlate with bugs.
- [ ] **Code age heatmap** — using churn data, compute months-since-last-touched per file. Show stale complex files as a risk signal.
- [ ] **Dependency surface** — count distinct external (bare specifier) imports per month. Growing external dependency count is a supply chain risk signal.

## Higher effort but high value

- [ ] **Circular dependency detection** — walk the import graph for cycles. Track cycle count over time.
- [ ] **API surface area** — count exports per file (`export` declarations), track total export count. Growing surface area = growing maintenance burden.
