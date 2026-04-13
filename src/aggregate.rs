use std::collections::{HashMap, HashSet};
use std::path::Path;

use anyhow::{Context, Result};
use indicatif::{ProgressBar, ProgressStyle};

use crate::import_graph::compute_import_depths;
use crate::stats::{
    self, bootstrap_ci, build_histogram, cohens_d, detect_changepoints, fit_trend,
    gini_coefficient, mean, median, pareto_ratio, percentile, rolling_average, round2, round4,
    TrendLine,
};
use crate::types::*;

// ── Constants ───────────────────────────────────────────────────────

const TREND_METRICS: &[&str] = &[
    "complexity_median",
    "complexity_p90",
    "complexity_p99",
    "complexity_mean",
    "any_per_kloc",
    "avg_imports_per_file",
    "avg_imported_by_per_file",
    "total_loc",
    "file_count",
    "test_to_code_ratio",
    "test_coverage_breadth",
    "assertion_density",
    "mock_density",
    "loc_median",
    "loc_p90",
    "orphan_count",
    "unsafe_type_ops_per_kloc",
    "comment_density",
    "fn_loc_median",
    "fn_loc_p90",
    "fn_loc_avg",
    "distinct_external_deps",
    "stale_complex_count",
    "median_file_age_months",
    "total_exports",
    "exports_per_file",
    "cycle_count",
    "files_in_cycles",
    "complexity_gini",
    "loc_gini",
    "churn_concentration",
    "single_author_ratio",
    "test_complexity_ratio",
    "max_import_depth",
    "avg_import_depth",
    "rework_ratio_2w",
    "rework_ratio_4w",
    "rework_ratio_8w",
];

const CI_METRICS: &[&str] = &[
    "complexity_median",
    "complexity_p90",
    "complexity_mean",
    "any_per_kloc",
    "avg_imports_per_file",
];

const SIMPSONS_METRICS: &[&str] = &[
    "complexity_median",
    "complexity_p90",
    "any_per_kloc",
    "avg_imports_per_file",
];

const GROUP_TREND_METRICS: &[&str] = &[
    "complexity_median",
    "complexity_p90",
    "complexity_mean",
    "any_per_kloc",
    "avg_imports_per_file",
];

const ROLLING_WINDOW: usize = 3;
const HOTSPOT_TOP_N: usize = 20;
const LEADERBOARD_TOP_N: usize = 10;
const PERSISTENT_HOTSPOT_MIN_MONTHS: usize = 3;
const EFFECT_SIZE_WINDOW: usize = 6;
const HISTOGRAM_BIN_WIDTH: f64 = 5.0;
const FILE_SIZE_BIN_WIDTH: f64 = 50.0;
const BOOTSTRAP_RESAMPLES: usize = 1000;

// ── Public entry point ──────────────────────────────────────────────

/// Aggregate snapshots, churn data, and events into a full report.
// r[impl aggregate.basic-counts]
pub fn aggregate_all(
    snapshots: &[Snapshot],
    churn: Option<&ChurnReport>,
    rework: Option<&ReworkReport>,
    events: &[EventAnnotation],
    group_depth: usize,
) -> Result<AggregatedOutput> {
    // Build churn lookup: month -> ChurnInterval.
    let churn_map: HashMap<&str, &ChurnInterval> = churn
        .map(|c| {
            c.intervals
                .iter()
                .map(|i| (i.month.as_str(), i))
                .collect()
        })
        .unwrap_or_default();

    // Build rework lookup: month -> ReworkInterval.
    let rework_map: HashMap<&str, &ReworkInterval> = rework
        .map(|r| {
            r.intervals
                .iter()
                .map(|i| (i.month.as_str(), i))
                .collect()
        })
        .unwrap_or_default();

    // 1. Aggregate each month.
    let mut months: Vec<MonthAggregate> = Vec::with_capacity(snapshots.len());
    let mut prev_paths: Option<HashSet<String>> = None;

    for snap in snapshots {
        if snap.error.is_some() {
            continue;
        }
        let churn_interval = churn_map.get(snap.month.as_str()).copied();
        let rework_interval = rework_map.get(snap.month.as_str()).copied();
        let month_agg = aggregate_month(snap, churn_interval, rework_interval, prev_paths.as_ref());
        prev_paths = Some(snap.files.iter().map(|f| f.file.clone()).collect());
        months.push(month_agg);
    }

    // 1b. Code age (needs cumulative churn state across months).
    compute_code_age(&mut months, snapshots, churn);

    // 2. Bootstrap CIs per month.
    compute_bootstrap_cis(&mut months, snapshots);

    // 3. Rolling averages.
    compute_rolling_averages(&mut months);

    // 4. Distributions.
    let distributions = compute_distributions(&months, snapshots);

    // 5. Leaderboard changes (newcomers/departures).
    compute_leaderboard_changes(&mut months, snapshots);

    // 6. Full leaderboard.
    let complexity_leaderboard = compute_leaderboard(&months);

    // 7. Persistent hotspots.
    let persistent_hotspots = compute_persistent_hotspots(&months);

    // 8. Global trends.
    let trends = compute_trends(&months);

    // 8b. Changepoint detection.
    let changepoints = compute_changepoints(&months);

    // Filter events to the report's date range.
    let filtered_events: Vec<EventAnnotation> = if let (Some(first), Some(last)) =
        (months.first(), months.last())
    {
        events
            .iter()
            .filter(|ev| {
                let event_month = &ev.date[..7.min(ev.date.len())];
                event_month >= first.month.as_str() && event_month <= last.month.as_str()
            })
            .cloned()
            .collect()
    } else {
        events.to_vec()
    };

    // 9. Segment trends.
    let segment_trends = compute_segment_trends(&months, &filtered_events);

    // 10. Effect sizes.
    let effect_sizes = compute_effect_sizes(snapshots, &filtered_events, &months);

    // 11. Groups.
    let groups = compute_groups(snapshots, &months, group_depth);

    // 12. Simpson's paradox.
    let simpsons_paradox_warnings = detect_simpsons_paradox(&trends, &groups);

    Ok(AggregatedOutput {
        generated_at: chrono::Utc::now().to_rfc3339(),
        months,
        distributions,
        events: filtered_events,
        persistent_hotspots,
        complexity_leaderboard,
        trends,
        segment_trends,
        effect_sizes,
        groups,
        simpsons_paradox_warnings,
        changepoints,
    })
}

// ── Per-month aggregation ───────────────────────────────────────────

