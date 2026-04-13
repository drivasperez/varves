use std::path::Path;
use std::time::Instant;

use anyhow::{Context, Result};
use indicatif::{MultiProgress, ProgressBar, ProgressStyle};

use crate::aggregate;
use crate::churn;
use crate::embed;
use crate::git_utils::YearMonth;
use crate::rework;
use crate::snapshot;

/// Configuration for the report pipeline.
pub struct ReportConfig<'a> {
    pub repo_path: &'a Path,
    pub branch: &'a str,
    pub since: Option<&'a str>,
    pub until: Option<&'a str>,
    pub events_path: Option<&'a Path>,
    pub excludes: &'a [String],
    pub group_by: usize,
    pub output: &'a Path,
    pub json_mode: bool,
    pub cache_dir: &'a Path,
    pub parallelism: usize,
}

/// Orchestrate the full report pipeline: snapshot → churn → aggregate → embed → write HTML.
// r[impl report.orchestration]
// r[impl report.parallel-execution]
// r[impl report.output-modes]
pub fn run_report(config: &ReportConfig<'_>) -> Result<()> {
    // Validate inputs before doing expensive work.
    if let Some(p) = config.events_path {
        anyhow::ensure!(
            p.exists(),
            "events file not found: {}",
            p.display()
        );
    }

    let start = Instant::now();
    let repo_path = config.repo_path.canonicalize()?;
    let branch = config.branch;
    let excludes = config.excludes;

    // r[impl report.month-range]
    // Resolve month range.
    let since_ym = match config.since {
        Some(s) => YearMonth::parse(s)?,
        None => detect_first_commit_month(&repo_path, branch)?,
    };
    let until_ym = match config.until {
        Some(s) => YearMonth::parse(s)?,
        None => {
            // Default to last fully completed month (current month is partial).
            let now = chrono::Utc::now();
            YearMonth {
                year: chrono::Datelike::year(&now),
                month: chrono::Datelike::month(&now),
            }
            .prev()
        }
    };

    eprintln!("varves report: {} to {}", since_ym, until_ym);

    // 1. Snapshot loop + churn in parallel.
    //    Churn only reads git history; snapshots use worktrees. Independent.
    //    Pre-create two progress bars at fixed positions so they don't jump.
    let mp = MultiProgress::new();
    let bar_style = ProgressStyle::with_template(
        "{bar:40.cyan/dim} {pos}/{len}  {msg}  [{elapsed_precise}]",
    )
    .unwrap()
    .progress_chars("━╸─");

    let snap_pb = mp.add(
        ProgressBar::new(0)
            .with_style(bar_style.clone())
            .with_message("snap  starting…"),
    );
    let churn_pb = mp.add(
        ProgressBar::new(0)
            .with_style(bar_style.clone())
            .with_message("churn starting…"),
    );
    let rework_pb = mp.add(
        ProgressBar::new(0)
            .with_style(bar_style)
            .with_message("rework starting…"),
    );

    let churn_repo = repo_path.clone();
    let churn_branch = branch.to_string();
    let churn_since = since_ym.to_string();
    let churn_until = until_ym.to_string();
    let churn_excludes = excludes.to_vec();
    let churn_cache_dir = config.cache_dir.to_path_buf();

    let churn_handle = std::thread::spawn(move || {
        let start = Instant::now();
        let result = churn::run_with_progress(
            &churn_repo,
            &churn_branch,
            &churn_since,
            &churn_until,
            &churn_excludes,
            Some(churn_pb),
            Some(&churn_cache_dir),
        );
        (result, start.elapsed())
    });

    let rework_repo = repo_path.clone();
    let rework_branch = branch.to_string();
    let rework_since = since_ym.to_string();
    let rework_until = until_ym.to_string();
    let rework_excludes = excludes.to_vec();
    let rework_cache_dir = config.cache_dir.to_path_buf();

    let rework_handle = std::thread::spawn(move || {
        let start = Instant::now();
        let result = rework::run_with_progress(
            &rework_repo,
            &rework_branch,
            &rework_since,
            &rework_until,
            &rework_excludes,
            Some(rework_pb),
            Some(&rework_cache_dir),
        );
        (result, start.elapsed())
    });

    let snap_start = Instant::now();
    let snapshots = snapshot::run_snapshot_loop_with_progress(
        &snapshot::SnapshotConfig {
            repo_path: &repo_path,
            branch,
            since: &since_ym,
            until: &until_ym,
            excludes,
            cache_dir: config.cache_dir,
            parallelism: config.parallelism,
        },
        Some(snap_pb),
    )?;
    eprintln!(
        "Snapshots: {} months in {:.1}s",
        snapshots.len(),
        snap_start.elapsed().as_secs_f64()
    );

    let (churn_result, churn_elapsed) = churn_handle
        .join()
        .map_err(|_| anyhow::anyhow!("churn thread panicked"))?;
    let churn_report = churn_result?;
    eprintln!(
        "Churn: {} intervals in {:.1}s",
        churn_report.intervals.len(),
        churn_elapsed.as_secs_f64()
    );

    let (rework_result, rework_elapsed) = rework_handle
        .join()
        .map_err(|_| anyhow::anyhow!("rework thread panicked"))?;
    let rework_report = rework_result?;
    eprintln!(
        "Rework: {} intervals in {:.1}s",
        rework_report.intervals.len(),
        rework_elapsed.as_secs_f64()
    );

    // 3. Events.
    let events = config.events_path
        .map(aggregate::load_events)
        .transpose()?
        .unwrap_or_default();

    // 4. Aggregate.
    let agg_start = Instant::now();
    let report = aggregate::aggregate_all(&snapshots, Some(&churn_report), Some(&rework_report), &events, config.group_by)?;
    eprintln!(
        "Aggregate: {:.1}s",
        agg_start.elapsed().as_secs_f64()
    );

    // 5. Output.
    let json = serde_json::to_string_pretty(&report)?;

    if config.json_mode {
        println!("{json}");
    } else {
        let html = embed::embed_in_template(&json);
        std::fs::write(config.output, &html)
            .with_context(|| format!("cannot write {}", config.output.display()))?;
        eprintln!("Report written to {}", config.output.display());
    }

    let elapsed = start.elapsed();
    eprintln!("Total: {:.1}s", elapsed.as_secs_f64());

    Ok(())
}

