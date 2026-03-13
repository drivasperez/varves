use std::path::Path;
use std::sync::{Arc, Mutex};

use anyhow::{Context, Result};
use indicatif::{MultiProgress, ProgressBar, ProgressStyle};

use crate::git_utils::YearMonth;
use crate::scan;
use crate::types::Snapshot;

/// Configuration for the snapshot loop.
pub struct SnapshotConfig<'a> {
    pub repo_path: &'a Path,
    pub branch: &'a str,
    pub since: &'a YearMonth,
    pub until: &'a YearMonth,
    pub excludes: &'a [String],
    pub cache_dir: &'a Path,
    pub parallelism: usize,
}

/// Run the multi-month snapshot loop: for each month in the range, check out
/// the codebase at that point in time (via git worktree) and scan it.
///
/// Returns the list of snapshots (sorted by month). Cached snapshots are
/// reused when a matching `{YYYY-MM}-{commit_short}.json` file exists.
pub fn run_snapshot_loop(config: &SnapshotConfig<'_>) -> Result<Vec<Snapshot>> {
    run_snapshot_loop_with_progress(config, None)
}

/// Run the snapshot loop, optionally registering progress bars on a `MultiProgress`.
pub fn run_snapshot_loop_with_progress(
    config: &SnapshotConfig<'_>,
    mp: Option<&MultiProgress>,
) -> Result<Vec<Snapshot>> {
    let excludes = config.excludes;
    std::fs::create_dir_all(config.cache_dir)
        .with_context(|| format!("cannot create cache dir: {}", config.cache_dir.display()))?;

    let repo_path = config.repo_path.canonicalize()?;
    let cache_dir = config.cache_dir.canonicalize()
        .with_context(|| format!("cannot resolve cache dir: {}", config.cache_dir.display()))?;

    // Prune stale worktree references (e.g. from a killed previous run).
    let _ = std::process::Command::new("git")
        .args(["worktree", "prune"])
        .current_dir(&repo_path)
        .output();

    // Clean up any leftover worktree directories in cache dir.
    cleanup_stale_worktrees(&repo_path, &cache_dir);

    let repo = git2::Repository::open(&repo_path).context("cannot open git repository")?;

    let months = config.since.range_to(config.until);
    let total = months.len();

    // Resolve commits for each month.
    let resolve_pb = {
        let pb = ProgressBar::new_spinner()
            .with_style(
                ProgressStyle::with_template("{spinner:.cyan} {msg}")
                    .unwrap()
                    .tick_strings(&["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"]),
            )
            .with_message("Resolving commits…");
        match mp {
            Some(m) => m.add(pb),
            None => pb,
        }
    };
    resolve_pb.enable_steady_tick(std::time::Duration::from_millis(80));

    let month_commits: Vec<(YearMonth, Option<git2::Oid>)> = months
        .iter()
        .map(|ym| {
            let oid = crate::git_utils::resolve_commit_at_month(&repo, config.branch, ym)
                .unwrap_or(None);
            (*ym, oid)
        })
        .collect();
    resolve_pb.finish_and_clear();

    let pb = {
        let pb = ProgressBar::new(total as u64)
            .with_style(
                ProgressStyle::with_template(
                    "{bar:40.cyan/dim} {pos}/{len} months  {prefix}{msg}  [{elapsed_precise}]",
                )
                .unwrap()
                .progress_chars("━╸─"),
            )
            .with_prefix("snap ");
        match mp {
            Some(m) => m.add(pb),
            None => pb,
        }
    };

    // Process months with bounded parallelism.
    let results: Arc<Mutex<Vec<(usize, Snapshot)>>> = Arc::new(Mutex::new(Vec::<(usize, Snapshot)>::new()));
    let excludes = excludes.to_vec();
    let cache_dir = cache_dir.to_path_buf();
    let pb_arc = Arc::new(pb);

    // Use scoped threads with a semaphore for bounded parallelism.
    let sem = Arc::new(Semaphore::new(config.parallelism));

    std::thread::scope(|scope| {
        for (idx, (ym, oid)) in month_commits.iter().enumerate() {
            let results = Arc::clone(&results);
            let sem = Arc::clone(&sem);
            let pb = Arc::clone(&pb_arc);
            let excludes = excludes.clone();
            let cache_dir = cache_dir.clone();
            let repo_path = repo_path.clone();
            let ym = *ym;
            let oid = *oid;

            scope.spawn(move || {
                let _permit = sem.acquire();

                pb.set_message(ym.to_string());

                let snap = process_month(
                    &repo_path,
                    &ym,
                    oid,
                    &excludes,
                    &cache_dir,
                    &pb,
                );

                match snap {
                    Ok(s) => {
                        results.lock().unwrap().push((idx, s));
                    }
                    Err(e) => {
                        pb.suspend(|| eprintln!("{ym} — error: {e:#}"));
                        let error_snap = Snapshot {
                            generated_at: chrono::Utc::now().to_rfc3339(),
                            project_root: String::new(),
                            file_count: 0,
                            files: Vec::new(),
                            commit: String::new(),
                            month: ym.to_string(),
                            error: Some(e.to_string()),
                            test_files: None,
                        };
                        results.lock().unwrap().push((idx, error_snap));
                    }
                }
                pb.inc(1);
            });
        }
    });
    let pb = Arc::try_unwrap(pb_arc).unwrap();
    pb.finish_with_message("done");

    // Sort by index and return.
    let mut results = Arc::try_unwrap(results).unwrap().into_inner().unwrap();
    results.sort_by_key(|(idx, _)| *idx);
    Ok(results.into_iter().map(|(_, s)| s).collect())
}