// r[impl aggregate.basic-counts]
// r[impl aggregate.complexity-stats]
// r[impl aggregate.import-stats]
// r[impl aggregate.file-churn]
// r[impl aggregate.git-churn]
// r[impl aggregate.hotspots]
// r[impl aggregate.code-health]
// r[impl aggregate.function-size]
// r[impl aggregate.external-deps]
// r[impl aggregate.exports]
// r[impl aggregate.cycles]
// r[impl aggregate.test-metrics]
// r[impl aggregate.gini]
// r[impl aggregate.churn-concentration]
// r[impl aggregate.knowledge-concentration]
// r[impl aggregate.test-complexity-ratio]
// r[impl aggregate.import-depth]
fn aggregate_month(
    snap: &Snapshot,
    churn_interval: Option<&ChurnInterval>,
    rework_interval: Option<&ReworkInterval>,
    prev_paths: Option<&HashSet<String>>,
) -> MonthAggregate {
    let files = &snap.files;
    let file_count = files.len();

    let total_loc: usize = files.iter().map(|f| f.loc).sum();
    let total_blank_lines: usize = files.iter().map(|f| f.blank_lines).sum();
    let total_functions: usize = files.iter().map(|f| f.functions).sum();
    let total_any_count: usize = files.iter().map(|f| f.any_count).sum();
    let any_per_kloc = if total_loc > 0 {
        round2((total_any_count as f64 / total_loc as f64) * 1000.0)
    } else {
        0.0
    };

    // Complexity stats (only files with functions > 0).
    let mut complexities: Vec<f64> = files
        .iter()
        .filter(|f| f.functions > 0)
        .map(|f| f.max_cognitive_complexity as f64)
        .collect();
    complexities.sort_by(|a, b| a.partial_cmp(b).unwrap());

    let complexity_median = round2(median(&complexities));
    let complexity_p90 = round2(percentile(&complexities, 90.0));
    let complexity_p99 = round2(percentile(&complexities, 99.0));
    let complexity_mean = round2(mean(&complexities));
    let complexity_skewness = round2(stats::pearson_skewness(&complexities, &complexities));

    // Import stats.
    let total_imports: usize = files.iter().map(|f| f.imports.len()).sum();
    let total_imported_by: usize = files.iter().map(|f| f.imported_by.len()).sum();
    let avg_imports_per_file = if file_count > 0 {
        round2(total_imports as f64 / file_count as f64)
    } else {
        0.0
    };
    let avg_imported_by_per_file = if file_count > 0 {
        round2(total_imported_by as f64 / file_count as f64)
    } else {
        0.0
    };

    // File churn (new/removed/surviving).
    let (new_files, removed_files, surviving_files, churn_ratio) =
        if let Some(prev) = prev_paths {
            let current_paths: HashSet<&str> = files.iter().map(|f| f.file.as_str()).collect();
            let new = current_paths.iter().filter(|p| !prev.contains(**p)).count();
            let removed = prev.iter().filter(|p| !current_paths.contains(p.as_str())).count();
            let surviving = current_paths.iter().filter(|p| prev.contains(**p)).count();
            let ratio = if !prev.is_empty() {
                round2((new + removed) as f64 / prev.len() as f64)
            } else {
                0.0
            };
            (Some(new), Some(removed), Some(surviving), Some(ratio))
        } else {
            (None, None, None, None)
        };

    // Churn data.
    let (total_commits, files_changed, total_lines_added, total_lines_removed, change_volume) =
        if let Some(ci) = churn_interval {
            let la: usize = ci.files.iter().map(|f| f.lines_added).sum();
            let lr: usize = ci.files.iter().map(|f| f.lines_removed).sum();
            (
                Some(ci.total_commits),
                Some(ci.files.len()),
                Some(la),
                Some(lr),
                Some(la + lr),
            )
        } else {
            (None, None, None, None, None)
        };

    // Hotspots.
    let (top_hotspots, hotspot_summary) = if let Some(ci) = churn_interval {
        let file_map: HashMap<&str, &FileMetrics> =
            files.iter().map(|f| (f.file.as_str(), f)).collect();
        let mut hotspots: Vec<HotspotEntry> = ci
            .files
            .iter()
            .filter_map(|cf| {
                let fm = file_map.get(cf.file.as_str())?;
                let score = cf.commits as u64 * fm.max_cognitive_complexity as u64;
                Some(HotspotEntry {
                    file: cf.file.clone(),
                    commits: cf.commits,
                    lines_added: cf.lines_added,
                    lines_removed: cf.lines_removed,
                    distinct_authors: cf.distinct_authors,
                    max_cognitive_complexity: fm.max_cognitive_complexity,
                    hotspot_score: score,
                })
            })
            .collect();
        hotspots.sort_by(|a, b| b.hotspot_score.cmp(&a.hotspot_score));
        hotspots.truncate(HOTSPOT_TOP_N);

        let scores: Vec<f64> = hotspots
            .iter()
            .filter(|h| h.hotspot_score > 0)
            .map(|h| h.hotspot_score as f64)
            .collect();
        let mut sorted_scores = scores.clone();
        sorted_scores.sort_by(|a, b| a.partial_cmp(b).unwrap());

        let summary = HotspotSummary {
            mean_hotspot_score: round2(mean(&scores)),
            median_hotspot_score: median(&sorted_scores),
            p90_hotspot_score: round2(percentile(&sorted_scores, 90.0)),
        };

        (Some(hotspots), Some(summary))
    } else {
        (Some(Vec::new()), Some(HotspotSummary {
            mean_hotspot_score: 0.0,
            median_hotspot_score: 0.0,
            p90_hotspot_score: 0.0,
        }))
    };

    // Top complex files.
    let mut by_complexity: Vec<&FileMetrics> = files.iter()
        .filter(|f| f.functions > 0)
        .collect();
    by_complexity.sort_by(|a, b| {
        b.max_cognitive_complexity
            .cmp(&a.max_cognitive_complexity)
            .then_with(|| a.file.cmp(&b.file))
    });
    let top_complex_files: Vec<TopComplexFile> = by_complexity
        .iter()
        .take(LEADERBOARD_TOP_N)
        .map(|f| TopComplexFile {
            file: f.file.clone(),
            max_cognitive_complexity: f.max_cognitive_complexity,
            avg_cognitive_complexity: round2(f.avg_cognitive_complexity),
            loc: f.loc,
            functions: f.functions,
            any_count: f.any_count,
        })
        .collect();

    // ── Code health metrics ────────────────────────────────────────
    let mut locs: Vec<f64> = files.iter().map(|f| f.loc as f64).collect();
    locs.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let loc_median = round2(median(&locs));
    let loc_p90 = round2(percentile(&locs, 90.0));

    // Orphans: files with empty imported_by, excluding barrel files.
    let orphans: Vec<&FileMetrics> = files
        .iter()
        .filter(|f| {
            f.imported_by.is_empty() && {
                let name = Path::new(&f.file)
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("");
                !matches!(name, "index.ts" | "index.tsx")
            }
        })
        .collect();
    let orphan_count = orphans.len();
    let mut top_orphans: Vec<OrphanEntry> = orphans
        .iter()
        .map(|f| OrphanEntry {
            file: f.file.clone(),
            loc: f.loc,
            max_cognitive_complexity: f.max_cognitive_complexity,
        })
        .collect();
    top_orphans.sort_by(|a, b| b.loc.cmp(&a.loc));
    top_orphans.truncate(20);

    // Coupling: fan-in × fan-out scatter.
    let mut top_coupled: Vec<CouplingEntry> = files
        .iter()
        .map(|f| CouplingEntry {
            file: f.file.clone(),
            fan_in: f.imported_by.len(),
            fan_out: f.imports.len(),
            loc: f.loc,
        })
        .collect();
    top_coupled.sort_by(|a, b| (b.fan_in + b.fan_out).cmp(&(a.fan_in + a.fan_out)));
    top_coupled.truncate(50);

    // Type safety.
    let total_unsafe_ops: usize = files
        .iter()
        .map(|f| f.ts_ignore_count + f.ts_expect_error_count + f.type_cast_count + f.non_null_assertion_count)
        .sum();
    let unsafe_type_ops_per_kloc = if total_loc > 0 {
        round2((total_unsafe_ops as f64 / total_loc as f64) * 1000.0)
    } else {
        0.0
    };

    // Comment density.
    let total_comment_lines: usize = files.iter().map(|f| f.comment_lines).sum();
    let code_lines = total_loc.saturating_sub(total_blank_lines).saturating_sub(total_comment_lines);
    let comment_density = if code_lines > 0 {
        round4(total_comment_lines as f64 / code_lines as f64)
    } else {
        0.0
    };

    // Function size stats.
    let mut all_fn_locs: Vec<f64> = files
        .iter()
        .flat_map(|f| f.function_locs.iter().map(|&l| l as f64))
        .collect();
    all_fn_locs.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let fn_loc_avg = round2(mean(&all_fn_locs));
    let fn_loc_median = round2(median(&all_fn_locs));
    let fn_loc_p90 = round2(percentile(&all_fn_locs, 90.0));

    // Dependency surface: count distinct external (bare specifier) imports.
    let mut external_deps: HashSet<String> = HashSet::new();
    let mut external_dep_count: usize = 0;
    for file in files {
        for imp in &file.imports {
            if !imp.starts_with('.') && !imp.starts_with('/') {
                // Normalize to package name: @scope/pkg or first segment.
                let pkg = if imp.starts_with('@') {
                    imp.splitn(3, '/').take(2).collect::<Vec<_>>().join("/")
                } else {
                    imp.split('/').next().unwrap_or(imp).to_string()
                };
                external_deps.insert(pkg);
                external_dep_count += 1;
            }
        }
    }
    let distinct_external_deps = external_deps.len();

    // ── Export / API surface ──────────────────────────────────────
    let total_exports: usize = files.iter().map(|f| f.export_count).sum();
    let exports_per_file = if file_count > 0 {
        round2(total_exports as f64 / file_count as f64)
    } else {
        0.0
    };

    // ── Circular dependencies ──────────────────────────────────────
    let cycle_count = snap.cycles.len();
    let files_in_cycles = files.iter().filter(|f| f.in_cycle).count();
    let mut top_cycles: Vec<CycleGroup> = snap.cycles.clone();
    top_cycles.sort_by(|a, b| b.files.len().cmp(&a.files.len()));
    top_cycles.truncate(10);

    // ── Test metrics ──────────────────────────────────────────────
    let (test_file_count, test_loc, test_count, test_to_code_ratio,
         test_coverage_breadth, assertion_density, avg_test_size, mock_density) =
        if let Some(tfs) = &snap.test_files {
            let tf_count = tfs.len();
            let t_loc: usize = tfs.iter().map(|t| t.loc).sum();
            let t_count: usize = tfs.iter().map(|t| t.test_count).sum();
            let t_expect: usize = tfs.iter().map(|t| t.expect_count).sum();
            let t_assert: usize = tfs.iter().map(|t| t.assert_count).sum();
            let t_mock: usize = tfs.iter().map(|t| t.mock_count).sum();

            let ratio = if total_loc > 0 {
                round2(t_loc as f64 / total_loc as f64)
            } else {
                0.0
            };

            let source_paths: Vec<String> = files.iter().map(|f| f.file.clone()).collect();
            let breadth = round2(crate::test_metrics::compute_coverage_breadth(&source_paths, tfs));

            let a_density = if t_count > 0 {
                round2((t_expect + t_assert) as f64 / t_count as f64)
            } else {
                0.0
            };
            let avg_size = if t_count > 0 {
                round2(t_loc as f64 / t_count as f64)
            } else {
                0.0
            };
            let m_density = if tf_count > 0 {
                round2(t_mock as f64 / tf_count as f64)
            } else {
                0.0
            };

            (
                Some(tf_count), Some(t_loc), Some(t_count), Some(ratio),
                Some(breadth), Some(a_density), Some(avg_size), Some(m_density),
            )
        } else {
            (None, None, None, None, None, None, None, None)
        };

    // ── Derived statistical metrics ──────────────────────────────
    let complexity_gini = round4(gini_coefficient(&complexities));
    let loc_gini = round4(gini_coefficient(&locs));

    let churn_concentration = churn_interval.map(|ci| {
        let mut commit_counts: Vec<f64> = ci
            .files
            .iter()
            .map(|f| f.commits as f64)
            .collect();
        commit_counts.sort_by(|a, b| b.partial_cmp(a).unwrap()); // descending
        round4(pareto_ratio(&commit_counts, 0.8))
    });

    let (single_author_files, single_author_ratio) = if let Some(ci) = churn_interval {
        if ci.files.is_empty() {
            (Some(0), Some(0.0))
        } else {
            let count = ci.files.iter().filter(|f| f.distinct_authors == 1).count();
            let ratio = round4(count as f64 / ci.files.len() as f64);
            (Some(count), Some(ratio))
        }
    } else {
        (None, None)
    };

    let test_complexity_ratio = test_loc.and_then(|tl| {
        let total_complexity: f64 = complexities.iter().sum();
        if total_complexity > 0.0 {
            Some(round2(tl as f64 / total_complexity))
        } else {
            None
        }
    });

    let (max_import_depth, avg_import_depth) = compute_import_depths(files);
    let avg_import_depth = round2(avg_import_depth);

    // Rework metrics.
    let (rework_lines_2w, rework_lines_4w, rework_lines_8w,
         rework_ratio_2w, rework_ratio_4w, rework_ratio_8w) =
        if let Some(ri) = rework_interval {
            let total_2w: usize = ri.files.iter().map(|f| f.rework_lines_2w).sum();
            let total_4w: usize = ri.files.iter().map(|f| f.rework_lines_4w).sum();
            let total_8w: usize = ri.files.iter().map(|f| f.rework_lines_8w).sum();
            let total_changed: usize = ri.files.iter().map(|f| f.total_lines_changed).sum();
            let ratio = |n: usize| -> f64 {
                if total_changed > 0 { round4(n as f64 / total_changed as f64) } else { 0.0 }
            };
            (
                Some(total_2w), Some(total_4w), Some(total_8w),
                Some(ratio(total_2w)), Some(ratio(total_4w)), Some(ratio(total_8w)),
            )
        } else {
            (None, None, None, None, None, None)
        };

    MonthAggregate {
        month: snap.month.clone(),
        commit: snap.commit.clone(),
        file_count,
        total_loc,
        total_blank_lines,
        total_functions,
        total_any_count,
        any_per_kloc,
        complexity_median,
        complexity_p90,
        complexity_p99,
        complexity_mean,
        complexity_skewness,
        avg_imports_per_file,
        avg_imported_by_per_file,
        new_files,
        removed_files,
        surviving_files,
        churn_ratio,
        total_commits,
        files_changed,
        total_lines_added,
        total_lines_removed,
        change_volume,
        top_hotspots,
        hotspot_summary,
        loc_median,
        loc_p90,
        orphan_count,
        top_orphans,
        top_coupled,
        unsafe_type_ops_per_kloc,
        comment_density,
        total_comment_lines,
        fn_loc_avg,
        fn_loc_median,
        fn_loc_p90,
        distinct_external_deps,
        external_dep_count,
        total_exports,
        exports_per_file,
        cycle_count,
        files_in_cycles,
        top_cycles,
        // Code age: computed in post-pass by compute_code_age().
        stale_files: Vec::new(),
        stale_complex_count: 0,
        median_file_age_months: 0.0,
        p90_file_age_months: 0.0,
        top_complex_files,
        leaderboard_newcomers: Vec::new(),
        leaderboard_departures: Vec::new(),
        rolling_avg: HashMap::new(),
        ci: HashMap::new(),
        complexity_gini,
        loc_gini,
        churn_concentration,
        single_author_files,
        single_author_ratio,
        test_complexity_ratio,
        max_import_depth,
        avg_import_depth,
        test_file_count,
        test_loc,
        test_count,
        test_to_code_ratio,
        test_coverage_breadth,
        assertion_density,
        avg_test_size,
        mock_density,
        rework_lines_2w,
        rework_lines_4w,
        rework_lines_8w,
        rework_ratio_2w,
        rework_ratio_4w,
        rework_ratio_8w,
    }
}

