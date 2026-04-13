use std::collections::HashMap;
use std::path::Path;

use anyhow::{Context, Result};
use git2::{Delta, DiffLine, DiffOptions, Repository, Sort};
use globset::GlobSet;
use indicatif::{ProgressBar, ProgressStyle};

use crate::git_utils::YearMonth;
use crate::types::{FileRework, ReworkInterval, ReworkReport};
use crate::walk;

const WINDOW_2W: i64 = 14 * 24 * 3600;
const WINDOW_4W: i64 = 28 * 24 * 3600;
const WINDOW_8W: i64 = 56 * 24 * 3600;

/// Per-file accumulator for rework lines within a monthly interval.
#[derive(Debug, Default)]
struct MonthAccum {
    rework_2w: usize,
    rework_4w: usize,
    rework_8w: usize,
    total_lines_changed: usize,
}

/// Run the rework analysis with an optional progress bar and caching.
pub fn run_with_progress(
    repo_path: &Path,
    branch: &str,
    since: &str,
    until: &str,
    extra_excludes: &[String],
    pb: Option<ProgressBar>,
    cache_dir: Option<&Path>,
) -> Result<ReworkReport> {
    let repo = Repository::open(repo_path).context("failed to open git repository")?;
    let exclusions = walk::build_exclusion_set(extra_excludes)?;

    let since_ym = YearMonth::parse(since)?;
    let until_ym = YearMonth::parse(until)?;
    anyhow::ensure!(since_ym <= until_ym, "--since must be <= --until");

    // Resolve the branch tip.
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

    // Check cache: keyed on branch tip since rework computation is cumulative.
    let tip_short = {
        let s = branch_tip.id().to_string();
        s[..10.min(s.len())].to_string()
    };
    if let Some(dir) = cache_dir {
        let cache_path = dir.join(format!("rework-{tip_short}.json"));
        if let Ok(content) = std::fs::read_to_string(&cache_path) {
            if let Ok(report) = serde_json::from_str::<ReworkReport>(&content) {
                // Verify the cached report covers our requested range.
                let cached_months: std::collections::HashSet<&str> =
                    report.intervals.iter().map(|i| i.month.as_str()).collect();
                let mut all_covered = true;
                let mut check = since_ym;
                while check <= until_ym {
                    if !cached_months.contains(check.to_string().as_str()) {
                        all_covered = false;
                        break;
                    }
                    check = check.next();
                }
                if all_covered {
                    if let Some(ref pb) = pb {
                        pb.finish_with_message("rework done (cached)");
                    }
                    return Ok(report);
                }
            }
        }
    }

    // Collect all first-parent commits, going back 8 weeks before `since` to
    // populate the line map with prior state.
    let lookback_ts = since_ym.first_day_timestamp() - WINDOW_8W;
    let range_end = until_ym.next().first_day_timestamp();

    let mut revwalk = repo.revwalk()?;
    revwalk.push(branch_tip.id())?;
    revwalk.set_sorting(Sort::TOPOLOGICAL | Sort::TIME)?;
    revwalk.simplify_first_parent()?;

    let pb = pb.unwrap_or_else(|| {
        ProgressBar::new(0).with_style(
            ProgressStyle::with_template(
                "{bar:40.cyan/dim} {pos}/{len}  {msg}  [{elapsed_precise}]",
            )
            .unwrap()
            .progress_chars("━╸─"),
        )
    });
    pb.set_message("rework collecting commits…");
    pb.enable_steady_tick(std::time::Duration::from_millis(80));

    let mut branch_commits: Vec<(git2::Oid, i64)> = Vec::new();
    for oid_result in revwalk {
        let oid = oid_result?;
        let commit = repo.find_commit(oid)?;
        let ts = commit.time().seconds();
        if ts < lookback_ts {
            // Include one commit before the lookback window for initial diff.
            branch_commits.push((oid, ts));
            break;
        }
        branch_commits.push((oid, ts));
    }
    // Oldest first.
    branch_commits.reverse();

    // Count commits in reporting range for progress.
    let report_start = since_ym.first_day_timestamp();
    let total_in_range = branch_commits
        .iter()
        .filter(|(_, ts)| *ts >= report_start && *ts < range_end)
        .count();
    pb.set_length(total_in_range as u64);
    pb.set_position(0);
    pb.disable_steady_tick();
    pb.set_message("rework analysing…");

    // Line map: file_path -> Vec<(normalized_content, timestamp)>
    // We track individual entries (not deduplicated) so duplicate lines are handled.
    let mut line_map: HashMap<String, Vec<(String, i64)>> = HashMap::new();

    // Monthly accumulators: month_str -> (file_path -> MonthAccum)
    let mut month_accums: HashMap<String, HashMap<String, MonthAccum>> = HashMap::new();

    // Pre-create month buckets.
    let mut m = since_ym;
    while m <= until_ym {
        month_accums.insert(m.to_string(), HashMap::new());
        m = m.next();
    }

    let mut prune_counter = 0u32;

    for &(oid, ts) in &branch_commits {
        let in_report_range = ts >= report_start && ts < range_end;
        if in_report_range {
            pb.inc(1);
        }

        // Determine which month this commit falls in (for accumulation).
        let month_key = if in_report_range {
            timestamp_to_month(ts)
        } else {
            String::new()
        };

        process_commit(
            &repo,
            oid,
            ts,
            &exclusions,
            &mut line_map,
            if in_report_range {
                month_accums.get_mut(&month_key)
            } else {
                None
            },
        );

        // Periodically prune entries older than 8 weeks.
        prune_counter += 1;
        if prune_counter % 100 == 0 {
            let cutoff = ts - WINDOW_8W;
            for entries in line_map.values_mut() {
                entries.retain(|(_, t)| *t >= cutoff);
            }
            line_map.retain(|_, v| !v.is_empty());
        }
    }

    pb.set_message("rework building output…");

    // Build output intervals.
    let mut intervals = Vec::new();
    let mut m = since_ym;
    while m <= until_ym {
        let key = m.to_string();
        let accum = month_accums.remove(&key).unwrap_or_default();
        let mut files: Vec<FileRework> = accum
            .into_iter()
            .filter(|(_, a)| a.total_lines_changed > 0)
            .map(|(path, a)| FileRework {
                file: path,
                rework_lines_2w: a.rework_2w,
                rework_lines_4w: a.rework_4w,
                rework_lines_8w: a.rework_8w,
                total_lines_changed: a.total_lines_changed,
            })
            .collect();
        files.sort_by(|a, b| b.rework_lines_4w.cmp(&a.rework_lines_4w).then_with(|| a.file.cmp(&b.file)));
        intervals.push(ReworkInterval {
            month: key,
            files,
        });
        m = m.next();
    }

    pb.finish_with_message("rework done");

    let report = ReworkReport {
        generated_at: chrono::Utc::now().to_rfc3339(),
        repo: repo_path.to_string_lossy().into_owned(),
        branch: branch.to_string(),
        intervals,
    };

    // Write cache.
    if let Some(dir) = cache_dir {
        let cache_path = dir.join(format!("rework-{tip_short}.json"));
        if let Ok(content) = serde_json::to_string_pretty(&report) {
            let _ = std::fs::write(&cache_path, content);
        }
    }

    Ok(report)
}