fn process_month(
    repo_path: &Path,
    ym: &YearMonth,
    oid: Option<git2::Oid>,
    excludes: &[String],
    cache_dir: &Path,
    pb: &ProgressBar,
) -> Result<Snapshot> {
    let oid = match oid {
        Some(o) => o,
        None => {
            return Ok(Snapshot {
                generated_at: chrono::Utc::now().to_rfc3339(),
                project_root: String::new(),
                file_count: 0,
                files: Vec::new(),
                commit: String::new(),
                month: ym.to_string(),
                error: None,
                test_files: None,
            });
        }
    };

    let commit_short = &oid.to_string()[..10];

    // Check cache.
    let cache_file = cache_dir.join(format!("{}-{}.json", ym, commit_short));
    if cache_file.exists() {
        let content = std::fs::read_to_string(&cache_file)?;
        let mut snap: Snapshot = serde_json::from_str(&content)?;

        // Re-scan test files if the cached snapshot predates test metrics.
        if snap.test_files.is_none() && snap.error.is_none() && !snap.commit.is_empty() {
            pb.set_message(format!("{ym} backfilling tests"));

            let worktree_dir = cache_dir.join(format!(
                "worktree-{}-{}-{}",
                ym,
                commit_short,
                std::process::id()
            ));
            if create_worktree(repo_path, &worktree_dir, &oid.to_string()).is_ok() {
                let test_files = scan::scan_test_files(&worktree_dir).unwrap_or_default();
                let _ = remove_worktree(repo_path, &worktree_dir);
                snap.test_files = Some(test_files);
                // Update cache.
                let updated = serde_json::to_string_pretty(&snap)?;
                std::fs::write(&cache_file, &updated)?;
            }
        }

        return Ok(snap);
    }

    pb.set_message(format!("{ym} scanning {commit_short}"));

    // Create a temporary worktree with PID suffix to avoid collisions between concurrent runs.
    let worktree_dir = cache_dir.join(format!(
        "worktree-{}-{}-{}",
        ym,
        commit_short,
        std::process::id()
    ));
    create_worktree(repo_path, &worktree_dir, &oid.to_string())
        .with_context(|| format!("creating worktree at {}", worktree_dir.display()))?;

    // Scan the worktree (source + test files).
    let scan_result = scan::scan_project(&worktree_dir, excludes);
    let test_result = scan::scan_test_files(&worktree_dir);

    // Clean up worktree.
    let _ = remove_worktree(repo_path, &worktree_dir);

    let project = scan_result
        .with_context(|| format!("scanning worktree at {}", worktree_dir.display()))?;
    let test_files = test_result.unwrap_or_default();

    let snap = Snapshot {
        generated_at: project.generated_at,
        project_root: project.project_root,
        file_count: project.file_count,
        files: project.files,
        commit: oid.to_string(),
        month: ym.to_string(),
        error: None,
        test_files: Some(test_files),
    };

    // Write to cache.
    let content = serde_json::to_string_pretty(&snap)?;
    std::fs::write(&cache_file, &content)?;

    Ok(snap)
}