// ── Code age ────────────────────────────────────────────────────────

const STALE_THRESHOLD_MONTHS: usize = 6;
const STALE_TOP_N: usize = 20;

/// Compute per-file code age for each month using cumulative churn data.
// r[impl aggregate.code-age]
fn compute_code_age(
    months: &mut [MonthAggregate],
    snapshots: &[Snapshot],
    churn: Option<&ChurnReport>,
) {
    let churn = match churn {
        Some(c) => c,
        None => return, // No churn data — leave defaults.
    };

    let snap_map: HashMap<&str, &Snapshot> = snapshots
        .iter()
        .filter(|s| s.error.is_none())
        .map(|s| (s.month.as_str(), s))
        .collect();

    // Build cumulative last-touched: for each month, track the most recent
    // month each file was touched (had commits).
    let mut last_touched: HashMap<String, String> = HashMap::new();

    // Process churn intervals in month order.
    let mut sorted_intervals: Vec<&ChurnInterval> = churn.intervals.iter().collect();
    sorted_intervals.sort_by(|a, b| a.month.cmp(&b.month));

    // Pre-populate last_touched from churn intervals that predate our first month.
    let first_month = match months.first() {
        Some(m) => m.month.clone(),
        None => return,
    };

    for interval in &sorted_intervals {
        // Update last_touched for all intervals (including ones before our snapshots).
        for fc in &interval.files {
            if fc.commits > 0 {
                last_touched.insert(fc.file.clone(), interval.month.clone());
            }
        }

        if interval.month.as_str() < first_month.as_str() {
            continue;
        }

        let month_agg = match months.iter_mut().find(|m| m.month == interval.month) {
            Some(m) => m,
            None => continue,
        };
        let snap = match snap_map.get(interval.month.as_str()) {
            Some(s) => s,
            None => continue,
        };

        // For each file in the snapshot, compute months since last touched.
        let mut ages: Vec<f64> = Vec::with_capacity(snap.files.len());
        let mut stale_entries: Vec<StaleFileEntry> = Vec::new();
        let complexity_median = month_agg.complexity_median;

        for file in &snap.files {
            let age = if let Some(touched_month) = last_touched.get(&file.file) {
                let dist = month_distance(&interval.month, touched_month);
                dist.unsigned_abs() as usize
            } else {
                // Never seen in churn — use full history length as worst case.
                let dist = month_distance(&interval.month, &sorted_intervals[0].month);
                dist.unsigned_abs() as usize
            };
            ages.push(age as f64);

            let risk = age as f64 * file.max_cognitive_complexity as f64;
            stale_entries.push(StaleFileEntry {
                file: file.file.clone(),
                months_since_touched: age,
                max_cognitive_complexity: file.max_cognitive_complexity,
                loc: file.loc,
                risk_score: round2(risk),
            });
        }

        ages.sort_by(|a, b| a.partial_cmp(b).unwrap());
        month_agg.median_file_age_months = round2(median(&ages));
        month_agg.p90_file_age_months = round2(percentile(&ages, 90.0));

        month_agg.stale_complex_count = stale_entries
            .iter()
            .filter(|e| {
                e.months_since_touched >= STALE_THRESHOLD_MONTHS
                    && e.max_cognitive_complexity as f64 > complexity_median
            })
            .count();

        stale_entries.sort_by(|a, b| b.risk_score.partial_cmp(&a.risk_score).unwrap());
        stale_entries.truncate(STALE_TOP_N);
        month_agg.stale_files = stale_entries;
    }

    // Handle months with no churn interval but with snapshot data.
    // These already have default values (0), which is correct.
}

// ── Bootstrap CIs ───────────────────────────────────────────────────

// r[impl aggregate.bootstrap-cis]
fn compute_bootstrap_cis(months: &mut [MonthAggregate], snapshots: &[Snapshot]) {
    // Build a mapping from month string to snapshot (skip error stubs).
    let snap_map: HashMap<&str, &Snapshot> = snapshots
        .iter()
        .filter(|s| s.error.is_none())
        .map(|s| (s.month.as_str(), s))
        .collect();

    let pb = ProgressBar::new(months.len() as u64)
        .with_style(
            ProgressStyle::with_template(
                "{bar:40.cyan/dim} {pos}/{len} months  bootstrap CIs  [{elapsed_precise}]",
            )
            .unwrap()
            .progress_chars("━╸─"),
        );

    for month in months.iter_mut() {
        pb.inc(1);
        let snap = match snap_map.get(month.month.as_str()) {
            Some(s) => s,
            None => continue,
        };

        let complexities: Vec<f64> = snap
            .files
            .iter()
            .filter(|f| f.functions > 0)
            .map(|f| f.max_cognitive_complexity as f64)
            .collect();

        let imports: Vec<f64> = snap.files.iter().map(|f| f.imports.len() as f64).collect();

        for &metric in CI_METRICS {
            let ci = match metric {
                "complexity_median" => bootstrap_ci(&complexities, stats::median, BOOTSTRAP_RESAMPLES),
                "complexity_p90" => {
                    bootstrap_ci(&complexities, |s| percentile(s, 90.0), BOOTSTRAP_RESAMPLES)
                }
                "complexity_mean" => bootstrap_ci(&complexities, stats::mean, BOOTSTRAP_RESAMPLES),
                "any_per_kloc" => {
                    // For any_per_kloc, bootstrap over per-file any/loc ratios.
                    let values: Vec<f64> = snap
                        .files
                        .iter()
                        .filter(|f| f.loc > 0)
                        .map(|f| (f.any_count as f64 / f.loc as f64) * 1000.0)
                        .collect();
                    bootstrap_ci(&values, stats::mean, BOOTSTRAP_RESAMPLES)
                }
                "avg_imports_per_file" => {
                    bootstrap_ci(&imports, stats::mean, BOOTSTRAP_RESAMPLES)
                }
                _ => None,
            };
            month.ci.insert(metric.to_string(), ci);
        }
    }
    pb.finish_and_clear();
}

// ── Rolling averages ────────────────────────────────────────────────

// r[impl aggregate.rolling-averages]
fn compute_rolling_averages(months: &mut [MonthAggregate]) {
    for &metric in TREND_METRICS {
        let values: Vec<Option<f64>> = months
            .iter()
            .map(|m| Some(extract_metric(m, metric)))
            .collect();
        let rolled = rolling_average(&values, ROLLING_WINDOW);
        for (i, val) in rolled.into_iter().enumerate() {
            months[i].rolling_avg.insert(metric.to_string(), val);
        }
    }
}

// ── Distributions ───────────────────────────────────────────────────

// r[impl aggregate.distributions]
fn compute_distributions(
    months: &[MonthAggregate],
    snapshots: &[Snapshot],
) -> HashMap<String, Vec<stats::HistogramBin>> {
    let selected = select_distribution_months(months);
    let snap_map: HashMap<&str, &Snapshot> = snapshots
        .iter()
        .filter(|s| s.error.is_none())
        .map(|s| (s.month.as_str(), s))
        .collect();

    // Global max complexity for bin range.
    let global_max: f64 = snapshots
        .iter()
        .flat_map(|s| s.files.iter())
        .filter(|f| f.functions > 0)
        .map(|f| f.max_cognitive_complexity as f64)
        .fold(0.0_f64, f64::max);

    // Global max LOC for file-size bin range.
    let global_max_loc: f64 = snapshots
        .iter()
        .flat_map(|s| s.files.iter())
        .map(|f| f.loc as f64)
        .fold(0.0_f64, f64::max);

    let mut distributions = HashMap::new();
    for month_str in &selected {
        if let Some(snap) = snap_map.get(month_str.as_str()) {
            let complexities: Vec<f64> = snap
                .files
                .iter()
                .filter(|f| f.functions > 0)
                .map(|f| f.max_cognitive_complexity as f64)
                .collect();
            let histogram = build_histogram(&complexities, HISTOGRAM_BIN_WIDTH, global_max);
            distributions.insert(month_str.clone(), histogram);

            // File-size distributions (bin width 50 LOC).
            let locs: Vec<f64> = snap.files.iter().map(|f| f.loc as f64).collect();
            let loc_histogram = build_histogram(&locs, FILE_SIZE_BIN_WIDTH, global_max_loc);
            distributions.insert(format!("file_size_{month_str}"), loc_histogram);
        }
    }
    distributions
}