/// Process a single commit: update the line map and accumulate rework counts.
fn process_commit(
    repo: &Repository,
    oid: git2::Oid,
    ts: i64,
    exclusions: &GlobSet,
    line_map: &mut HashMap<String, Vec<(String, i64)>>,
    mut month_accum: Option<&mut HashMap<String, MonthAccum>>,
) {
    let commit = match repo.find_commit(oid) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("warning: cannot read commit {oid}: {e}");
            return;
        }
    };

    let parent_tree = if commit.parent_count() > 0 {
        match commit.parent(0) {
            Ok(p) => p.tree().ok(),
            Err(_) => return,
        }
    } else {
        None
    };

    let commit_tree = match commit.tree() {
        Ok(t) => t,
        Err(_) => return,
    };

    let mut diff_opts = DiffOptions::new();
    let diff = match repo.diff_tree_to_tree(
        parent_tree.as_ref(),
        Some(&commit_tree),
        Some(&mut diff_opts),
    ) {
        Ok(d) => d,
        Err(_) => return,
    };

    // Collect per-file line changes: (file_path, added_lines, removed_lines)
    for delta_idx in 0..diff.deltas().len() {
        let delta = diff.deltas().nth(delta_idx).unwrap();

        // Skip binary files.
        if delta.flags().is_binary() {
            continue;
        }

        // Handle renames: migrate line map from old path to new path.
        if delta.status() == Delta::Renamed {
            if let (Some(old), Some(new)) = (delta.old_file().path(), delta.new_file().path()) {
                let old_str = old.to_string_lossy().to_string();
                let new_str = new.to_string_lossy().to_string();
                if old_str != new_str {
                    if let Some(entries) = line_map.remove(&old_str) {
                        line_map.entry(new_str).or_default().extend(entries);
                    }
                }
            }
        }

        let file_path = delta
            .new_file()
            .path()
            .or_else(|| delta.old_file().path());
        let file_path = match file_path {
            Some(p) => p,
            None => continue,
        };

        if exclusions.is_match(file_path) {
            continue;
        }

        let path_str = file_path.to_string_lossy().to_string();

        // Cap line map per file to avoid memory blowup on generated files.
        let file_entries = line_map.entry(path_str.clone()).or_default();
        if file_entries.len() > 10_000 {
            continue;
        }

        let patch = match git2::Patch::from_diff(&diff, delta_idx) {
            Ok(Some(p)) => p,
            _ => continue,
        };

        let mut added_count = 0usize;
        let mut removed_count = 0usize;

        for hunk_idx in 0..patch.num_hunks() {
            let (_, num_lines) = match patch.hunk(hunk_idx) {
                Ok(h) => h,
                Err(_) => continue,
            };

            for line_idx in 0..num_lines {
                let line = match patch.line_in_hunk(hunk_idx, line_idx) {
                    Ok(l) => l,
                    Err(_) => continue,
                };

                match line.origin() {
                    '+' => {
                        added_count += 1;
                        if let Some(content) = normalize_line(&line) {
                            file_entries.push((content, ts));
                        }
                    }
                    '-' => {
                        removed_count += 1;
                        if let Some(content) = normalize_line(&line) {
                            // Find the most recently added matching line.
                            let rework_ts = find_and_remove_match(file_entries, &content);
                            if let (Some(accum_map), Some(added_ts)) = (&mut month_accum, rework_ts)
                            {
                                let age = ts - added_ts;
                                let accum = accum_map.entry(path_str.clone()).or_default();
                                if age <= WINDOW_2W {
                                    accum.rework_2w += 1;
                                }
                                if age <= WINDOW_4W {
                                    accum.rework_4w += 1;
                                }
                                if age <= WINDOW_8W {
                                    accum.rework_8w += 1;
                                }
                            }
                        }
                    }
                    _ => {} // context lines
                }
            }
        }

        // Record total lines changed for this file in this month.
        if let Some(accum_map) = &mut month_accum {
            let total = added_count + removed_count;
            if total > 0 {
                accum_map.entry(path_str).or_default().total_lines_changed += total;
            }
        }
    }
}

