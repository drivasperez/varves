use std::fmt;

use anyhow::{Context, Result};

/// Parsed YYYY-MM value.
// r[impl git-utils.year-month]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct YearMonth {
    pub year: i32,
    pub month: u32,
}

impl YearMonth {
    pub fn parse(s: &str) -> Result<Self> {
        let parts: Vec<&str> = s.split('-').collect();
        anyhow::ensure!(parts.len() == 2, "expected YYYY-MM format, got {s:?}");
        let year: i32 = parts[0].parse().context("invalid year")?;
        let month: u32 = parts[1].parse().context("invalid month")?;
        anyhow::ensure!((1..=12).contains(&month), "month must be 1-12, got {month}");
        Ok(YearMonth { year, month })
    }

    /// Return the first day of this month as a Unix timestamp (UTC midnight).
    pub fn first_day_timestamp(&self) -> i64 {
        use chrono::{NaiveDate, NaiveTime, TimeZone, Utc};
        let date = NaiveDate::from_ymd_opt(self.year, self.month, 1).unwrap();
        let dt = date.and_time(NaiveTime::MIN);
        Utc.from_utc_datetime(&dt).timestamp()
    }

    pub fn prev(&self) -> YearMonth {
        if self.month == 1 {
            YearMonth {
                year: self.year - 1,
                month: 12,
            }
        } else {
            YearMonth {
                year: self.year,
                month: self.month - 1,
            }
        }
    }

    pub fn next(&self) -> YearMonth {
        if self.month == 12 {
            YearMonth {
                year: self.year + 1,
                month: 1,
            }
        } else {
            YearMonth {
                year: self.year,
                month: self.month + 1,
            }
        }
    }

    /// Generate all months from `self` to `end` (inclusive).
    pub fn range_to(&self, end: &YearMonth) -> Vec<YearMonth> {
        let mut result = Vec::new();
        let mut current = *self;
        while current <= *end {
            result.push(current);
            current = current.next();
        }
        result
    }
}

impl fmt::Display for YearMonth {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:04}-{:02}", self.year, self.month)
    }
}

/// Resolve the last first-parent commit on `branch` whose timestamp is before
/// the 15th of the given month. Returns `None` if no such commit exists.
#[cfg(test)]
fn resolve_commit_at_month(
    repo: &git2::Repository,
    branch: &str,
    month: &YearMonth,
) -> Result<Option<git2::Oid>> {
    use chrono::{NaiveDate, NaiveTime, TimeZone, Utc};
    use git2::Sort;

    // Cutoff: 15th of the month at midnight UTC.
    let cutoff_date = NaiveDate::from_ymd_opt(month.year, month.month, 15).unwrap();
    let cutoff_ts = Utc
        .from_utc_datetime(&cutoff_date.and_time(NaiveTime::MIN))
        .timestamp();

    // Resolve branch tip.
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
    revwalk.set_sorting(Sort::TOPOLOGICAL | Sort::TIME)?;
    revwalk.simplify_first_parent()?;

    // Walk backwards from tip; first commit with ts < cutoff is our target.
    for oid_result in revwalk {
        let oid = oid_result?;
        let commit = repo.find_commit(oid)?;
        let ts = commit.time().seconds();
        if ts < cutoff_ts {
            return Ok(Some(oid));
        }
    }

    Ok(None)
}