/// Select distribution months: first, last, plus yearly intervals.
fn select_distribution_months(months: &[MonthAggregate]) -> Vec<String> {
    if months.is_empty() {
        return Vec::new();
    }
    let first = &months[0].month;
    let last = &months[months.len() - 1].month;

    let mut targets = vec![first.clone()];

    // Add yearly intervals.
    if let (Some(first_year), Some(last_year)) = (
        first.get(..4).and_then(|s| s.parse::<i32>().ok()),
        last.get(..4).and_then(|s| s.parse::<i32>().ok()),
    ) {
        let first_month_num: u32 = first.get(5..7).and_then(|s| s.parse().ok()).unwrap_or(1);
        let mut year = first_year + 1;
        while year <= last_year + 1 {
            let target = format!("{:04}-{:02}", year, first_month_num);
            if target.as_str() >= last.as_str() {
                break;
            }
            // Find closest existing month.
            let closest = months
                .iter()
                .min_by_key(|m| {
                    let diff = month_distance(&m.month, &target);
                    diff.unsigned_abs()
                })
                .map(|m| m.month.clone());
            if let Some(c) = closest.filter(|c| !targets.contains(c)) {
                targets.push(c);
            }
            year += 1;
        }
    }

    if !targets.contains(last) {
        targets.push(last.clone());
    }
    targets
}

/// Approximate distance in months between two YYYY-MM strings.
fn month_distance(a: &str, b: &str) -> i32 {
    let parse = |s: &str| -> (i32, i32) {
        let y: i32 = s.get(..4).and_then(|v| v.parse().ok()).unwrap_or(0);
        let m: i32 = s.get(5..7).and_then(|v| v.parse().ok()).unwrap_or(0);
        (y, m)
    };
    let (ya, ma) = parse(a);
    let (yb, mb) = parse(b);
    (ya * 12 + ma) - (yb * 12 + mb)
}

// ── Leaderboard changes ─────────────────────────────────────────────

// r[impl aggregate.leaderboard]
fn compute_leaderboard_changes(months: &mut [MonthAggregate], snapshots: &[Snapshot]) {
    let snap_map: HashMap<&str, &Snapshot> = snapshots
        .iter()
        .filter(|s| s.error.is_none())
        .map(|s| (s.month.as_str(), s))
        .collect();

    for i in 0..months.len() {
        let current_top: Vec<(String, u32, usize)> = months[i]
            .top_complex_files
            .iter()
            .enumerate()
            .map(|(rank, f)| (f.file.clone(), f.max_cognitive_complexity, rank + 1))
            .collect();
        let current_files: HashSet<&str> = current_top.iter().map(|(f, _, _)| f.as_str()).collect();

        if i == 0 {
            // First month: all are newcomers.
            months[i].leaderboard_newcomers = current_top
                .iter()
                .map(|(file, complexity, rank)| LeaderboardNewcomer {
                    file: file.clone(),
                    complexity: *complexity,
                    rank: *rank,
                })
                .collect();
            continue;
        }

        let prev_top: HashSet<String> = months[i - 1]
            .top_complex_files
            .iter()
            .map(|f| f.file.clone())
            .collect();

        // Newcomers: in current top 10, not in previous top 10.
        months[i].leaderboard_newcomers = current_top
            .iter()
            .filter(|(file, _, _)| !prev_top.contains(file.as_str()))
            .map(|(file, complexity, rank)| LeaderboardNewcomer {
                file: file.clone(),
                complexity: *complexity,
                rank: *rank,
            })
            .collect();

        // Departures: in previous top 10, not in current top 10.
        let current_snap = snap_map.get(months[i].month.as_str());
        let current_file_map: HashMap<&str, &FileMetrics> = current_snap
            .map(|s| s.files.iter().map(|f| (f.file.as_str(), f)).collect())
            .unwrap_or_default();

        months[i].leaderboard_departures = months[i - 1]
            .top_complex_files
            .iter()
            .filter(|f| !current_files.contains(f.file.as_str()))
            .map(|f| {
                let reason = if let Some(current_file) = current_file_map.get(f.file.as_str()) {
                    if current_file.max_cognitive_complexity < f.max_cognitive_complexity {
                        "refactored"
                    } else {
                        "displaced"
                    }
                } else {
                    "deleted"
                };
                LeaderboardDeparture {
                    file: f.file.clone(),
                    complexity: f.max_cognitive_complexity,
                    reason: reason.to_string(),
                }
            })
            .collect();
    }
}

// ── Full leaderboard ────────────────────────────────────────────────

// r[impl aggregate.leaderboard]
fn compute_leaderboard(months: &[MonthAggregate]) -> Vec<LeaderboardEntry> {
    // Track all files that ever appeared in top 10.
    let mut file_data: HashMap<String, LeaderboardEntry> = HashMap::new();

    for month in months {
        for (rank_idx, tcf) in month.top_complex_files.iter().enumerate() {
            let rank = rank_idx + 1;
            let entry = file_data.entry(tcf.file.clone()).or_insert_with(|| {
                LeaderboardEntry {
                    file: tcf.file.clone(),
                    first_appeared: month.month.clone(),
                    last_appeared: month.month.clone(),
                    months_in_top_10: 0,
                    peak_rank: rank,
                    current_rank: None,
                    current_complexity: None,
                    history: Vec::new(),
                }
            });
            entry.last_appeared = month.month.clone();
            entry.months_in_top_10 += 1;
            if rank < entry.peak_rank {
                entry.peak_rank = rank;
            }
            entry.history.push(LeaderboardHistoryEntry {
                month: month.month.clone(),
                rank,
                complexity: tcf.max_cognitive_complexity,
            });
        }
    }

    // Set current_rank and current_complexity from the last month.
    if let Some(last_month) = months.last() {
        for (rank_idx, tcf) in last_month.top_complex_files.iter().enumerate() {
            if let Some(entry) = file_data.get_mut(&tcf.file) {
                entry.current_rank = Some(rank_idx + 1);
                entry.current_complexity = Some(tcf.max_cognitive_complexity);
            }
        }
    }

    let mut entries: Vec<LeaderboardEntry> = file_data.into_values().collect();
    entries.sort_by(|a, b| b.months_in_top_10.cmp(&a.months_in_top_10).then_with(|| a.peak_rank.cmp(&b.peak_rank)));
    entries
}

// ── Persistent hotspots ─────────────────────────────────────────────

// r[impl aggregate.persistent-hotspots]
fn compute_persistent_hotspots(months: &[MonthAggregate]) -> Vec<PersistentHotspot> {
    let mut file_data: HashMap<String, (usize, usize, Vec<f64>, u64)> = HashMap::new();

    for month in months {
        if let Some(hotspots) = &month.top_hotspots {
            for h in hotspots {
                let entry = file_data
                    .entry(h.file.clone())
                    .or_insert((0, 0, Vec::new(), 0));
                entry.0 += 1; // months_in_top_20
                entry.1 += h.commits; // total_commits
                entry.2.push(h.hotspot_score as f64); // complexities for avg
                if h.hotspot_score > entry.3 {
                    entry.3 = h.hotspot_score; // peak
                }
            }
        }
    }

    let mut result: Vec<PersistentHotspot> = file_data
        .into_iter()
        .filter(|(_, (months_count, _, _, _))| *months_count >= PERSISTENT_HOTSPOT_MIN_MONTHS)
        .map(|(file, (months_in_top_20, total_commits, scores, peak))| {
            PersistentHotspot {
                file,
                months_in_top_20,
                total_commits,
                avg_complexity: round2(mean(&scores)),
                peak_hotspot_score: peak,
            }
        })
        .collect();
    result.sort_by(|a, b| {
        b.months_in_top_20
            .cmp(&a.months_in_top_20)
            .then_with(|| b.peak_hotspot_score.cmp(&a.peak_hotspot_score))
    });
    result
}

// ── Trends ──────────────────────────────────────────────────────────

// r[impl aggregate.trends]
fn compute_trends(months: &[MonthAggregate]) -> HashMap<String, TrendLine> {
    let xs: Vec<f64> = (0..months.len()).map(|i| i as f64).collect();
    let mut trends = HashMap::new();
    for &metric in TREND_METRICS {
        let ys: Vec<f64> = months.iter().map(|m| extract_metric(m, metric)).collect();
        if let Some(trend) = fit_trend(&xs, &ys) {
            trends.insert(metric.to_string(), trend);
        }
    }
    trends
}

/// Maximum changepoints to detect per metric.
const MAX_CHANGEPOINTS: usize = 3;

/// Metrics to run changepoint detection on.
///
/// We focus on the most interpretable metrics — complexity, size, coupling, and churn.
const CHANGEPOINT_METRICS: &[&str] = &[
    "complexity_median",
    "complexity_p90",
    "complexity_mean",
    "any_per_kloc",
    "avg_imports_per_file",
    "total_loc",
    "file_count",
    "loc_median",
    "loc_p90",
    "fn_loc_median",
    "fn_loc_p90",
    "unsafe_type_ops_per_kloc",
    "complexity_gini",
    "loc_gini",
    "avg_import_depth",
    "max_import_depth",
];

// r[impl aggregate.changepoints]
fn compute_changepoints(months: &[MonthAggregate]) -> HashMap<String, Vec<MetricChangepoint>> {
    let xs: Vec<f64> = (0..months.len()).map(|i| i as f64).collect();
    let mut result = HashMap::new();

    for &metric in CHANGEPOINT_METRICS {
        let ys: Vec<f64> = months.iter().map(|m| extract_metric(m, metric)).collect();
        let cps = detect_changepoints(&xs, &ys, MAX_CHANGEPOINTS);
        if !cps.is_empty() {
            let metric_cps: Vec<MetricChangepoint> = cps
                .into_iter()
                .filter_map(|cp| {
                    months.get(cp.index).map(|m| MetricChangepoint {
                        month: m.month.clone(),
                        index: cp.index,
                        slope_before: cp.slope_before,
                        slope_after: cp.slope_after,
                    })
                })
                .collect();
            if !metric_cps.is_empty() {
                result.insert(metric.to_string(), metric_cps);
            }
        }
    }
    result
}