/// Remove any leftover `worktree-*` directories in the cache dir.
/// These can be left behind if a previous run was killed mid-scan.
fn cleanup_stale_worktrees(repo_path: &Path, cache_dir: &Path) {
    let Ok(entries) = std::fs::read_dir(cache_dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name_str) = name.to_str() else {
            continue;
        };
        if name_str.starts_with("worktree-") && entry.path().is_dir() {
            let _ = remove_worktree(repo_path, &entry.path());
            // If git worktree remove fails, force-delete the directory.
            if entry.path().exists() {
                let _ = std::fs::remove_dir_all(entry.path());
            }
        }
    }
}

fn create_worktree(repo_path: &Path, worktree_dir: &Path, commit: &str) -> Result<()> {
    // Use git CLI for worktree operations — more reliable than libgit2.
    let output = std::process::Command::new("git")
        .args(["worktree", "add", "--detach"])
        .arg(worktree_dir)
        .arg(commit)
        .current_dir(repo_path)
        .output()
        .context("failed to run git worktree add")?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        anyhow::bail!("git worktree add failed: {stderr}");
    }
    Ok(())
}

fn remove_worktree(repo_path: &Path, worktree_dir: &Path) -> Result<()> {
    let output = std::process::Command::new("git")
        .args(["worktree", "remove", "--force"])
        .arg(worktree_dir)
        .current_dir(repo_path)
        .output()
        .context("failed to run git worktree remove")?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        eprintln!("warning: git worktree remove failed: {stderr}");
    }
    Ok(())
}

/// A simple counting semaphore for bounding parallelism.
mod semaphore {
    use std::sync::{Condvar, Mutex};

    pub struct Semaphore {
        state: Mutex<usize>,
        cond: Condvar,
    }

    pub struct Permit<'a> {
        sem: &'a Semaphore,
    }

    impl Semaphore {
        pub fn new(permits: usize) -> Self {
            Self {
                state: Mutex::new(permits),
                cond: Condvar::new(),
            }
        }

        pub fn acquire(&self) -> Permit<'_> {
            let mut count = self.state.lock().unwrap();
            while *count == 0 {
                count = self.cond.wait(count).unwrap();
            }
            *count -= 1;
            Permit { sem: self }
        }
    }

    impl Drop for Permit<'_> {
        fn drop(&mut self) {
            let mut count = self.sem.state.lock().unwrap();
            *count += 1;
            self.sem.cond.notify_one();
        }
    }
}

