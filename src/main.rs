// r[impl cli.positional-root]
// r[impl cli.exclude-flag]
// r[impl cli.json-flag]
// r[impl output.json-format]
// r[impl output.summary]
// r[impl errors.graceful]

mod aggregate;
mod churn;
mod complexity;
mod embed;
mod git_utils;
mod import_graph;
mod metrics;
mod report;
mod rework;
mod scan;
mod snapshot;
mod stats;
mod test_metrics;
mod types;
mod walk;

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::time::Instant;

use anyhow::{Context, Result};
use chrono::Datelike;
use clap::{Parser, Subcommand};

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
    /// Generate a full HTML report: snapshot loop → churn → aggregate → embed.
    Report {
        /// Path to the git repository (defaults to current directory).
        #[arg(long = "repo", default_value = ".")]
        repo: PathBuf,

        /// Branch to walk (defaults to main).
        #[arg(long, default_value = "main")]
        branch: String,

        /// Earliest month in YYYY-MM format (defaults to first commit on branch).
        #[arg(long)]
        since: Option<String>,

        /// Latest month in YYYY-MM format (defaults to current month).
        #[arg(long)]
        until: Option<String>,

        /// Path to events.json for annotations.
        #[arg(long)]
        events: Option<PathBuf>,

        /// Path grouping depth (default: 1).
        #[arg(long = "group-by", default_value = "1")]
        group_by: usize,

        /// HTML output path (default: varves-report.html).
        #[arg(long, default_value = "varves-report.html")]
        output: PathBuf,

        /// Output aggregated JSON to stdout instead of HTML.
        #[arg(long)]
        json: bool,

        /// Snapshot cache directory (default: .varves-cache/).
        #[arg(long = "cache-dir", default_value = ".varves-cache")]
        cache_dir: PathBuf,

        /// Number of concurrent worktrees (default: half of CPUs).
        #[arg(long)]
        parallelism: Option<usize>,
    },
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
    /// Run multi-month snapshot loop, writing per-month JSONs to cache dir.
    Snapshot {
        /// Path to the git repository (defaults to current directory).
        #[arg(long = "repo", default_value = ".")]
        repo: PathBuf,

        /// Branch to walk (defaults to main).
        #[arg(long, default_value = "main")]
        branch: String,

        /// Earliest month in YYYY-MM format.
        #[arg(long)]
        since: String,

        /// Latest month in YYYY-MM format (defaults to current month).
        #[arg(long)]
        until: Option<String>,

        /// Directory to write/read cached snapshots.
        #[arg(long = "cache-dir", default_value = ".varves-cache")]
        cache_dir: PathBuf,

        /// Number of concurrent worktrees (defaults to half of CPUs).
        #[arg(long, default_value = "4")]
        parallelism: usize,
    },
    /// Analyse git history to compute rework rates (re-changed lines) by month.
    Rework {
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
    /// Aggregate per-month snapshots into a single report.
    Aggregate {
        /// Directory containing per-month snapshot JSON files.
        #[arg(long = "snapshots-dir")]
        snapshots_dir: PathBuf,

        /// Path to churn JSON file.
        #[arg(long)]
        churn: Option<PathBuf>,

        /// Path to rework JSON file.
        #[arg(long)]
        rework: Option<PathBuf>,

        /// Path to events JSON file.
        #[arg(long)]
        events: Option<PathBuf>,

        /// Path grouping depth (default: 1).
        #[arg(long = "group-by", default_value = "1")]
        group_by: usize,

        /// Write JSON output to this file instead of stdout.
        #[arg(long)]
        output: Option<PathBuf>,

        /// Inject aggregated data into an HTML file.
        #[arg(long)]
        embed: Option<PathBuf>,
    },
}