// r[impl aggregate.segment-trends]
fn compute_segment_trends(
    months: &[MonthAggregate],
    events: &[EventAnnotation],
) -> HashMap<String, Vec<SegmentTrend>> {
    if events.is_empty() || months.is_empty() {
        return TREND_METRICS
            .iter()
            .map(|m| (m.to_string(), Vec::new()))
            .collect();
    }

    // Sort events by date.
    let mut sorted_events: Vec<&EventAnnotation> = events.iter().collect();
    sorted_events.sort_by(|a, b| a.date.cmp(&b.date));

    // Find month indices for each event.
    let event_indices: Vec<(usize, &str)> = sorted_events
        .iter()
        .filter_map(|ev| {
            let event_month = &ev.date[..7]; // YYYY-MM
            months
                .iter()
                .position(|m| m.month.as_str() >= event_month)
                .map(|idx| (idx, ev.label.as_str()))
        })
        .collect();

    // Build segment boundaries.
    let mut boundaries: Vec<(usize, usize, String)> = Vec::new();
    let n = months.len();

    if event_indices.is_empty() {
        return TREND_METRICS
            .iter()
            .map(|m| (m.to_string(), Vec::new()))
            .collect();
    }

    // Start → first event.
    boundaries.push((0, event_indices[0].0, format!("start → {}", event_indices[0].1)));

    // Between events.
    for i in 0..event_indices.len() - 1 {
        boundaries.push((
            event_indices[i].0,
            event_indices[i + 1].0,
            format!("{} → {}", event_indices[i].1, event_indices[i + 1].1),
        ));
    }

    // Last event → end.
    let last = &event_indices[event_indices.len() - 1];
    boundaries.push((last.0, n, format!("{} → end", last.1)));

    let mut result = HashMap::new();
    for &metric in TREND_METRICS {
        let ys: Vec<f64> = months.iter().map(|m| extract_metric(m, metric)).collect();
        let mut segments = Vec::new();
        for (start, end, label) in &boundaries {
            let seg_len = end - start;
            if seg_len < 3 {
                continue;
            }
            let seg_xs: Vec<f64> = (0..seg_len).map(|i| i as f64).collect();
            let seg_ys: Vec<f64> = ys[*start..*end].to_vec();
            if let Some(trend) = fit_trend(&seg_xs, &seg_ys) {
                segments.push(SegmentTrend {
                    segment: label.clone(),
                    from_month: months[*start].month.clone(),
                    to_month: months[end - 1].month.clone(),
                    slope: trend.slope,
                    ci_lower: trend.ci_lower,
                    ci_upper: trend.ci_upper,
                    r_squared: trend.r_squared,
                    n: seg_len,
                });
            }
        }
        result.insert(metric.to_string(), segments);
    }
    result
}

// ── Effect sizes ────────────────────────────────────────────────────

// r[impl aggregate.effect-sizes]
fn compute_effect_sizes(
    snapshots: &[Snapshot],
    events: &[EventAnnotation],
    months: &[MonthAggregate],
) -> EffectSizes {
    let valid_snaps: Vec<&Snapshot> = snapshots.iter().filter(|s| s.error.is_none()).collect();

    // First vs last.
    let first_vs_last = if valid_snaps.len() >= 2 {
        let first = valid_snaps[0];
        let last = valid_snaps[valid_snaps.len() - 1];
        let a: Vec<f64> = first
            .files
            .iter()
            .filter(|f| f.functions > 0)
            .map(|f| f.max_cognitive_complexity as f64)
            .collect();
        let b: Vec<f64> = last
            .files
            .iter()
            .filter(|f| f.functions > 0)
            .map(|f| f.max_cognitive_complexity as f64)
            .collect();
        EffectSizeEntry {
            label: format!("{} vs {}", first.month, last.month),
            cohens_d: round4(cohens_d(&a, &b)),
            n_before: a.len(),
            n_after: b.len(),
        }
    } else {
        EffectSizeEntry {
            label: String::new(),
            cohens_d: 0.0,
            n_before: 0,
            n_after: 0,
        }
    };

    // Per-event effect sizes.
    let snap_month_map: HashMap<&str, &Snapshot> = valid_snaps
        .iter()
        .map(|s| (s.month.as_str(), *s))
        .collect();

    let mut per_event = Vec::new();
    for ev in events {
        let event_month = &ev.date[..7];
        let event_idx = months
            .iter()
            .position(|m| m.month.as_str() >= event_month);
        let event_idx = match event_idx {
            Some(idx) => idx,
            None => continue,
        };

        // 6 months before: event_idx-6 to event_idx-1.
        let before_start = event_idx.saturating_sub(EFFECT_SIZE_WINDOW);
        let before_end = event_idx;
        // 6 months after: event_idx to event_idx+5.
        let after_start = event_idx;
        let after_end = (event_idx + EFFECT_SIZE_WINDOW).min(months.len());

        let mut before_vals = Vec::new();
        for m in &months[before_start..before_end] {
            if let Some(snap) = snap_month_map.get(m.month.as_str()) {
                for f in &snap.files {
                    if f.functions > 0 {
                        before_vals.push(f.max_cognitive_complexity as f64);
                    }
                }
            }
        }

        let mut after_vals = Vec::new();
        for m in &months[after_start..after_end] {
            if let Some(snap) = snap_month_map.get(m.month.as_str()) {
                for f in &snap.files {
                    if f.functions > 0 {
                        after_vals.push(f.max_cognitive_complexity as f64);
                    }
                }
            }
        }

        per_event.push(EffectSizeEntry {
            label: ev.label.clone(),
            cohens_d: round4(cohens_d(&before_vals, &after_vals)),
            n_before: before_vals.len(),
            n_after: after_vals.len(),
        });
    }

    EffectSizes {
        first_vs_last,
        per_event,
    }
}

// ── Groups ──────────────────────────────────────────────────────────

fn file_group(path: &str, depth: usize) -> String {
    let parts: Vec<&str> = path.split('/').collect();
    if parts.len() <= depth {
        path.to_string()
    } else {
        parts[..depth].join("/")
    }
}

// r[impl aggregate.groups]
fn compute_groups(
    snapshots: &[Snapshot],
    _months: &[MonthAggregate],
    group_depth: usize,
) -> Vec<GroupData> {
    let valid_snaps: Vec<&Snapshot> = snapshots.iter().filter(|s| s.error.is_none()).collect();

    // Collect all groups and their per-month data.
    let mut group_months: HashMap<String, Vec<GroupMonthAggregate>> = HashMap::new();
    let mut group_max_file_count: HashMap<String, usize> = HashMap::new();

    for snap in &valid_snaps {
        // Group files in this snapshot.
        let mut grouped: HashMap<String, Vec<&FileMetrics>> = HashMap::new();
        for f in &snap.files {
            let group = file_group(&f.file, group_depth);
            grouped.entry(group).or_default().push(f);
        }

        for (group, files) in &grouped {
            let fc = files.len();
            let total_loc: usize = files.iter().map(|f| f.loc).sum();
            let total_any: usize = files.iter().map(|f| f.any_count).sum();
            let total_imports: usize = files.iter().map(|f| f.imports.len()).sum();

            let mut complexities: Vec<f64> = files
                .iter()
                .filter(|f| f.functions > 0)
                .map(|f| f.max_cognitive_complexity as f64)
                .collect();
            complexities.sort_by(|a, b| a.partial_cmp(b).unwrap());

            let gma = GroupMonthAggregate {
                month: snap.month.clone(),
                file_count: fc,
                total_loc,
                complexity_median: round2(median(&complexities)),
                complexity_p90: round2(percentile(&complexities, 90.0)),
                complexity_mean: round2(mean(&complexities)),
                complexity_skewness: round2(stats::pearson_skewness(&complexities, &complexities)),
                any_per_kloc: if total_loc > 0 {
                    round2((total_any as f64 / total_loc as f64) * 1000.0)
                } else {
                    0.0
                },
                avg_imports_per_file: if fc > 0 {
                    round2(total_imports as f64 / fc as f64)
                } else {
                    0.0
                },
            };

            group_months.entry(group.clone()).or_default().push(gma);
            let max_fc = group_max_file_count.entry(group.clone()).or_insert(0);
            if fc > *max_fc {
                *max_fc = fc;
            }
        }

        // Ensure all known groups have an entry for this month (even if 0 files).
        for group in group_months.keys().cloned().collect::<Vec<_>>() {
            let entries = group_months.get(&group).unwrap();
            if entries.last().map(|e| e.month.as_str()) != Some(snap.month.as_str()) {
                // This group had no files in this snapshot — add zero entry.
                group_months.get_mut(&group).unwrap().push(GroupMonthAggregate {
                    month: snap.month.clone(),
                    file_count: 0,
                    total_loc: 0,
                    complexity_median: 0.0,
                    complexity_p90: 0.0,
                    complexity_mean: 0.0,
                    complexity_skewness: 0.0,
                    any_per_kloc: 0.0,
                    avg_imports_per_file: 0.0,
                });
            }
        }
    }

    // Build GroupData with trends.
    let mut groups: Vec<GroupData> = group_months
        .into_iter()
        .map(|(group, gm)| {
            let mut trends = HashMap::new();
            let xs: Vec<f64> = (0..gm.len()).map(|i| i as f64).collect();
            for &metric in GROUP_TREND_METRICS {
                let ys: Vec<f64> = gm
                    .iter()
                    .map(|m| extract_group_metric(m, metric))
                    .collect();
                if let Some(trend) = fit_trend(&xs, &ys) {
                    trends.insert(metric.to_string(), trend);
                }
            }
            let fc = group_max_file_count.get(&group).copied().unwrap_or(0);
            GroupData {
                group,
                file_count: fc,
                months: gm,
                trends,
            }
        })
        .collect();

    groups.sort_by(|a, b| b.file_count.cmp(&a.file_count));
    groups
}

// ── Simpson's paradox detection ─────────────────────────────────────

fn trend_direction(trends: &HashMap<String, TrendLine>, metric: &str) -> &'static str {
    match trends.get(metric) {
        Some(t) => {
            if t.ci_lower > 0.0 {
                "increasing"
            } else if t.ci_upper < 0.0 {
                "decreasing"
            } else {
                "flat"
            }
        }
        None => "flat",
    }
}