use semaphore::Semaphore;

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::PathBuf;
    use tempfile::TempDir;

    fn setup_test_repo_with_commits() -> (TempDir, PathBuf) {
        let tmp = TempDir::new().unwrap();
        let repo_path = tmp.path().to_path_buf();

        // Init repo.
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

        // Create a TS file and commit it.
        let src_dir = repo_path.join("src");
        fs::create_dir_all(&src_dir).unwrap();
        fs::write(src_dir.join("index.ts"), "const x: number = 1;\n").unwrap();

        std::process::Command::new("git")
            .args(["add", "."])
            .current_dir(&repo_path)
            .output()
            .unwrap();

        // Commit with a date in Jan 2024 (before the 15th).
        std::process::Command::new("git")
            .args(["commit", "-m", "init"])
            .env("GIT_AUTHOR_DATE", "2024-01-10T00:00:00Z")
            .env("GIT_COMMITTER_DATE", "2024-01-10T00:00:00Z")
            .current_dir(&repo_path)
            .output()
            .unwrap();

        // Create main branch.
        std::process::Command::new("git")
            .args(["branch", "-M", "main"])
            .current_dir(&repo_path)
            .output()
            .unwrap();

        (tmp, repo_path)
    }

    #[test]
    fn snapshot_loop_single_month() {
        let (tmp, repo_path) = setup_test_repo_with_commits();
        let cache_dir = tmp.path().join("cache");

        let since = YearMonth::parse("2024-01").unwrap();
        let until = YearMonth::parse("2024-01").unwrap();

        let snaps = run_snapshot_loop(&SnapshotConfig {
            repo_path: &repo_path,
            branch: "main",
            since: &since,
            until: &until,
            excludes: &[],
            cache_dir: &cache_dir,
            parallelism: 1,
        })
        .unwrap();

        assert_eq!(snaps.len(), 1);
        assert_eq!(snaps[0].month, "2024-01");
        assert!(snaps[0].file_count > 0);
        assert!(snaps[0].error.is_none());
    }

    #[test]
    fn snapshot_loop_uses_cache() {
        let (tmp, repo_path) = setup_test_repo_with_commits();
        let cache_dir = tmp.path().join("cache");

        let since = YearMonth::parse("2024-01").unwrap();
        let until = YearMonth::parse("2024-01").unwrap();

        let cfg = SnapshotConfig {
            repo_path: &repo_path,
            branch: "main",
            since: &since,
            until: &until,
            excludes: &[],
            cache_dir: &cache_dir,
            parallelism: 1,
        };

        // First run — creates cache.
        let snaps1 = run_snapshot_loop(&cfg).unwrap();

        // Second run — uses cache.
        let snaps2 = run_snapshot_loop(&cfg).unwrap();

        assert_eq!(snaps1[0].commit, snaps2[0].commit);
        assert_eq!(snaps1[0].file_count, snaps2[0].file_count);
    }

    #[test]
    fn snapshot_loop_empty_month() {
        let (tmp, repo_path) = setup_test_repo_with_commits();
        let cache_dir = tmp.path().join("cache");

        // Ask for a month before any commits.
        let since = YearMonth::parse("2020-01").unwrap();
        let until = YearMonth::parse("2020-01").unwrap();

        let snaps = run_snapshot_loop(&SnapshotConfig {
            repo_path: &repo_path,
            branch: "main",
            since: &since,
            until: &until,
            excludes: &[],
            cache_dir: &cache_dir,
            parallelism: 1,
        })
        .unwrap();

        assert_eq!(snaps.len(), 1);
        assert_eq!(snaps[0].file_count, 0);
    }

    /// Regression: when cache_dir is outside the repo (e.g. running varves
    /// from a different directory), worktrees must still be created and scanned
    /// correctly. Previously the relative cache path was resolved against the
    /// repo's cwd in git-worktree-add but against the process cwd in scan.
    #[test]
    fn snapshot_loop_cache_dir_outside_repo() {
        let (_repo_tmp, repo_path) = setup_test_repo_with_commits();
        let cache_tmp = TempDir::new().unwrap();
        let cache_dir = cache_tmp.path().join("cache");

        let since = YearMonth::parse("2024-01").unwrap();
        let until = YearMonth::parse("2024-01").unwrap();

        let snaps = run_snapshot_loop(&SnapshotConfig {
            repo_path: &repo_path,
            branch: "main",
            since: &since,
            until: &until,
            excludes: &[],
            cache_dir: &cache_dir,
            parallelism: 1,
        })
        .unwrap();

        assert_eq!(snaps.len(), 1);
        assert_eq!(snaps[0].month, "2024-01");
        assert!(snaps[0].file_count > 0, "expected files but got {}", snaps[0].file_count);
        assert!(snaps[0].error.is_none());
    }

    #[test]
    fn semaphore_basic() {
        let sem = Semaphore::new(2);
        {
            let _p1 = sem.acquire();
            let _p2 = sem.acquire();
            // Both permits acquired.
        }
        // Both released — can acquire again.
        let _p3 = sem.acquire();
    }
}