fn main() -> Result<()> {
    let cli = Cli::parse();

    match cli.command {
        Some(Command::Report {
            repo,
            branch,
            since,
            until,
            events,
            group_by,
            output,
            json,
            cache_dir,
            parallelism,
        }) => {
            let par = parallelism.unwrap_or_else(|| {
                std::thread::available_parallelism()
                    .map(|n| (n.get() / 2).max(1))
                    .unwrap_or(4)
            });
            report::run_report(&report::ReportConfig {
                repo_path: &repo,
                branch: &branch,
                since: since.as_deref(),
                until: until.as_deref(),
                events_path: events.as_deref(),
                excludes: &cli.excludes,
                group_by,
                output: &output,
                json_mode: json,
                cache_dir: &cache_dir,
                parallelism: par,
            })
        }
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
        Some(Command::Snapshot {
            repo,
            branch,
            since,
            until,
            cache_dir,
            parallelism,
        }) => {
            let until_str = until.unwrap_or_else(|| {
                let now = chrono::Utc::now();
                format!("{:04}-{:02}", now.year(), now.month())
            });
            let since_ym = git_utils::YearMonth::parse(&since)?;
            let until_ym = git_utils::YearMonth::parse(&until_str)?;
            let start = Instant::now();
            let snaps = snapshot::run_snapshot_loop(&snapshot::SnapshotConfig {
                repo_path: &repo,
                branch: &branch,
                since: &since_ym,
                until: &until_ym,
                excludes: &cli.excludes,
                cache_dir: &cache_dir,
                parallelism,
            })?;
            let elapsed = start.elapsed();
            eprintln!(
                "Completed {} snapshots in {:.2}s",
                snaps.len(),
                elapsed.as_secs_f64()
            );
            Ok(())
        }
        Some(Command::Rework {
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
            run_rework(&repo, &branch, &since, &until, &cli.excludes, output.as_deref())
        }
        Some(Command::Aggregate {
            snapshots_dir,
            churn,
            rework,
            events,
            group_by,
            output,
            embed: _embed,
        }) => run_aggregate(&snapshots_dir, churn.as_deref(), rework.as_deref(), events.as_deref(), group_by, output.as_deref()),
        None => {
            // Backwards compat: no subcommand means scan.
            let root = cli.root.unwrap_or_else(|| PathBuf::from("."));
            run_scan(&root, &cli.excludes, cli.json)
        }
    }
}

fn run_scan(root: &Path, excludes: &[String], json: bool) -> Result<()> {
    let start = Instant::now();

    let mut report = scan::scan_project(root, excludes)?;
    let test_files = scan::scan_test_files(root)?;
    if !test_files.is_empty() {
        report.test_files = Some(test_files);
    }

    let elapsed = start.elapsed();

    // Summary to stderr.
    let total_loc: usize = report.files.iter().map(|f| f.loc).sum();
    eprintln!("Files analysed: {}", report.file_count);
    eprintln!("Total LOC: {total_loc}");
    eprintln!("Time elapsed: {:.2}s", elapsed.as_secs_f64());

    // Top 10 by max cognitive complexity.
    let mut by_complexity = report.files.clone();
    by_complexity.sort_by(|a, b| b.max_cognitive_complexity.cmp(&a.max_cognitive_complexity));
    eprintln!("\nTop files by max cognitive complexity:");
    for f in by_complexity.iter().take(10) {
        if f.max_cognitive_complexity > 0 {
            eprintln!("  {:4}  {}", f.max_cognitive_complexity, f.file);
        }
    }

    // JSON to stdout.
    if json {
        serde_json::to_writer_pretty(std::io::stdout(), &report)?;
        println!();
    }

    Ok(())
}

fn run_rework(
    repo_path: &Path,
    branch: &str,
    since: &str,
    until: &str,
    excludes: &[String],
    output: Option<&std::path::Path>,
) -> Result<()> {
    let start = Instant::now();

    let repo = repo_path.canonicalize()?;
    let report = rework::run_with_progress(&repo, branch, since, until, excludes, None, None)?;

    let elapsed = start.elapsed();
    eprintln!(
        "{} intervals in {:.2}s",
        report.intervals.len(),
        elapsed.as_secs_f64()
    );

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

fn run_aggregate(
    snapshots_dir: &Path,
    churn_path: Option<&std::path::Path>,
    rework_path: Option<&std::path::Path>,
    events_path: Option<&std::path::Path>,
    group_by: usize,
    output: Option<&std::path::Path>,
) -> Result<()> {
    let start = Instant::now();

    let snapshots = aggregate::load_snapshots(snapshots_dir)?;
    eprintln!("Loaded {} snapshots", snapshots.len());

    let churn = churn_path
        .map(aggregate::load_churn)
        .transpose()?;

    let rework = rework_path
        .map(|p| -> Result<types::ReworkReport> {
            let content = std::fs::read_to_string(p)
                .with_context(|| format!("cannot read rework file: {}", p.display()))?;
            serde_json::from_str(&content)
                .with_context(|| format!("cannot parse rework file: {}", p.display()))
        })
        .transpose()?;

    let events = events_path
        .map(aggregate::load_events)
        .transpose()?
        .unwrap_or_default();

    let report = aggregate::aggregate_all(&snapshots, churn.as_ref(), rework.as_ref(), &events, group_by)?;

    let elapsed = start.elapsed();
    eprintln!(
        "Aggregated {} months in {:.2}s",
        report.months.len(),
        elapsed.as_secs_f64()
    );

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

fn run_churn(
    repo_path: &Path,
    branch: &str,
    since: &str,
    until: &str,
    excludes: &[String],
    output: Option<&std::path::Path>,
) -> Result<()> {
    let start = Instant::now();

    let repo = repo_path.canonicalize()?;
    let report = churn::run(&repo, branch, since, until, excludes)?;

    let elapsed = start.elapsed();
    let total_commits: usize = report.intervals.iter().map(|i| i.total_commits).sum();
    eprintln!(
        "{} intervals, {} total commits in {:.2}s",
        report.intervals.len(),
        total_commits,
        elapsed.as_secs_f64()
    );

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
