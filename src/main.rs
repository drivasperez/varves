// r[impl cli.positional-root]
// r[impl cli.exclude-flag]
// r[impl cli.json-flag]
// r[impl output.json-format]
// r[impl output.summary]
// r[impl errors.graceful]

mod churn;
mod complexity;
mod import_graph;
mod metrics;
mod types;
mod walk;

use std::collections::HashSet;
use std::io::Write as _;
use std::path::PathBuf;
use std::time::Instant;

use anyhow::Result;
use chrono::Datelike;
use clap::{Parser, Subcommand};
use rayon::prelude::*;

use crate::types::ProjectMetrics;

/// Analyse a TypeScript codebase and output per-file quality metrics.
#[derive(Parser, Debug)]
#[command(name = "varves", version, args_conflicts_with_subcommands = true)]
struct Cli {
    /// Additional exclusion glob patterns (repeatable).
    #[arg(long = "exclude", global = true)]
    excludes: Vec<String>,

    #[command(subcommand)]
    command: Option<Command>,

    // Positional root and --json kept at top level for backwards-compat:
    // `varves <path> --json` still works as `varves scan <path> --json`.
    /// Path to the project root (defaults to current directory). Used with scan.
    #[arg(default_value = ".")]
    root: Option<PathBuf>,

    /// Write full JSON report to stdout (scan mode).
    #[arg(long)]
    json: bool,
}

#[derive(Subcommand, Debug)]
enum Command {
    /// Snapshot analysis of a TypeScript codebase.
    Scan {
        /// Path to the project root (defaults to current directory).
        #[arg(default_value = ".")]
        root: PathBuf,

        /// Write full JSON report to stdout.
        #[arg(long)]
        json: bool,
    },
    /// Analyse git history to produce per-file churn metrics by month.
    Churn {
        /// Path to the git repository (defaults to current directory).
        #[arg(long = "repo", default_value = ".")]
        repo: PathBuf,

        /// Branch to walk (defaults to main).
        #[arg(long, default_value = "main")]
        branch: String,

        /// Earliest month in YYYY-MM format (defaults to 2019-01).
        #[arg(long, default_value = "2019-01")]
        since: String,

        /// Latest month in YYYY-MM format (defaults to current month).
        #[arg(long)]
        until: Option<String>,

        /// Write JSON output to this file instead of stdout.
        #[arg(long)]
        output: Option<PathBuf>,
    },
}

fn main() -> Result<()> {
    let cli = Cli::parse();

    match cli.command {
        Some(Command::Scan { root, json }) => run_scan(&root, &cli.excludes, json),
        Some(Command::Churn {
            repo,
            branch,
            since,
            until,
            output,
        }) => {
            let until = until.unwrap_or_else(|| {
                let now = chrono::Utc::now();
                format!("{:04}-{:02}", now.year(), now.month())
            });
            run_churn(&repo, &branch, &since, &until, &cli.excludes, output.as_deref())
        }
        None => {
            // Backwards compat: no subcommand means scan.
            let root = cli.root.unwrap_or_else(|| PathBuf::from("."));
            run_scan(&root, &cli.excludes, cli.json)
        }
    }
}

fn run_scan(root: &PathBuf, excludes: &[String], json: bool) -> Result<()> {
    let start = Instant::now();

    let root = root.canonicalize()?;

    // Discover files.
    let files = walk::discover_files(&root, excludes)?;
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
    if json {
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

fn run_churn(
    repo_path: &PathBuf,
    branch: &str,
    since: &str,
    until: &str,
    excludes: &[String],
    output: Option<&std::path::Path>,
) -> Result<()> {
    let start = Instant::now();

    let repo = repo_path.canonicalize()?;
    let report = churn::run(&repo, branch, since, until, excludes)?;

    // Summary to stderr.
    for interval in &report.intervals {
        let files_changed = interval.files.len();
        eprintln!(
            "{}: {} commits, {} files changed",
            interval.month, interval.total_commits, files_changed
        );
        // Top 3 most-churned files.
        for f in interval.files.iter().take(3) {
            eprintln!(
                "  {} ({} commits, +{}/-{})",
                f.file, f.commits, f.lines_added, f.lines_removed
            );
        }
    }

    let elapsed = start.elapsed();
    eprintln!("\nTime elapsed: {:.2}s", elapsed.as_secs_f64());

    // Write JSON output.
    match output {
        Some(path) => {
            let mut file = std::fs::File::create(path)?;
            serde_json::to_writer_pretty(&mut file, &report)?;
            writeln!(file)?;
            eprintln!("Output written to {}", path.display());
        }
        None => {
            serde_json::to_writer_pretty(std::io::stdout(), &report)?;
            println!();
        }
    }

    Ok(())
}
