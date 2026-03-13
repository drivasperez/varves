use std::collections::{HashMap, HashSet};
use std::path::Path;

use anyhow::{Context, Result};
use git2::{DiffOptions, Repository, Sort};
use globset::GlobSet;
use indicatif::{ProgressBar, ProgressStyle};
use rayon::prelude::*;

use crate::git_utils::YearMonth;
use crate::types::{ChurnInterval, ChurnReport, FileChurn};
use crate::walk;

/// Accumulates per-file stats while walking commits.
#[derive(Debug, Default)]
struct FileAccum {
    commits: usize,
    lines_added: usize,
    lines_removed: usize,
    authors: HashSet<String>,
}

/// Run the churn analysis.
// r[impl churn.monthly-intervals]
// r[impl churn.first-parent-only]
// r[impl churn.per-file-stats]
pub fn run(
    repo_path: &Path,
    branch: &str,
    since: &str,
    until: &str,
    extra_excludes: &[String],
) -> Result<ChurnReport> {
    run_with_progress(repo_path, branch, since, until, extra_excludes, None, None)
}

/// Run the churn analysis with an optional pre-created progress bar.
/// If `cache_dir` is provided, per-month churn intervals are cached and reused.
// r[impl churn.monthly-intervals]
// r[impl churn.caching]
pub fn run_with_progress(
    repo_path: &Path,
    branch: &str,
    since: &str,
    until: &str,
    extra_excludes: &[String],
    pb: Option<ProgressBar>,
    cache_dir: Option<&Path>,
) -> Result<ChurnReport> {
    let repo = Repository::open(repo_path).context("failed to open git repository")?;
    let exclusions = walk::build_exclusion_set(extra_excludes)?;

    let since_ym = YearMonth::parse(since)?;
    let until_ym = YearMonth::parse(until)?;
    anyhow::ensure!(since_ym <= until_ym, "--since must be <= --until");

    // r[impl churn.branch-resolution]
    // Resolve the branch tip.
    let branch_ref = repo
        .find_branch(branch, git2::BranchType::Local)
        .or_else(|_| {
            // Try remote tracking branch (e.g. origin/main).
            let remote_name = format!("origin/{branch}");
            repo.find_branch(&remote_name, git2::BranchType::Remote)
        })
        .with_context(|| format!("branch {branch:?} not found"))?;
    let branch_tip = branch_ref
        .get()
        .peel_to_commit()
        .context("cannot peel branch to commit")?;

    // Collect all first-parent commits on the branch with their timestamps.
    let mut revwalk = repo.revwalk()?;
    revwalk.push(branch_tip.id())?;
    revwalk.set_sorting(Sort::TOPOLOGICAL | Sort::TIME)?;
    revwalk.simplify_first_parent()?;

    let earliest_ts = since_ym.first_day_timestamp();
    let mut branch_commits: Vec<(git2::Oid, i64)> = Vec::new();

    let pb = pb.unwrap_or_else(|| {
        ProgressBar::new(0)
            .with_style(
                ProgressStyle::with_template(
                    "{bar:40.cyan/dim} {pos}/{len}  {msg}  [{elapsed_precise}]",
                )
                .unwrap()
                .progress_chars("━╸─"),
            )
    });
    pb.set_message("churn collecting commits…");
    pb.enable_steady_tick(std::time::Duration::from_millis(80));

    for oid_result in revwalk {
        let oid = oid_result?;
        let commit = repo.find_commit(oid)?;
        let ts = commit.time().seconds();
        if ts < earliest_ts {
            branch_commits.push((oid, ts));
            break;
        }
        branch_commits.push((oid, ts));
        if branch_commits.len().is_multiple_of(500) {
            pb.set_message(format!("churn collecting commits… {}", branch_commits.len()));
        }
    }
    // Oldest first.
    branch_commits.reverse();

    // Count total commits in range for the progress bar.
    let range_start = since_ym.first_day_timestamp();
    let range_end = until_ym.next().first_day_timestamp();
    let total_commits_in_range = branch_commits
        .iter()
        .filter(|(_, ts)| *ts >= range_start && *ts < range_end)
        .count();

    pb.set_length(total_commits_in_range as u64);
    pb.set_position(0);
    pb.disable_steady_tick();

    // Walk each monthly interval.
    let mut intervals = Vec::new();
    let mut current = since_ym;
    while current <= until_ym {
        let interval_start = current.first_day_timestamp();
        let interval_end = current.next().first_day_timestamp();

        // Cache key: the last commit before the interval end uniquely determines
        // all commits in the interval.  If new commits land, this hash changes.
        let end_commit_oid = branch_commits
            .iter()
            .rev()
            .find(|(_, ts)| *ts < interval_end)
            .map(|(oid, _)| *oid);
        let cache_key = end_commit_oid.map(|oid| {
            let s = oid.to_string();
            s[..10.min(s.len())].to_string()
        });

        // Try loading from cache.
        let cached = cache_dir
            .zip(cache_key.as_deref())
            .and_then(|(dir, key)| {
                let path = dir.join(format!("churn-{}-{}.json", current, key));
                std::fs::read_to_string(&path).ok()
            })
            .and_then(|content| serde_json::from_str::<ChurnInterval>(&content).ok());

        if let Some(interval) = cached {
            // Skip the commits in this interval for the progress bar.
            let n = branch_commits
                .iter()
                .filter(|(_, ts)| *ts >= interval_start && *ts < interval_end)
                .count();
            pb.inc(n as u64);
            pb.set_message(format!("churn {} (cached)", current));
            intervals.push(interval);
            current = current.next();
            continue;
        }

        pb.set_message(format!("churn {current}"));
        let interval =
            compute_interval(&repo, &branch_commits, &exclusions, &current, interval_start, interval_end, &pb)?;

        // Write to cache.
        if let Some((dir, key)) = cache_dir.zip(cache_key.as_deref()) {
            let path = dir.join(format!("churn-{}-{}.json", current, key));
            if let Ok(content) = serde_json::to_string_pretty(&interval) {
                let _ = std::fs::write(&path, content);
            }
        }

        intervals.push(interval);
        current = current.next();
    }
    pb.finish_with_message("churn done");

    Ok(ChurnReport {
        generated_at: chrono::Utc::now().to_rfc3339(),
        repo: repo_path.to_string_lossy().into_owned(),
        branch: branch.to_string(),
        intervals,
    })
}