// r[impl aggregate.simpsons-paradox]
fn detect_simpsons_paradox(
    overall_trends: &HashMap<String, TrendLine>,
    groups: &[GroupData],
) -> Vec<SimpsonsParadoxWarning> {
    let mut warnings = Vec::new();
    for &metric in SIMPSONS_METRICS {
        let overall = trend_direction(overall_trends, metric);
        if overall == "flat" {
            continue;
        }

        let mut group_dirs: HashMap<String, String> = HashMap::new();
        let mut agreeing = 0_usize;
        let mut disagreeing = 0_usize;

        for g in groups {
            let dir = trend_direction(&g.trends, metric);
            group_dirs.insert(g.group.clone(), dir.to_string());
            if dir != "flat" {
                if dir == overall {
                    agreeing += 1;
                } else {
                    disagreeing += 1;
                }
            }
        }

        if disagreeing > agreeing && disagreeing > 0 {
            warnings.push(SimpsonsParadoxWarning {
                metric: metric.to_string(),
                overall_direction: overall.to_string(),
                group_directions: group_dirs,
            });
        }
    }
    warnings
}

// ── Helpers ─────────────────────────────────────────────────────────

fn extract_metric(m: &MonthAggregate, metric: &str) -> f64 {
    match metric {
        "complexity_median" => m.complexity_median,
        "complexity_p90" => m.complexity_p90,
        "complexity_p99" => m.complexity_p99,
        "complexity_mean" => m.complexity_mean,
        "complexity_skewness" => m.complexity_skewness,
        "any_per_kloc" => m.any_per_kloc,
        "avg_imports_per_file" => m.avg_imports_per_file,
        "avg_imported_by_per_file" => m.avg_imported_by_per_file,
        "total_loc" => m.total_loc as f64,
        "file_count" => m.file_count as f64,
        "test_to_code_ratio" => m.test_to_code_ratio.unwrap_or(0.0),
        "test_coverage_breadth" => m.test_coverage_breadth.unwrap_or(0.0),
        "assertion_density" => m.assertion_density.unwrap_or(0.0),
        "mock_density" => m.mock_density.unwrap_or(0.0),
        "loc_median" => m.loc_median,
        "loc_p90" => m.loc_p90,
        "orphan_count" => m.orphan_count as f64,
        "unsafe_type_ops_per_kloc" => m.unsafe_type_ops_per_kloc,
        "comment_density" => m.comment_density,
        "fn_loc_median" => m.fn_loc_median,
        "fn_loc_p90" => m.fn_loc_p90,
        "fn_loc_avg" => m.fn_loc_avg,
        "distinct_external_deps" => m.distinct_external_deps as f64,
        "stale_complex_count" => m.stale_complex_count as f64,
        "median_file_age_months" => m.median_file_age_months,
        "total_exports" => m.total_exports as f64,
        "exports_per_file" => m.exports_per_file,
        "cycle_count" => m.cycle_count as f64,
        "files_in_cycles" => m.files_in_cycles as f64,
        "complexity_gini" => m.complexity_gini,
        "loc_gini" => m.loc_gini,
        "churn_concentration" => m.churn_concentration.unwrap_or(0.0),
        "single_author_ratio" => m.single_author_ratio.unwrap_or(0.0),
        "test_complexity_ratio" => m.test_complexity_ratio.unwrap_or(0.0),
        "max_import_depth" => m.max_import_depth as f64,
        "avg_import_depth" => m.avg_import_depth,
        "rework_ratio_2w" => m.rework_ratio_2w.unwrap_or(0.0),
        "rework_ratio_4w" => m.rework_ratio_4w.unwrap_or(0.0),
        "rework_ratio_8w" => m.rework_ratio_8w.unwrap_or(0.0),
        _ => 0.0,
    }
}

fn extract_group_metric(m: &GroupMonthAggregate, metric: &str) -> f64 {
    match metric {
        "complexity_median" => m.complexity_median,
        "complexity_p90" => m.complexity_p90,
        "complexity_mean" => m.complexity_mean,
        "any_per_kloc" => m.any_per_kloc,
        "avg_imports_per_file" => m.avg_imports_per_file,
        _ => 0.0,
    }
}

// ── Load helpers ────────────────────────────────────────────────────

/// Load snapshots from a directory of per-month JSON files.
pub fn load_snapshots(dir: &Path) -> Result<Vec<Snapshot>> {
    let mut entries: Vec<_> = std::fs::read_dir(dir)
        .with_context(|| format!("cannot read snapshot directory: {}", dir.display()))?
        .filter_map(|e| e.ok())
        .filter(|e| {
            e.path()
                .extension()
                .map(|ext| ext == "json")
                .unwrap_or(false)
        })
        .collect();
    entries.sort_by_key(|e| e.file_name());

    let mut snapshots = Vec::with_capacity(entries.len());
    for entry in entries {
        let path = entry.path();
        let content = std::fs::read_to_string(&path)
            .with_context(|| format!("cannot read {}", path.display()))?;
        let snap: Snapshot = serde_json::from_str(&content)
            .with_context(|| format!("cannot parse {}", path.display()))?;
        snapshots.push(snap);
    }
    snapshots.sort_by(|a, b| a.month.cmp(&b.month));
    Ok(snapshots)
}

/// Load churn report from a JSON file.
pub fn load_churn(path: &Path) -> Result<ChurnReport> {
    let content = std::fs::read_to_string(path)
        .with_context(|| format!("cannot read {}", path.display()))?;
    let report: ChurnReport = serde_json::from_str(&content)
        .with_context(|| format!("cannot parse {}", path.display()))?;
    Ok(report)
}

