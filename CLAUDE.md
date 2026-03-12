# codebase-metrics

A Rust CLI tool that analyses a TypeScript codebase and outputs per-file quality metrics as JSON.

## Project layout

```
src/
  main.rs         — CLI parsing (clap) and orchestration
  walk.rs         — File discovery using `ignore` crate, exclusion globs
  metrics.rs      — Per-file metric computation (LOC, function count, any count, imports)
  complexity.rs   — Cognitive complexity walker (Sonar model)
  import_graph.rs — Second-pass import resolution for relative paths
  types.rs        — Shared structs and serde serialisation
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

## Dependencies

- `oxc_parser`, `oxc_ast`, `oxc_span`, `oxc_allocator` — TypeScript parsing
- `serde`, `serde_json` — JSON output
- `clap` — CLI argument parsing
- `globset` — Exclusion pattern matching
- `rayon` — Parallel file processing
- `ignore` — Fast .gitignore-aware directory walking
- `anyhow` — Error handling

## Code conventions

- Rust 2021 edition, stable toolchain
- Don't panic on malformed files — warn to stderr and skip
- Doc comments on public functions
- Keep functions focused and single-purpose
- Use enums instead of bool parameters