/// Detect the first commit month on the given branch.
// r[impl report.month-range]
fn detect_first_commit_month(repo_path: &Path, branch: &str) -> Result<YearMonth> {
    let repo = git2::Repository::open(repo_path).context("cannot open git repository")?;

    let branch_ref = repo
        .find_branch(branch, git2::BranchType::Local)
        .or_else(|_| {
            let remote_name = format!("origin/{branch}");
            repo.find_branch(&remote_name, git2::BranchType::Remote)
        })
        .with_context(|| format!("branch {branch:?} not found"))?;
    let branch_tip = branch_ref
        .get()
        .peel_to_commit()
        .context("cannot peel branch to commit")?;

    let mut revwalk = repo.revwalk()?;
    revwalk.push(branch_tip.id())?;
    revwalk.set_sorting(git2::Sort::TOPOLOGICAL | git2::Sort::TIME)?;
    revwalk.simplify_first_parent()?;

    let mut earliest_ts: Option<i64> = None;
    for oid_result in revwalk {
        let oid = oid_result?;
        let commit = repo.find_commit(oid)?;
        let ts = commit.time().seconds();
        earliest_ts = Some(ts);
    }

    match earliest_ts {
        Some(ts) => {
            let dt = chrono::DateTime::from_timestamp(ts, 0)
                .context("invalid timestamp")?;
            Ok(YearMonth {
                year: chrono::Datelike::year(&dt),
                month: chrono::Datelike::month(&dt),
            })
        }
        None => anyhow::bail!("no commits found on branch {branch:?}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::TempDir;

    fn setup_test_repo() -> (TempDir, std::path::PathBuf) {
        let tmp = TempDir::new().unwrap();
        let repo_path = tmp.path().to_path_buf();

        std::process::Command::new("git")
            .args(["init"])
            .current_dir(&repo_path)
            .output()
            .unwrap();
        std::process::Command::new("git")
            .args(["config", "user.name", "Test"])
            .current_dir(&repo_path)
            .output()
            .unwrap();
        std::process::Command::new("git")
            .args(["config", "user.email", "test@test.com"])
            .current_dir(&repo_path)
            .output()
            .unwrap();

        let src_dir = repo_path.join("src");
        fs::create_dir_all(&src_dir).unwrap();
        fs::write(src_dir.join("index.ts"), "const x: number = 1;\nexport default x;\n").unwrap();

        std::process::Command::new("git")
            .args(["add", "."])
            .current_dir(&repo_path)
            .output()
            .unwrap();
        std::process::Command::new("git")
            .args(["commit", "-m", "init"])
            .env("GIT_AUTHOR_DATE", "2024-01-10T00:00:00Z")
            .env("GIT_COMMITTER_DATE", "2024-01-10T00:00:00Z")
            .current_dir(&repo_path)
            .output()
            .unwrap();
        std::process::Command::new("git")
            .args(["branch", "-M", "main"])
            .current_dir(&repo_path)
            .output()
            .unwrap();

        (tmp, repo_path)
    }

    #[test]
    fn detect_first_commit_month_works() {
        let (_tmp, repo_path) = setup_test_repo();
        let ym = detect_first_commit_month(&repo_path, "main").unwrap();
        assert_eq!(ym.year, 2024);
        assert_eq!(ym.month, 1);
    }

    #[test]
    fn report_end_to_end_json() {
        let (tmp, repo_path) = setup_test_repo();
        let cache_dir = tmp.path().join("cache");
        let output = tmp.path().join("report.html");

        let result = run_report(&ReportConfig {
            repo_path: &repo_path,
            branch: "main",
            since: Some("2024-01"),
            until: Some("2024-01"),
            events_path: None,
            excludes: &[],
            group_by: 1,
            output: &output,
            json_mode: false,
            cache_dir: &cache_dir,
            parallelism: 1,
        });
        assert!(result.is_ok(), "report failed: {:?}", result.err());
        assert!(output.exists());
        let html = fs::read_to_string(&output).unwrap();
        assert!(html.contains("<script id=\"varves-data\""));
    }

    #[test]
    fn default_until_excludes_current_partial_month() {
        // When --until is not specified, the report should stop at the previous
        // month to avoid a misleading partial-month data point.
        let (_tmp, repo_path) = setup_test_repo();

        let now = chrono::Utc::now();
        let current = YearMonth {
            year: chrono::Datelike::year(&now),
            month: chrono::Datelike::month(&now),
        };
        let expected_last = current.prev();

        let cache_dir = _tmp.path().join("cache");
        let output = _tmp.path().join("report.html");

        let result = run_report(&ReportConfig {
            repo_path: &repo_path,
            branch: "main",
            since: Some("2024-01"),
            until: None, // <-- no explicit until
            events_path: None,
            excludes: &[],
            group_by: 1,
            output: &output,
            json_mode: false,
            cache_dir: &cache_dir,
            parallelism: 1,
        });
        assert!(result.is_ok(), "report failed: {:?}", result.err());

        let html = fs::read_to_string(&output).unwrap();
        // The last month in the data should be the previous month, not the current one.
        assert!(
            html.contains(&expected_last.to_string()),
            "expected last month {} in output",
            expected_last
        );
        assert!(
            !html.contains(&format!("\"month\":\"{}\"", current)),
            "current partial month {} should not appear in output",
            current
        );
    }
}