fn compute_interval(
    repo: &Repository,
    branch_commits: &[(git2::Oid, i64)],
    exclusions: &GlobSet,
    ym: &YearMonth,
    interval_start: i64,
    interval_end: i64,
    pb: &ProgressBar,
) -> Result<ChurnInterval> {
    // Find commits in this interval.
    let commits_in_interval: Vec<git2::Oid> = branch_commits
        .iter()
        .filter(|(_, ts)| *ts >= interval_start && *ts < interval_end)
        .map(|(oid, _)| *oid)
        .collect();

    // Boundary commits: last commit before interval start, last commit before interval end.
    let start_commit = branch_commits
        .iter()
        .rev()
        .find(|(_, ts)| *ts < interval_start)
        .map(|(oid, _)| oid.to_string());

    let end_commit = branch_commits
        .iter()
        .rev()
        .find(|(_, ts)| *ts < interval_end)
        .map(|(oid, _)| oid.to_string());

    if commits_in_interval.is_empty() {
        return Ok(ChurnInterval {
            month: ym.to_string(),
            start_commit,
            end_commit,
            total_commits: 0,
            files: Vec::new(),
        });
    }

    // Process commits in parallel: each rayon thread opens its own Repository
    // handle since git2::Repository is not Sync. Results are merged afterward.
    let repo_path = repo.path();
    let partial_accums: Vec<HashMap<String, FileAccum>> = commits_in_interval
        .par_iter()
        .map(|&oid| {
            // Thread-local repo — open from .git path.
            let repo = match Repository::open(repo_path) {
                Ok(r) => r,
                Err(_) => {
                    pb.inc(1);
                    return HashMap::new();
                }
            };
            let result = diff_single_commit(&repo, oid, exclusions);
            pb.inc(1);
            result
        })
        .collect();

    // Merge partial accumulators.
    let mut accum: HashMap<String, FileAccum> = HashMap::new();
    for partial in partial_accums {
        for (path, part) in partial {
            let entry = accum.entry(path).or_default();
            entry.commits += part.commits;
            entry.lines_added += part.lines_added;
            entry.lines_removed += part.lines_removed;
            entry.authors.extend(part.authors);
        }
    }

    // Build sorted file list (only files with >= 1 commit, sorted by commits descending).
    let mut files: Vec<FileChurn> = accum
        .into_iter()
        .map(|(path, acc)| FileChurn {
            file: path,
            commits: acc.commits,
            lines_added: acc.lines_added,
            lines_removed: acc.lines_removed,
            distinct_authors: acc.authors.len(),
        })
        .collect();
    files.sort_by(|a, b| b.commits.cmp(&a.commits).then_with(|| a.file.cmp(&b.file)));

    Ok(ChurnInterval {
        month: ym.to_string(),
        start_commit,
        end_commit,
        total_commits: commits_in_interval.len(),
        files,
    })
}

