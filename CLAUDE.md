# varves

A Rust CLI tool that analyses a TypeScript codebase over time and produces an HTML dashboard with quality metrics, trends, and hotspots.

## CLI

```
varves report [OPTIONS]       # Full pipeline: snapshot → churn → aggregate → HTML
varves scan [OPTIONS] <ROOT>  # Single snapshot (per-file metrics)
varves churn [OPTIONS]        # Git history churn analysis
varves snapshot [OPTIONS]     # Multi-month snapshot loop only
varves aggregate [OPTIONS]    # Aggregate existing snapshots only
```

Running bare `varves` with no subcommand falls back to `varves scan` for backwards compatibility.

## Project layout

```
src/
  main.rs         — CLI parsing (clap) and dispatch
  scan.rs         — Core scan logic (scan_project), used by snapshot loop
  walk.rs         — File discovery using `ignore` crate, exclusion globs
  metrics.rs      — Per-file metric computation (LOC, function count, any count, imports)
  complexity.rs   — Cognitive complexity walker (Sonar model)
  import_graph.rs — Second-pass import resolution for relative paths
  types.rs        — Shared structs and serde serialisation (scan, churn, aggregate output)
  churn.rs        — Git churn analysis (per-file commits/lines by month)
  git_utils.rs    — YearMonth type, commit-at-month resolution
  snapshot.rs     — Multi-month worktree loop with caching and parallelism
  stats.rs        — Pure math: percentile, OLS, bootstrap CI, Cohen's d, rolling avg
  aggregate.rs    — Per-month aggregation, hotspots, leaderboard, groups, trends
  report.rs       — Orchestrates snapshot → churn → aggregate → embed
  embed.rs        — HTML template embedding (include_str! + data injection)
vis/
  template.html   — HTML template with empty data placeholder (compiled into binary)
  index.html      — Full dashboard (usable for dev with data.json)
```

## Testing

Testing is a first-class concern. Run tests with:

```sh
cargo nextest run
```

### Test structure

- **Unit tests** live in each module as `#[cfg(test)] mod tests { ... }`
- **End-to-end tests** live in `tests/` and exercise the full CLI pipeline against a real TypeScript fixture codebase in `tests/fixtures/sample_project/`
- The e2e fixture contains files that exercise every metric: deeply nested control flow, `any` annotations, imports, blank lines, functions of all kinds
- When fixing bugs, always add a regression test

### Test guidelines

- Never skip malformed-file handling — the tool must warn and continue
- Cognitive complexity tests should assert exact values for known code patterns
- Import graph tests should verify both directions (imports and imported_by)
- Stats functions should assert exact values for known inputs
- Aggregate tests should validate against known TS output where possible

## Dependencies

- `oxc_parser`, `oxc_ast`, `oxc_span`, `oxc_allocator` — TypeScript parsing
- `serde`, `serde_json` — JSON serialisation
- `clap` — CLI argument parsing
- `globset` — Exclusion pattern matching
- `rayon` — Parallel file processing
- `ignore` — Fast .gitignore-aware directory walking
- `git2` — Git repository operations (churn, commit resolution)
- `chrono` — Date/time handling
- `anyhow` — Error handling

## Code conventions

- Rust 2024 edition, stable toolchain
- Don't panic on malformed files — warn to stderr and skip
- Doc comments on public functions
- Keep functions focused and single-purpose
- Use enums instead of bool parameters