/// Resolve commits for multiple months in a single revwalk.
///
/// For each month, finds the last first-parent commit before the 15th.
/// Much faster than calling `resolve_commit_at_month` per month, since it
/// walks the history only once.
// r[impl git-utils.bulk-commit-resolution]
pub fn resolve_commits_bulk(
    repo: &git2::Repository,
    branch: &str,
    months: &[YearMonth],
) -> Result<Vec<(YearMonth, Option<git2::Oid>)>> {
    use chrono::{NaiveDate, NaiveTime, TimeZone, Utc};
    use git2::Sort;

    if months.is_empty() {
        return Ok(Vec::new());
    }

    // Build sorted cutoff timestamps (latest first, matching revwalk order).
    let mut cutoffs: Vec<(YearMonth, i64, Option<git2::Oid>)> = months
        .iter()
        .map(|ym| {
            let cutoff_date = NaiveDate::from_ymd_opt(ym.year, ym.month, 15).unwrap();
            let cutoff_ts = Utc
                .from_utc_datetime(&cutoff_date.and_time(NaiveTime::MIN))
                .timestamp();
            (*ym, cutoff_ts, None)
        })
        .collect();
    // Sort by cutoff descending — we'll match them as the revwalk goes back in time.
    cutoffs.sort_by(|a, b| b.1.cmp(&a.1));

    // Resolve branch tip.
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
    revwalk.set_sorting(Sort::TOPOLOGICAL | Sort::TIME)?;
    revwalk.simplify_first_parent()?;

    // Index into cutoffs — the next unresolved month (latest cutoff first).
    let mut cursor = 0;

    for oid_result in revwalk {
        if cursor >= cutoffs.len() {
            break; // All months resolved.
        }
        let oid = oid_result?;
        let commit = repo.find_commit(oid)?;
        let ts = commit.time().seconds();

        // This commit satisfies all unresolved months whose cutoff is > ts.
        while cursor < cutoffs.len() && ts < cutoffs[cursor].1 {
            cutoffs[cursor].2 = Some(oid);
            cursor += 1;
        }
    }

    // Build result in original month order.
    let result_map: std::collections::HashMap<YearMonth, Option<git2::Oid>> = cutoffs
        .into_iter()
        .map(|(ym, _, oid)| (ym, oid))
        .collect();

    Ok(months
        .iter()
        .map(|ym| (*ym, result_map.get(ym).copied().flatten()))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_and_next() {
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
    fn parse_rejects_invalid() {
        assert!(YearMonth::parse("2024").is_err());
        assert!(YearMonth::parse("2024-13").is_err());
        assert!(YearMonth::parse("2024-00").is_err());
        assert!(YearMonth::parse("abc-01").is_err());
    }

    #[test]
    fn display_format() {
        let ym = YearMonth { year: 2024, month: 3 };
        assert_eq!(ym.to_string(), "2024-03");
    }

    #[test]
    fn range_to_generates_inclusive_range() {
        let start = YearMonth::parse("2024-10").unwrap();
        let end = YearMonth::parse("2025-02").unwrap();
        let range = start.range_to(&end);
        let labels: Vec<String> = range.iter().map(|ym| ym.to_string()).collect();
        assert_eq!(labels, vec!["2024-10", "2024-11", "2024-12", "2025-01", "2025-02"]);
    }

    #[test]
    fn range_to_single_month() {
        let ym = YearMonth::parse("2024-06").unwrap();
        let range = ym.range_to(&ym);
        assert_eq!(range.len(), 1);
        assert_eq!(range[0], ym);
    }

    #[test]
    fn prev_wraps_year_boundary() {
        let jan = YearMonth { year: 2025, month: 1 };
        let prev = jan.prev();
        assert_eq!(prev.year, 2024);
        assert_eq!(prev.month, 12);
    }

    #[test]
    fn prev_within_year() {
        let jun = YearMonth { year: 2024, month: 6 };
        let prev = jun.prev();
        assert_eq!(prev.year, 2024);
        assert_eq!(prev.month, 5);
    }

    #[test]
    fn prev_next_roundtrip() {
        let ym = YearMonth { year: 2024, month: 7 };
        assert_eq!(ym.prev().next(), ym);
        assert_eq!(ym.next().prev(), ym);
    }

    #[test]
    fn bulk_resolve_matches_individual() {
        // Create a repo with commits in two different months.
        let tmp = tempfile::TempDir::new().unwrap();
        let repo = git2::Repository::init(tmp.path()).unwrap();
        let mut config = repo.config().unwrap();
        config.set_str("user.name", "Test").unwrap();
        config.set_str("user.email", "t@t.com").unwrap();

        let make_commit = |ts: i64, msg: &str, parent: Option<&git2::Commit>| -> git2::Oid {
            let sig = git2::Signature::new("Test", "t@t.com", &git2::Time::new(ts, 0)).unwrap();
            let path = tmp.path().join("f.ts");
            std::fs::write(&path, format!("{msg}\n")).unwrap();
            let mut index = repo.index().unwrap();
            index.add_path(std::path::Path::new("f.ts")).unwrap();
            index.write().unwrap();
            let tree = repo.find_tree(index.write_tree().unwrap()).unwrap();
            let parents: Vec<&git2::Commit> = parent.into_iter().collect();
            repo.commit(Some("HEAD"), &sig, &sig, msg, &tree, &parents).unwrap()
        };

        // Jan 10, 2024
        let c1 = make_commit(1704844800, "jan", None);
        let commit1 = repo.find_commit(c1).unwrap();
        // Feb 10, 2024
        let _c2 = make_commit(1707523200, "feb", Some(&commit1));

        let head = repo.head().unwrap().peel_to_commit().unwrap();
        repo.branch("main", &head, true).unwrap();

        let months = vec![
            YearMonth { year: 2024, month: 1 },
            YearMonth { year: 2024, month: 2 },
            YearMonth { year: 2024, month: 3 },
        ];

        let bulk = resolve_commits_bulk(&repo, "main", &months).unwrap();
        for (ym, bulk_oid) in &bulk {
            let individual = resolve_commit_at_month(&repo, "main", ym).unwrap();
            assert_eq!(*bulk_oid, individual, "mismatch for {ym}");
        }
    }
}