/// Diff a single commit against its first parent, returning per-file stats.
fn diff_single_commit(
    repo: &Repository,
    oid: git2::Oid,
    exclusions: &GlobSet,
) -> HashMap<String, FileAccum> {
    let mut accum = HashMap::new();

    let commit = match repo.find_commit(oid) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("warning: cannot read commit {oid}: {e}");
            return accum;
        }
    };

    let author = commit
        .author()
        .name()
        .unwrap_or("unknown")
        .to_string();

    let parent_tree = if commit.parent_count() > 0 {
        match commit.parent(0) {
            Ok(p) => p.tree().ok(),
            Err(e) => {
                eprintln!("warning: cannot get parent of {oid}: {e}");
                return accum;
            }
        }
    } else {
        None
    };

    let commit_tree = match commit.tree() {
        Ok(t) => t,
        Err(e) => {
            eprintln!("warning: cannot get tree for {oid}: {e}");
            return accum;
        }
    };

    let mut diff_opts = DiffOptions::new();
    let diff = match repo.diff_tree_to_tree(
        parent_tree.as_ref(),
        Some(&commit_tree),
        Some(&mut diff_opts),
    ) {
        Ok(d) => d,
        Err(e) => {
            eprintln!("warning: cannot diff commit {oid}: {e}");
            return accum;
        }
    };

    for delta_idx in 0..diff.deltas().len() {
        let delta = diff.deltas().nth(delta_idx).unwrap();
        let file_path = delta
            .new_file()
            .path()
            .or_else(|| delta.old_file().path());
        let file_path = match file_path {
            Some(p) => p,
            None => continue,
        };

        let path_str = file_path.to_string_lossy().to_string();

        if exclusions.is_match(file_path) {
            continue;
        }

        let mut lines_added: usize = 0;
        let mut lines_removed: usize = 0;

        if let Ok(Some(patch)) = git2::Patch::from_diff(&diff, delta_idx) {
            let (_, adds, dels) = patch.line_stats().unwrap_or((0, 0, 0));
            lines_added = adds;
            lines_removed = dels;
        }

        let entry = accum.entry(path_str).or_default();
        entry.commits += 1;
        entry.lines_added += lines_added;
        entry.lines_removed += lines_removed;
        entry.authors.insert(author.clone());
    }

    accum
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::TempDir;

    /// Create a git repo with some commits for testing.
    fn setup_test_repo() -> (TempDir, Repository) {
        let tmp = TempDir::new().unwrap();
        let repo = Repository::init(tmp.path()).unwrap();

        // Configure author.
        let mut config = repo.config().unwrap();
        config.set_str("user.name", "Test Author").unwrap();
        config.set_str("user.email", "test@example.com").unwrap();

        (tmp, repo)
    }

    fn make_commit(
        repo: &Repository,
        path: &Path,
        file: &str,
        content: &str,
        message: &str,
        time_seconds: i64,
    ) -> git2::Oid {
        let full_path = path.join(file);
        if let Some(parent) = full_path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(&full_path, content).unwrap();
        let mut index = repo.index().unwrap();
        index.add_path(Path::new(file)).unwrap();
        index.write().unwrap();
        let tree_oid = index.write_tree().unwrap();
        let tree = repo.find_tree(tree_oid).unwrap();

        let sig = git2::Signature::new("Test Author", "test@example.com", &git2::Time::new(time_seconds, 0))
            .unwrap();

        let parent = repo.head().ok().and_then(|h| h.peel_to_commit().ok());
        let parents: Vec<&git2::Commit> = parent.iter().collect();

        repo.commit(Some("HEAD"), &sig, &sig, message, &tree, &parents)
            .unwrap()
    }

    #[test]
    fn year_month_parse_and_next() {
        let ym = YearMonth::parse("2024-06").unwrap();
        assert_eq!(ym.year, 2024);
        assert_eq!(ym.month, 6);
        let next = ym.next();
        assert_eq!(next.year, 2024);
        assert_eq!(next.month, 7);

        let dec = YearMonth::parse("2024-12").unwrap();
        let jan = dec.next();
        assert_eq!(jan.year, 2025);
        assert_eq!(jan.month, 1);
    }

    #[test]
    fn year_month_parse_rejects_invalid() {
        assert!(YearMonth::parse("2024").is_err());
        assert!(YearMonth::parse("2024-13").is_err());
        assert!(YearMonth::parse("2024-00").is_err());
        assert!(YearMonth::parse("abc-01").is_err());
    }

    #[test]
    fn churn_basic_single_month() {
        let (tmp, repo) = setup_test_repo();

        // Create initial commit in Jan 2024.
        // Jan 15, 2024 00:00:00 UTC
        let jan_ts = 1705276800;
        make_commit(&repo, tmp.path(), "src/index.ts", "line1\nline2\n", "initial", jan_ts);

        // Second commit in Jan 2024 modifying the file.
        let jan_ts2 = jan_ts + 86400;
        make_commit(
            &repo,
            tmp.path(),
            "src/index.ts",
            "line1\nline2\nline3\n",
            "add line",
            jan_ts2,
        );

        // Create branch ref named "main".
        let head_commit = repo.head().unwrap().peel_to_commit().unwrap();
        repo.branch("main", &head_commit, true).unwrap();

        let report = run(tmp.path(), "main", "2024-01", "2024-01", &[]).unwrap();

        assert_eq!(report.intervals.len(), 1);
        let interval = &report.intervals[0];
        assert_eq!(interval.month, "2024-01");
        assert_eq!(interval.total_commits, 2);
        assert!(!interval.files.is_empty());

        let file = interval.files.iter().find(|f| f.file == "src/index.ts").unwrap();
        assert_eq!(file.commits, 2);
        assert_eq!(file.distinct_authors, 1);
        assert!(file.lines_added > 0);
    }

    #[test]
    fn churn_excludes_files() {
        let (tmp, repo) = setup_test_repo();

        let jan_ts = 1705276800;
        make_commit(&repo, tmp.path(), "src/index.ts", "code\n", "init", jan_ts);
        make_commit(
            &repo,
            tmp.path(),
            "src/index.test.ts",
            "test\n",
            "add test",
            jan_ts + 100,
        );

        let head_commit = repo.head().unwrap().peel_to_commit().unwrap();
        repo.branch("main", &head_commit, true).unwrap();

        let report = run(tmp.path(), "main", "2024-01", "2024-01", &[]).unwrap();
        let interval = &report.intervals[0];

        // Test file should be excluded by default exclusions.
        assert!(interval.files.iter().all(|f| !f.file.contains("test")));
    }

    #[test]
    fn churn_empty_month() {
        let (tmp, repo) = setup_test_repo();

        // Commit only in Jan 2024.
        let jan_ts = 1705276800;
        make_commit(&repo, tmp.path(), "src/index.ts", "code\n", "init", jan_ts);

        let head_commit = repo.head().unwrap().peel_to_commit().unwrap();
        repo.branch("main", &head_commit, true).unwrap();

        // Ask for Feb 2024, which has no commits.
        let report = run(tmp.path(), "main", "2024-02", "2024-02", &[]).unwrap();
        assert_eq!(report.intervals.len(), 1);
        assert_eq!(report.intervals[0].total_commits, 0);
        assert!(report.intervals[0].files.is_empty());
    }

    #[test]
    fn churn_multiple_authors() {
        let (tmp, repo) = setup_test_repo();
        let jan_ts = 1705276800;

        // First commit by Author A.
        make_commit(&repo, tmp.path(), "src/index.ts", "line1\n", "a", jan_ts);

        // Second commit by Author B — need to create with different signature.
        fs::write(tmp.path().join("src/index.ts"), "line1\nline2\n").unwrap();
        let mut index = repo.index().unwrap();
        index.add_path(Path::new("src/index.ts")).unwrap();
        index.write().unwrap();
        let tree_oid = index.write_tree().unwrap();
        let tree = repo.find_tree(tree_oid).unwrap();
        let sig_b = git2::Signature::new("Other Dev", "other@example.com", &git2::Time::new(jan_ts + 100, 0))
            .unwrap();
        let parent = repo.head().unwrap().peel_to_commit().unwrap();
        repo.commit(Some("HEAD"), &sig_b, &sig_b, "b", &tree, &[&parent])
            .unwrap();

        let head_commit = repo.head().unwrap().peel_to_commit().unwrap();
        repo.branch("main", &head_commit, true).unwrap();

        let report = run(tmp.path(), "main", "2024-01", "2024-01", &[]).unwrap();
        let file = report.intervals[0]
            .files
            .iter()
            .find(|f| f.file == "src/index.ts")
            .unwrap();
        assert_eq!(file.distinct_authors, 2);
    }

    #[test]
    fn churn_sorts_by_commits_descending() {
        let (tmp, repo) = setup_test_repo();
        let jan_ts = 1705276800;

        // File A: 3 commits.
        make_commit(&repo, tmp.path(), "a.ts", "1\n", "a1", jan_ts);
        make_commit(&repo, tmp.path(), "a.ts", "1\n2\n", "a2", jan_ts + 100);
        make_commit(&repo, tmp.path(), "a.ts", "1\n2\n3\n", "a3", jan_ts + 200);

        // File B: 1 commit.
        make_commit(&repo, tmp.path(), "b.ts", "x\n", "b1", jan_ts + 300);

        let head_commit = repo.head().unwrap().peel_to_commit().unwrap();
        repo.branch("main", &head_commit, true).unwrap();

        let report = run(tmp.path(), "main", "2024-01", "2024-01", &[]).unwrap();
        let files = &report.intervals[0].files;
        assert!(files.len() >= 2);
        assert!(files[0].commits >= files[1].commits);
    }

    #[test]
    fn churn_caching_reuses_results() {
        let (tmp, repo) = setup_test_repo();
        let jan_ts = 1705276800;

        make_commit(&repo, tmp.path(), "src/index.ts", "line1\n", "init", jan_ts);
        make_commit(&repo, tmp.path(), "src/index.ts", "line1\nline2\n", "add", jan_ts + 100);

        let head_commit = repo.head().unwrap().peel_to_commit().unwrap();
        repo.branch("main", &head_commit, true).unwrap();

        let cache_dir = tmp.path().join("cache");
        fs::create_dir_all(&cache_dir).unwrap();

        // First run — populates cache.
        let r1 = run_with_progress(
            tmp.path(), "main", "2024-01", "2024-01", &[], None, Some(&cache_dir),
        ).unwrap();

        // Verify cache file was written.
        let cache_files: Vec<_> = fs::read_dir(&cache_dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().starts_with("churn-"))
            .collect();
        assert_eq!(cache_files.len(), 1, "expected one churn cache file");

        // Second run — should produce identical results from cache.
        let r2 = run_with_progress(
            tmp.path(), "main", "2024-01", "2024-01", &[], None, Some(&cache_dir),
        ).unwrap();

        assert_eq!(r1.intervals.len(), r2.intervals.len());
        assert_eq!(r1.intervals[0].total_commits, r2.intervals[0].total_commits);
        assert_eq!(r1.intervals[0].files.len(), r2.intervals[0].files.len());
    }
}