/// Load events from a JSON file.
pub fn load_events(path: &Path) -> Result<Vec<EventAnnotation>> {
    let content = std::fs::read_to_string(path)
        .with_context(|| format!("cannot read {}", path.display()))?;
    let events: Vec<EventAnnotation> = serde_json::from_str(&content)
        .with_context(|| format!("cannot parse {}", path.display()))?;
    Ok(events)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_snapshot(month: &str, files: Vec<FileMetrics>) -> Snapshot {
        Snapshot {
            generated_at: String::new(),
            project_root: String::new(),
            file_count: files.len(),
            files,
            commit: format!("abc{month}"),
            month: month.to_string(),
            error: None,
            test_files: None,
            cycles: Vec::new(),
        }
    }

    fn make_file(name: &str, loc: usize, complexity: u32, any_count: usize) -> FileMetrics {
        FileMetrics {
            file: name.to_string(),
            loc,
            blank_lines: 0,
            functions: if complexity > 0 { 1 } else { 0 },
            max_cognitive_complexity: complexity,
            avg_cognitive_complexity: complexity as f64,
            any_count,
            imports: vec!["./other".to_string()],
            imported_by: Vec::new(),
            comment_lines: 0,
            ts_ignore_count: 0,
            ts_expect_error_count: 0,
            type_cast_count: 0,
            non_null_assertion_count: 0,
            function_locs: if complexity > 0 { vec![10] } else { vec![] },
            export_count: 0,
            in_cycle: false,
        }
    }

    #[test]
    fn aggregate_basic_two_months() {
        let snaps = vec![
            make_snapshot("2024-01", vec![
                make_file("src/a.ts", 100, 5, 2),
                make_file("src/b.ts", 200, 10, 0),
            ]),
            make_snapshot("2024-02", vec![
                make_file("src/a.ts", 110, 6, 1),
                make_file("src/b.ts", 210, 12, 0),
                make_file("src/c.ts", 50, 3, 0),
            ]),
        ];
        let result = aggregate_all(&snaps, None, None, &[], 1).unwrap();
        assert_eq!(result.months.len(), 2);

        // First month.
        let m0 = &result.months[0];
        assert_eq!(m0.month, "2024-01");
        assert_eq!(m0.file_count, 2);
        assert_eq!(m0.total_loc, 300);
        assert!(m0.new_files.is_none()); // no previous month

        // Second month.
        let m1 = &result.months[1];
        assert_eq!(m1.month, "2024-02");
        assert_eq!(m1.file_count, 3);
        assert_eq!(m1.new_files, Some(1)); // src/c.ts is new
        assert_eq!(m1.removed_files, Some(0));
        assert_eq!(m1.surviving_files, Some(2));
    }

    #[test]
    fn aggregate_with_churn() {
        let snaps = vec![make_snapshot("2024-01", vec![
            make_file("src/a.ts", 100, 15, 0),
        ])];
        let churn = ChurnReport {
            generated_at: String::new(),
            repo: String::new(),
            branch: "main".to_string(),
            intervals: vec![ChurnInterval {
                month: "2024-01".to_string(),
                start_commit: None,
                end_commit: None,
                total_commits: 5,
                files: vec![FileChurn {
                    file: "src/a.ts".to_string(),
                    commits: 3,
                    lines_added: 50,
                    lines_removed: 10,
                    distinct_authors: 2,
                }],
            }],
        };
        let result = aggregate_all(&snaps, Some(&churn), None, &[], 1).unwrap();
        let m = &result.months[0];
        assert_eq!(m.total_commits, Some(5));
        assert!(m.top_hotspots.is_some());
        let hotspots = m.top_hotspots.as_ref().unwrap();
        assert_eq!(hotspots.len(), 1);
        assert_eq!(hotspots[0].hotspot_score, 45); // 3 commits * 15 complexity
    }

    #[test]
    fn aggregate_rolling_averages() {
        let snaps: Vec<Snapshot> = (1..=5)
            .map(|i| {
                make_snapshot(
                    &format!("2024-{:02}", i),
                    vec![make_file("src/a.ts", i * 100, i as u32 * 2, 0)],
                )
            })
            .collect();
        let result = aggregate_all(&snaps, None, None, &[], 1).unwrap();
        // Rolling avg for file_count should be 1.0 for all months (always 1 file).
        for m in &result.months {
            assert_eq!(m.rolling_avg.get("file_count"), Some(&Some(1.0)));
        }
    }

    #[test]
    fn aggregate_trends_computed() {
        let snaps: Vec<Snapshot> = (1..=10)
            .map(|i| {
                make_snapshot(
                    &format!("2024-{:02}", i),
                    vec![make_file("src/a.ts", 100 + i * 10, 5 + i as u32, 0)],
                )
            })
            .collect();
        let result = aggregate_all(&snaps, None, None, &[], 1).unwrap();
        // Should have a trend for complexity_median with positive slope.
        let trend = result.trends.get("complexity_median").unwrap();
        assert!(trend.slope > 0.0);
    }

    #[test]
    fn aggregate_groups_by_depth() {
        let snaps = vec![make_snapshot("2024-01", vec![
            make_file("src/ui/Button.ts", 50, 3, 0),
            make_file("src/ui/Input.ts", 40, 2, 0),
            make_file("src/api/client.ts", 100, 8, 0),
            make_file("lib/utils.ts", 30, 1, 0),
        ])];
        let result = aggregate_all(&snaps, None, None, &[], 1).unwrap();
        let group_names: Vec<&str> = result.groups.iter().map(|g| g.group.as_str()).collect();
        assert!(group_names.contains(&"src"));
        assert!(group_names.contains(&"lib"));
    }

    #[test]
    fn aggregate_leaderboard_newcomers_first_month() {
        let snaps = vec![make_snapshot("2024-01", vec![
            make_file("src/a.ts", 100, 20, 0),
            make_file("src/b.ts", 100, 15, 0),
        ])];
        let result = aggregate_all(&snaps, None, None, &[], 1).unwrap();
        // First month: all top files are newcomers.
        assert_eq!(result.months[0].leaderboard_newcomers.len(), 2);
    }

    #[test]
    fn aggregate_leaderboard_departures() {
        let snaps = vec![
            make_snapshot("2024-01", vec![
                make_file("src/a.ts", 100, 20, 0),
                make_file("src/b.ts", 100, 15, 0),
            ]),
            make_snapshot("2024-02", vec![
                make_file("src/a.ts", 100, 20, 0),
                make_file("src/c.ts", 100, 18, 0),
            ]),
        ];
        let result = aggregate_all(&snaps, None, None, &[], 1).unwrap();
        // src/b.ts was in month 1 top, not in month 2 → departure.
        assert_eq!(result.months[1].leaderboard_departures.len(), 1);
        assert_eq!(result.months[1].leaderboard_departures[0].file, "src/b.ts");
        assert_eq!(result.months[1].leaderboard_departures[0].reason, "deleted");
    }

    #[test]
    fn select_distribution_months_basic() {
        let months: Vec<MonthAggregate> = ["2021-10", "2022-04", "2022-10", "2023-04", "2023-10", "2024-04"]
            .iter()
            .map(|m| {
                let snap = make_snapshot(m, vec![]);
                aggregate_month(&snap, None, None, None)
            })
            .collect();
        let selected = select_distribution_months(&months);
        assert!(selected.contains(&"2021-10".to_string()));
        assert!(selected.contains(&"2024-04".to_string()));
        assert!(selected.len() >= 2);
    }

    #[test]
    fn file_group_depth() {
        assert_eq!(file_group("src/ui/Button.ts", 1), "src");
        assert_eq!(file_group("src/ui/Button.ts", 2), "src/ui");
        assert_eq!(file_group("a.ts", 1), "a.ts");
        assert_eq!(file_group("src/ui/Button.ts", 5), "src/ui/Button.ts");
    }

    #[test]
    fn persistent_hotspots_min_months() {
        let months: Vec<MonthAggregate> = (1..=5)
            .map(|i| {
                let snap = make_snapshot(&format!("2024-{:02}", i), vec![
                    make_file("src/hot.ts", 100, 10, 0),
                ]);
                let churn = ChurnInterval {
                    month: format!("2024-{:02}", i),
                    start_commit: None,
                    end_commit: None,
                    total_commits: 5,
                    files: vec![FileChurn {
                        file: "src/hot.ts".to_string(),
                        commits: 3,
                        lines_added: 10,
                        lines_removed: 5,
                        distinct_authors: 1,
                    }],
                };
                aggregate_month(&snap, Some(&churn), None, None)
            })
            .collect();
        let persistent = compute_persistent_hotspots(&months);
        assert_eq!(persistent.len(), 1);
        assert_eq!(persistent[0].file, "src/hot.ts");
        assert_eq!(persistent[0].months_in_top_20, 5);
    }

    #[test]
    fn effect_size_first_vs_last() {
        let snaps = vec![
            make_snapshot("2024-01", vec![
                make_file("a.ts", 100, 3, 0),
                make_file("b.ts", 100, 5, 0),
                make_file("c.ts", 100, 7, 0),
            ]),
            make_snapshot("2024-06", vec![
                make_file("a.ts", 100, 13, 0),
                make_file("b.ts", 100, 15, 0),
                make_file("c.ts", 100, 17, 0),
            ]),
        ];
        let result = aggregate_all(&snaps, None, None, &[], 1).unwrap();
        assert!(result.effect_sizes.first_vs_last.cohens_d > 0.0);
        assert_eq!(result.effect_sizes.first_vs_last.n_before, 3);
        assert_eq!(result.effect_sizes.first_vs_last.n_after, 3);
    }

    #[test]
    fn aggregate_test_metrics_computed() {
        use crate::test_metrics::TestFileMetrics;

        let mut snap = make_snapshot("2024-01", vec![
            make_file("src/foo.ts", 200, 5, 0),
            make_file("src/bar.ts", 100, 3, 0),
        ]);
        snap.test_files = Some(vec![
            TestFileMetrics {
                file: "src/foo.test.ts".into(),
                loc: 50,
                blank_lines: 5,
                test_count: 3,
                describe_count: 1,
                expect_count: 6,
                assert_count: 0,
                mock_count: 1,
            },
            TestFileMetrics {
                file: "src/bar.test.ts".into(),
                loc: 30,
                blank_lines: 2,
                test_count: 2,
                describe_count: 1,
                expect_count: 2,
                assert_count: 1,
                mock_count: 0,
            },
        ]);

        let result = aggregate_all(&[snap], None, None, &[], 1).unwrap();
        let m = &result.months[0];

        assert_eq!(m.test_file_count, Some(2));
        assert_eq!(m.test_loc, Some(80));
        assert_eq!(m.test_count, Some(5));
        // test_to_code_ratio = 80 / 300 ≈ 0.27
        let ratio = m.test_to_code_ratio.unwrap();
        assert!((ratio - 0.27).abs() < 0.01, "expected ~0.27, got {ratio}");
        // assertion_density = (6 + 2 + 0 + 1) / 5 = 1.8
        let density = m.assertion_density.unwrap();
        assert!((density - 1.8).abs() < 0.01, "expected 1.8, got {density}");
        // avg_test_size = 80 / 5 = 16.0
        assert_eq!(m.avg_test_size, Some(16.0));
        // mock_density = 1 / 2 = 0.5
        assert_eq!(m.mock_density, Some(0.5));
        // coverage breadth: both foo.ts and bar.ts have test files
        assert_eq!(m.test_coverage_breadth, Some(1.0));
    }

    #[test]
    fn aggregate_without_test_files_has_none() {
        let snap = make_snapshot("2024-01", vec![
            make_file("src/a.ts", 100, 5, 0),
        ]);
        let result = aggregate_all(&[snap], None, None, &[], 1).unwrap();
        let m = &result.months[0];
        assert!(m.test_file_count.is_none());
        assert!(m.test_to_code_ratio.is_none());
    }

    #[test]
    fn loc_median_and_p90() {
        let snap = make_snapshot("2024-01", vec![
            make_file("a.ts", 50, 1, 0),
            make_file("b.ts", 100, 1, 0),
            make_file("c.ts", 200, 1, 0),
            make_file("d.ts", 400, 1, 0),
        ]);
        let result = aggregate_all(&[snap], None, None, &[], 1).unwrap();
        let m = &result.months[0];
        // median of [50, 100, 200, 400] = 150
        assert!((m.loc_median - 150.0).abs() < 0.01, "expected 150, got {}", m.loc_median);
        assert!(m.loc_p90 > 200.0);
    }

    #[test]
    fn orphan_count_excludes_index() {
        let mut index = make_file("src/index.ts", 100, 1, 0);
        index.imported_by = Vec::new(); // no importers
        let snap = make_snapshot("2024-01", vec![index]);
        let result = aggregate_all(&[snap], None, None, &[], 1).unwrap();
        assert_eq!(result.months[0].orphan_count, 0);
    }

    #[test]
    fn orphan_count_includes_unreferenced() {
        let orphan = make_file("src/lonely.ts", 100, 1, 0);
        // imported_by is already empty from make_file
        let mut referenced = make_file("src/used.ts", 100, 1, 0);
        referenced.imported_by = vec!["src/lonely.ts".to_string()];
        let snap = make_snapshot("2024-01", vec![orphan, referenced]);
        let result = aggregate_all(&[snap], None, None, &[], 1).unwrap();
        assert_eq!(result.months[0].orphan_count, 1);
        assert_eq!(result.months[0].top_orphans[0].file, "src/lonely.ts");
    }

    #[test]
    fn unsafe_ops_per_kloc() {
        let mut f = make_file("a.ts", 1000, 1, 0);
        f.ts_ignore_count = 2;
        f.type_cast_count = 3;
        f.non_null_assertion_count = 5;
        let snap = make_snapshot("2024-01", vec![f]);
        let result = aggregate_all(&[snap], None, None, &[], 1).unwrap();
        // 10 ops / 1000 LOC * 1000 = 10.0
        assert!((result.months[0].unsafe_type_ops_per_kloc - 10.0).abs() < 0.01);
    }

    #[test]
    fn comment_density_computed() {
        let mut f = make_file("a.ts", 100, 1, 0);
        f.blank_lines = 10;
        f.comment_lines = 20;
        let snap = make_snapshot("2024-01", vec![f]);
        let result = aggregate_all(&[snap], None, None, &[], 1).unwrap();
        // code_lines = 100 - 10 - 20 = 70
        // density = 20 / 70 ≈ 0.2857
        let density = result.months[0].comment_density;
        assert!((density - 0.2857).abs() < 0.001, "expected ~0.2857, got {density}");
    }

    #[test]
    fn coupling_entries_computed() {
        let mut a = make_file("a.ts", 100, 1, 0);
        a.imports = vec!["./b".into(), "./c".into()];
        a.imported_by = vec!["d.ts".into()];
        let snap = make_snapshot("2024-01", vec![a]);
        let result = aggregate_all(&[snap], None, None, &[], 1).unwrap();
        let coupled = &result.months[0].top_coupled;
        assert_eq!(coupled.len(), 1);
        assert_eq!(coupled[0].fan_out, 2);
        assert_eq!(coupled[0].fan_in, 1);
    }

    // ── Function size tests ─────────────────────────────────────────

    #[test]
    fn fn_loc_stats_computed() {
        let mut a = make_file("a.ts", 200, 5, 0);
        a.function_locs = vec![10, 30, 50];
        let mut b = make_file("b.ts", 100, 3, 0);
        b.function_locs = vec![20, 40];
        let snap = make_snapshot("2024-01", vec![a, b]);
        let result = aggregate_all(&[snap], None, None, &[], 1).unwrap();
        let m = &result.months[0];
        // sorted: [10, 20, 30, 40, 50], median=30, avg=30, p90≈46
        assert!((m.fn_loc_median - 30.0).abs() < 0.01, "median: {}", m.fn_loc_median);
        assert!((m.fn_loc_avg - 30.0).abs() < 0.01, "avg: {}", m.fn_loc_avg);
        assert!(m.fn_loc_p90 > 40.0, "p90: {}", m.fn_loc_p90);
    }

    #[test]
    fn fn_loc_no_functions() {
        let mut a = make_file("a.ts", 100, 0, 0);
        a.function_locs = vec![];
        let snap = make_snapshot("2024-01", vec![a]);
        let result = aggregate_all(&[snap], None, None, &[], 1).unwrap();
        let m = &result.months[0];
        assert_eq!(m.fn_loc_median, 0.0);
        assert_eq!(m.fn_loc_avg, 0.0);
    }

    // ── Dependency surface tests ────────────────────────────────────

    #[test]
    fn external_deps_counted() {
        let mut a = make_file("a.ts", 100, 1, 0);
        a.imports = vec![
            "./foo".into(),
            "react".into(),
            "lodash".into(),
            "@types/react".into(),
            "../bar".into(),
        ];
        let snap = make_snapshot("2024-01", vec![a]);
        let result = aggregate_all(&[snap], None, None, &[], 1).unwrap();
        let m = &result.months[0];
        // react, lodash, @types/react = 3 distinct external deps
        assert_eq!(m.distinct_external_deps, 3);
        // 3 total external import usages
        assert_eq!(m.external_dep_count, 3);
    }

    #[test]
    fn scoped_packages_normalized() {
        let mut a = make_file("a.ts", 100, 1, 0);
        a.imports = vec![
            "@scope/pkg".into(),
            "@scope/pkg/deep".into(),
        ];
        let snap = make_snapshot("2024-01", vec![a]);
        let result = aggregate_all(&[snap], None, None, &[], 1).unwrap();
        // Both normalize to @scope/pkg → 1 distinct.
        assert_eq!(result.months[0].distinct_external_deps, 1);
        assert_eq!(result.months[0].external_dep_count, 2);
    }

    #[test]
    fn no_external_deps() {
        let mut a = make_file("a.ts", 100, 1, 0);
        a.imports = vec!["./foo".into(), "../bar".into()];
        let snap = make_snapshot("2024-01", vec![a]);
        let result = aggregate_all(&[snap], None, None, &[], 1).unwrap();
        assert_eq!(result.months[0].distinct_external_deps, 0);
    }

    // ── Code age tests ──────────────────────────────────────────────

    #[test]
    fn code_age_computed_from_churn() {
        let snaps = vec![
            make_snapshot("2024-01", vec![
                make_file("a.ts", 100, 10, 0),
                make_file("b.ts", 100, 2, 0),
            ]),
            make_snapshot("2024-03", vec![
                make_file("a.ts", 100, 10, 0),
                make_file("b.ts", 100, 2, 0),
            ]),
        ];
        let churn = ChurnReport {
            generated_at: String::new(),
            repo: String::new(),
            branch: "main".to_string(),
            intervals: vec![
                ChurnInterval {
                    month: "2024-01".to_string(),
                    start_commit: None,
                    end_commit: None,
                    total_commits: 2,
                    files: vec![
                        FileChurn { file: "a.ts".into(), commits: 1, lines_added: 5, lines_removed: 2, distinct_authors: 1 },
                        FileChurn { file: "b.ts".into(), commits: 1, lines_added: 3, lines_removed: 1, distinct_authors: 1 },
                    ],
                },
                // Only a.ts touched in month 3
                ChurnInterval {
                    month: "2024-03".to_string(),
                    start_commit: None,
                    end_commit: None,
                    total_commits: 1,
                    files: vec![
                        FileChurn { file: "a.ts".into(), commits: 1, lines_added: 10, lines_removed: 5, distinct_authors: 1 },
                    ],
                },
            ],
        };
        let result = aggregate_all(&snaps, Some(&churn), None, &[], 1).unwrap();
        let m1 = &result.months[1]; // 2024-03
        // a.ts was touched in 2024-03 → age 0
        // b.ts was last touched in 2024-01 → age 2
        assert!(m1.median_file_age_months >= 0.0);
        // b.ts is stale (2 months) but threshold is 6, so stale_complex_count should be 0
        assert_eq!(m1.stale_complex_count, 0);
    }

    #[test]
    fn code_age_without_churn_is_zero() {
        let snap = make_snapshot("2024-01", vec![make_file("a.ts", 100, 5, 0)]);
        let result = aggregate_all(&[snap], None, None, &[], 1).unwrap();
        assert_eq!(result.months[0].median_file_age_months, 0.0);
        assert!(result.months[0].stale_files.is_empty());
    }

    #[test]
    fn export_aggregation() {
        let mut f1 = make_file("a.ts", 100, 5, 0);
        f1.export_count = 3;
        let mut f2 = make_file("b.ts", 200, 10, 0);
        f2.export_count = 7;
        let snap = make_snapshot("2024-01", vec![f1, f2]);
        let result = aggregate_all(&[snap], None, None, &[], 1).unwrap();
        assert_eq!(result.months[0].total_exports, 10);
        assert_eq!(result.months[0].exports_per_file, 5.0);
    }

    #[test]
    fn cycle_aggregation() {
        let mut f1 = make_file("a.ts", 100, 5, 0);
        f1.in_cycle = true;
        let mut f2 = make_file("b.ts", 200, 10, 0);
        f2.in_cycle = true;
        let mut snap = make_snapshot("2024-01", vec![f1, f2]);
        snap.cycles = vec![CycleGroup { files: vec!["a.ts".into(), "b.ts".into()] }];
        let result = aggregate_all(&[snap], None, None, &[], 1).unwrap();
        assert_eq!(result.months[0].cycle_count, 1);
        assert_eq!(result.months[0].files_in_cycles, 2);
        assert_eq!(result.months[0].top_cycles.len(), 1);
    }

    #[test]
    fn aggregate_with_rework() {
        let snaps = vec![make_snapshot("2024-01", vec![
            make_file("src/a.ts", 100, 5, 0),
            make_file("src/b.ts", 200, 10, 0),
        ])];
        let rework = ReworkReport {
            generated_at: String::new(),
            repo: String::new(),
            branch: "main".to_string(),
            intervals: vec![ReworkInterval {
                month: "2024-01".to_string(),
                files: vec![
                    FileRework {
                        file: "src/a.ts".to_string(),
                        rework_lines_2w: 5,
                        rework_lines_4w: 10,
                        rework_lines_8w: 15,
                        total_lines_changed: 50,
                    },
                    FileRework {
                        file: "src/b.ts".to_string(),
                        rework_lines_2w: 3,
                        rework_lines_4w: 6,
                        rework_lines_8w: 9,
                        total_lines_changed: 30,
                    },
                ],
            }],
        };
        let result = aggregate_all(&snaps, None, Some(&rework), &[], 1).unwrap();
        let m = &result.months[0];

        // Lines should be summed across files.
        assert_eq!(m.rework_lines_2w, Some(8));   // 5 + 3
        assert_eq!(m.rework_lines_4w, Some(16));   // 10 + 6
        assert_eq!(m.rework_lines_8w, Some(24));   // 15 + 9

        // Ratios: total_changed = 50 + 30 = 80.
        let r2w = m.rework_ratio_2w.unwrap();
        let r4w = m.rework_ratio_4w.unwrap();
        let r8w = m.rework_ratio_8w.unwrap();
        assert!((r2w - 8.0 / 80.0).abs() < 0.001);
        assert!((r4w - 16.0 / 80.0).abs() < 0.001);
        assert!((r8w - 24.0 / 80.0).abs() < 0.001);
    }

    #[test]
    fn aggregate_no_rework_gives_none() {
        let snaps = vec![make_snapshot("2024-01", vec![
            make_file("src/a.ts", 100, 5, 0),
        ])];
        let result = aggregate_all(&snaps, None, None, &[], 1).unwrap();
        let m = &result.months[0];
        assert!(m.rework_lines_2w.is_none());
        assert!(m.rework_ratio_2w.is_none());
    }

    #[test]
    fn aggregate_rework_zero_changed_lines() {
        let snaps = vec![make_snapshot("2024-01", vec![
            make_file("src/a.ts", 100, 5, 0),
        ])];
        let rework = ReworkReport {
            generated_at: String::new(),
            repo: String::new(),
            branch: "main".to_string(),
            intervals: vec![ReworkInterval {
                month: "2024-01".to_string(),
                files: vec![FileRework {
                    file: "src/a.ts".to_string(),
                    rework_lines_2w: 0,
                    rework_lines_4w: 0,
                    rework_lines_8w: 0,
                    total_lines_changed: 0,
                }],
            }],
        };
        let result = aggregate_all(&snaps, None, Some(&rework), &[], 1).unwrap();
        let m = &result.months[0];
        // With zero total changed lines, ratios should be 0.0 (not NaN/panic).
        assert_eq!(m.rework_ratio_2w, Some(0.0));
    }

    #[test]
    fn aggregate_rework_in_rolling_avg() {
        // Verify rework metrics flow through the rolling average pipeline.
        let rework = ReworkReport {
            generated_at: String::new(),
            repo: String::new(),
            branch: "main".to_string(),
            intervals: (1..=5).map(|i| ReworkInterval {
                month: format!("2024-{:02}", i),
                files: vec![FileRework {
                    file: "src/a.ts".to_string(),
                    rework_lines_2w: i * 2,
                    rework_lines_4w: i * 4,
                    rework_lines_8w: i * 6,
                    total_lines_changed: 100,
                }],
            }).collect(),
        };
        let snaps: Vec<Snapshot> = (1..=5)
            .map(|i| make_snapshot(&format!("2024-{:02}", i), vec![
                make_file("src/a.ts", 100, 5, 0),
            ]))
            .collect();
        let result = aggregate_all(&snaps, None, Some(&rework), &[], 1).unwrap();
        // The last month should have a rolling average for rework_ratio_4w.
        let last = result.months.last().unwrap();
        assert!(last.rolling_avg.contains_key("rework_ratio_4w"));
    }
}
