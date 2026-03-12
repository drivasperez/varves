// r[impl cli.positional-root]
// r[impl cli.exclude-flag]
// r[impl cli.json-flag]
// r[impl output.json-format]
// r[impl output.summary]
// r[impl errors.graceful]

mod complexity;
mod import_graph;
mod metrics;
mod types;
mod walk;

use std::collections::HashSet;
use std::path::PathBuf;
use std::time::Instant;

use anyhow::Result;
use clap::Parser;
use rayon::prelude::*;

use crate::types::ProjectMetrics;

/// Analyse a TypeScript codebase and output per-file quality metrics.
#[derive(Parser, Debug)]
#[command(name = "varves", version)]
struct Cli {
    /// Path to the project root (defaults to current directory).
    #[arg(default_value = ".")]
    root: PathBuf,

    /// Additional exclusion glob patterns (repeatable).
    #[arg(long = "exclude")]
    excludes: Vec<String>,

    /// Write full JSON report to stdout.
    #[arg(long)]
    json: bool,
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    let start = Instant::now();

    let root = cli.root.canonicalize()?;

    // Discover files.
    let files = walk::discover_files(&root, &cli.excludes)?;
    let file_count = files.len();

    // Parse files and compute metrics in parallel.
    let raw_metrics: Vec<_> = files
        .par_iter()
        .filter_map(|rel_path| {
            let abs_path = root.join(rel_path);
            let source = match std::fs::read_to_string(&abs_path) {
                Ok(s) => s,
                Err(e) => {
                    eprintln!("warning: cannot read {}: {e}", rel_path.display());
                    return None;
                }
            };
            metrics::compute_file_metrics(rel_path, &source)
        })
        .collect();

    // Convert to FileMetrics and build import graph.
    let mut file_metrics: Vec<_> = raw_metrics
        .into_iter()
        .map(|r| r.into_file_metrics())
        .collect();

    let known_files: HashSet<String> = file_metrics.iter().map(|f| f.file.clone()).collect();
    import_graph::resolve_import_graph(&mut file_metrics, &known_files);

    // Sort by file path for deterministic output.
    file_metrics.sort_by(|a, b| a.file.cmp(&b.file));

    let elapsed = start.elapsed();

    // Summary to stderr.
    let total_loc: usize = file_metrics.iter().map(|f| f.loc).sum();
    eprintln!("Files analysed: {file_count}");
    eprintln!("Total LOC: {total_loc}");
    eprintln!("Time elapsed: {:.2}s", elapsed.as_secs_f64());

    // Top 10 by max cognitive complexity.
    let mut by_complexity = file_metrics.clone();
    by_complexity.sort_by(|a, b| b.max_cognitive_complexity.cmp(&a.max_cognitive_complexity));
    eprintln!("\nTop files by max cognitive complexity:");
    for f in by_complexity.iter().take(10) {
        if f.max_cognitive_complexity > 0 {
            eprintln!("  {:4}  {}", f.max_cognitive_complexity, f.file);
        }
    }

    // JSON to stdout.
    if cli.json {
        let report = ProjectMetrics {
            generated_at: chrono::Utc::now().to_rfc3339(),
            project_root: root.to_string_lossy().into_owned(),
            file_count: file_metrics.len(),
            files: file_metrics,
        };
        serde_json::to_writer_pretty(std::io::stdout(), &report)?;
        println!();
    }

    Ok(())
}