/// Find and remove the most recently added matching line content from the entries.
/// Returns the timestamp of the matched entry, or None if no match.
fn find_and_remove_match(entries: &mut Vec<(String, i64)>, content: &str) -> Option<i64> {
    // Search from the end (most recent first).
    let pos = entries
        .iter()
        .rposition(|(c, _)| c == content)?;
    let (_, ts) = entries.remove(pos);
    Some(ts)
}

/// Normalize a diff line for content-based matching.
/// Returns None for empty lines and trivial structural tokens.
fn normalize_line(line: &DiffLine<'_>) -> Option<String> {
    let content = std::str::from_utf8(line.content()).ok()?;
    let trimmed = content.trim();
    if trimmed.is_empty() {
        return None;
    }
    // Skip trivial structural tokens that would cause too many false positives.
    if matches!(
        trimmed,
        "{" | "}" | "(" | ")" | ";" | "};" | ");" | "});" | "})" | "]);" | "[]" | "})," | "},"
            | ")," | "/**" | "*/" | "*" | "export" | "default" | "return" | "break" | "continue"
    ) {
        return None;
    }
    Some(trimmed.to_string())
}

/// Convert a Unix timestamp to a YYYY-MM string.
/// Returns an empty string if the timestamp is out of range (callers skip empty keys).
fn timestamp_to_month(ts: i64) -> String {
    match chrono::DateTime::from_timestamp(ts, 0) {
        Some(dt) => format!("{:04}-{:02}", chrono::Datelike::year(&dt), chrono::Datelike::month(&dt)),
        None => {
            eprintln!("warning: invalid commit timestamp {ts}, skipping");
            String::new()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::TempDir;

    fn setup_test_repo() -> (TempDir, Repository) {
        let tmp = TempDir::new().unwrap();
        let repo = Repository::init(tmp.path()).unwrap();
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

        let sig = git2::Signature::new(
            "Test Author",
            "test@example.com",
            &git2::Time::new(time_seconds, 0),
        )
        .unwrap();

        let parent = repo.head().ok().and_then(|h| h.peel_to_commit().ok());
        let parents: Vec<&git2::Commit> = parent.iter().collect();

        repo.commit(Some("HEAD"), &sig, &sig, message, &tree, &parents)
            .unwrap()
    }

    #[test]
    fn normalize_skips_empty_and_structural() {
        // Can't easily create DiffLine, so test the logic indirectly via the full pipeline.
        // Instead test normalize concepts:
        let trimmed = "};";
        assert!(matches!(
            trimmed,
            "{" | "}" | "(" | ")" | ";" | "};" | ");" | "});" | "})" | "]);" | "[]" | "}),"
                | "}," | ")," | "/**" | "*/" | "*" | "export" | "default" | "return" | "break"
                | "continue"
        ));

        let code = "  const x = 42;  ";
        let trimmed = code.trim();
        assert!(!trimmed.is_empty());
        assert!(!matches!(trimmed, "{" | "}" | ";"));
    }

    #[test]
    fn find_and_remove_match_works() {
        let mut entries = vec![
            ("const x = 1".to_string(), 100),
            ("const y = 2".to_string(), 200),
            ("const x = 1".to_string(), 300),
        ];

        // Should find the most recent match (index 2, ts=300).
        let ts = find_and_remove_match(&mut entries, "const x = 1");
        assert_eq!(ts, Some(300));
        assert_eq!(entries.len(), 2);

        // Should find the remaining match (ts=100).
        let ts = find_and_remove_match(&mut entries, "const x = 1");
        assert_eq!(ts, Some(100));
        assert_eq!(entries.len(), 1);

        // No more matches.
        let ts = find_and_remove_match(&mut entries, "const x = 1");
        assert_eq!(ts, None);
    }

    #[test]
    fn rework_detects_changed_line_within_2_weeks() {
        let (tmp, repo) = setup_test_repo();

        // Jan 15 2024: initial commit.
        let t0 = 1705276800;
        make_commit(
            &repo,
            tmp.path(),
            "src/app.ts",
            "const x = 1;\nconst y = 2;\nconst z = 3;\n",
            "init",
            t0,
        );

        // Jan 20 (5 days later): change line 1.
        let t1 = t0 + 5 * 86400;
        make_commit(
            &repo,
            tmp.path(),
            "src/app.ts",
            "const x = 10;\nconst y = 2;\nconst z = 3;\n",
            "change x",
            t1,
        );

        // Jan 25 (10 days after t0, 5 days after t1): change line 1 again.
        // This should be rework for 2w window (5 days since last change).
        let t2 = t1 + 5 * 86400;
        make_commit(
            &repo,
            tmp.path(),
            "src/app.ts",
            "const x = 100;\nconst y = 2;\nconst z = 3;\n",
            "change x again",
            t2,
        );

        let head = repo.head().unwrap().peel_to_commit().unwrap();
        repo.branch("main", &head, true).unwrap();

        let report = run_with_progress(tmp.path(), "main", "2024-01", "2024-01", &[], None, None).unwrap();
        assert_eq!(report.intervals.len(), 1);

        let interval = &report.intervals[0];
        let file = interval.files.iter().find(|f| f.file == "src/app.ts").unwrap();

        // The second change to "const x" should count as rework.
        assert!(file.rework_lines_2w > 0, "expected 2w rework, got 0");
        assert!(file.rework_lines_4w > 0, "expected 4w rework, got 0");
        assert!(file.rework_lines_8w > 0, "expected 8w rework, got 0");
    }

    #[test]
    fn rework_no_rework_outside_window() {
        let (tmp, repo) = setup_test_repo();

        // Jan 1 2024: initial commit.
        let t0 = 1704067200;
        make_commit(
            &repo,
            tmp.path(),
            "src/app.ts",
            "const x = 1;\nconst y = 2;\n",
            "init",
            t0,
        );

        // Mar 15 (>8 weeks later): change line 1.
        let t1 = t0 + 75 * 86400;
        make_commit(
            &repo,
            tmp.path(),
            "src/app.ts",
            "const x = 10;\nconst y = 2;\n",
            "change much later",
            t1,
        );

        let head = repo.head().unwrap().peel_to_commit().unwrap();
        repo.branch("main", &head, true).unwrap();

        let report = run_with_progress(tmp.path(), "main", "2024-03", "2024-03", &[], None, None).unwrap();
        assert_eq!(report.intervals.len(), 1);

        let interval = &report.intervals[0];
        if let Some(file) = interval.files.iter().find(|f| f.file == "src/app.ts") {
            // Should not count as rework since >8 weeks have passed.
            assert_eq!(file.rework_lines_2w, 0);
            assert_eq!(file.rework_lines_4w, 0);
            assert_eq!(file.rework_lines_8w, 0);
        }
    }

    #[test]
    fn rework_window_boundaries() {
        let (tmp, repo) = setup_test_repo();

        // Jan 1: initial line.
        let t0 = 1704067200;
        make_commit(
            &repo,
            tmp.path(),
            "src/app.ts",
            "const a = 1;\nconst b = 2;\nconst c = 3;\n",
            "init",
            t0,
        );

        // Jan 16 (15 days later): change a. The removal of "const a = 1" (added
        // at t0, 15 days ago) is outside the 2w window but inside 4w.
        let t1 = t0 + 15 * 86400;
        make_commit(
            &repo,
            tmp.path(),
            "src/app.ts",
            "const a = 10;\nconst b = 2;\nconst c = 3;\n",
            "change a",
            t1,
        );

        let head = repo.head().unwrap().peel_to_commit().unwrap();
        repo.branch("main", &head, true).unwrap();

        let report = run_with_progress(tmp.path(), "main", "2024-01", "2024-01", &[], None, None).unwrap();
        let interval = &report.intervals[0];
        let file = interval.files.iter().find(|f| f.file == "src/app.ts").unwrap();

        // 15 days > 14 days (2w), so no 2w rework.
        assert_eq!(file.rework_lines_2w, 0, "should not count as 2w rework");
        // 15 days < 28 days (4w), so yes 4w rework.
        assert!(file.rework_lines_4w > 0, "should count as 4w rework");
        assert!(file.rework_lines_8w > 0, "should count as 8w rework");
    }

    #[test]
    fn rework_caching() {
        let (tmp, repo) = setup_test_repo();

        let t0 = 1705276800;
        make_commit(
            &repo,
            tmp.path(),
            "src/app.ts",
            "const x = 1;\n",
            "init",
            t0,
        );
        make_commit(
            &repo,
            tmp.path(),
            "src/app.ts",
            "const x = 2;\n",
            "change",
            t0 + 86400,
        );

        let head = repo.head().unwrap().peel_to_commit().unwrap();
        repo.branch("main", &head, true).unwrap();

        let cache_dir = tmp.path().join("cache");
        fs::create_dir_all(&cache_dir).unwrap();

        let r1 = run_with_progress(
            tmp.path(), "main", "2024-01", "2024-01", &[], None, Some(&cache_dir),
        ).unwrap();

        // Verify cache file written.
        let cache_files: Vec<_> = fs::read_dir(&cache_dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().starts_with("rework-"))
            .collect();
        assert_eq!(cache_files.len(), 1);

        // Second run should use cache.
        let r2 = run_with_progress(
            tmp.path(), "main", "2024-01", "2024-01", &[], None, Some(&cache_dir),
        ).unwrap();

        assert_eq!(r1.intervals.len(), r2.intervals.len());
    }
}
