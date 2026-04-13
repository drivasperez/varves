// r[impl output.json-format]
use serde::{Deserialize, Serialize};

pub use crate::test_metrics::TestFileMetrics;

/// Metrics computed for a single TypeScript file.
// r[impl metrics.comment-lines]
// r[impl metrics.ts-ignore-count]
// r[impl metrics.ts-expect-error-count]
// r[impl metrics.type-cast-count]
// r[impl metrics.non-null-assertion-count]
// r[impl metrics.function-locs]
// r[impl metrics.export-count]
// r[impl metrics.in-cycle]
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileMetrics {
    /// Path relative to the project root.
    pub file: String,
    /// Total line count.
    pub loc: usize,
    /// Number of blank (empty or whitespace-only) lines.
    pub blank_lines: usize,
    /// Count of function declarations, function expressions, arrow functions, and method definitions.
    pub functions: usize,
    /// Highest cognitive complexity among functions in the file.
    pub max_cognitive_complexity: u32,
    /// Mean cognitive complexity across functions (0.0 if no functions).
    pub avg_cognitive_complexity: f64,
    /// Count of explicit `any` type annotations.
    pub any_count: usize,
    /// Module specifier strings from import declarations.
    pub imports: Vec<String>,
    /// Files that import this file (populated in the import-graph pass).
    pub imported_by: Vec<String>,

    /// Number of lines occupied by comments.
    pub comment_lines: usize,
    /// Count of `@ts-ignore` directives.
    pub ts_ignore_count: usize,
    /// Count of `@ts-expect-error` directives.
    pub ts_expect_error_count: usize,
    /// Count of `as T` type assertion expressions.
    pub type_cast_count: usize,
    /// Count of non-null assertion (`!.`) expressions.
    pub non_null_assertion_count: usize,
    /// LOC of each function in the file (one entry per function).
    pub function_locs: Vec<usize>,
    /// Count of export declarations.
    pub export_count: usize,
    /// Whether this file is part of a circular dependency.
    pub in_cycle: bool,
}

/// Top-level project metrics output.
#[derive(Debug, Serialize, Deserialize)]
pub struct ProjectMetrics {
    /// ISO 8601 timestamp of when the report was generated.
    pub generated_at: String,
    /// Absolute path to the project root.
    pub project_root: String,
    /// Total number of files analysed.
    pub file_count: usize,
    /// Per-file metrics.
    pub files: Vec<FileMetrics>,
    /// Test file metrics (if test scanning is enabled).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub test_files: Option<Vec<TestFileMetrics>>,
    /// Circular dependency groups detected in the import graph.
    pub cycles: Vec<CycleGroup>,
}

/// Intermediate per-file data before import graph resolution.
#[derive(Debug, Clone)]
pub struct RawFileMetrics {
    /// Path relative to the project root.
    pub file: String,
    pub loc: usize,
    pub blank_lines: usize,
    pub functions: usize,
    pub max_cognitive_complexity: u32,
    pub avg_cognitive_complexity: f64,
    pub any_count: usize,
    pub imports: Vec<String>,
    pub comment_lines: usize,
    pub ts_ignore_count: usize,
    pub ts_expect_error_count: usize,
    pub type_cast_count: usize,
    pub non_null_assertion_count: usize,
    /// LOC of each function in the file (one entry per function).
    pub function_locs: Vec<usize>,
    /// Count of export declarations.
    pub export_count: usize,
}

/// Churn metrics for a single file within one monthly interval.
// r[impl churn.per-file-stats]
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileChurn {
    /// Path relative to the repository root.
    pub file: String,
    /// Number of commits that touched this file in the interval.
    pub commits: usize,
    /// Total lines added across all commits.
    pub lines_added: usize,
    /// Total lines removed across all commits.
    pub lines_removed: usize,
    /// Number of unique commit authors who touched this file.
    pub distinct_authors: usize,
}

/// Churn data for a single monthly interval.
// r[impl churn.monthly-intervals]
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChurnInterval {
    /// Month in YYYY-MM format.
    pub month: String,
    /// Commit hash at the start of the interval.
    pub start_commit: Option<String>,
    /// Commit hash at the end of the interval.
    pub end_commit: Option<String>,
    /// Total commits in the interval.
    pub total_commits: usize,
    /// Per-file churn records (only files with >= 1 commit).
    pub files: Vec<FileChurn>,
}

/// Top-level churn output.
#[derive(Debug, Serialize, Deserialize)]
pub struct ChurnReport {
    /// ISO 8601 timestamp of when the report was generated.
    pub generated_at: String,
    /// Path to the analysed repository.
    pub repo: String,
    /// Branch that was walked.
    pub branch: String,
    /// Per-month churn intervals.
    pub intervals: Vec<ChurnInterval>,
}

// ── Rework types ───────────────────────────────────────────────────

/// Rework metrics for a single file within one monthly interval.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileRework {
    /// Path relative to the repository root.
    pub file: String,
    /// Lines reworked within 2 weeks of being added/changed.
    pub rework_lines_2w: usize,
    /// Lines reworked within 4 weeks.
    pub rework_lines_4w: usize,
    /// Lines reworked within 8 weeks.
    pub rework_lines_8w: usize,
    /// Total lines changed (added + removed) this month.
    pub total_lines_changed: usize,
}

/// Rework data for a single monthly interval.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReworkInterval {
    /// Month in YYYY-MM format.
    pub month: String,
    /// Per-file rework records.
    pub files: Vec<FileRework>,
}

/// Top-level rework output.
#[derive(Debug, Serialize, Deserialize)]
pub struct ReworkReport {
    /// ISO 8601 timestamp of when the report was generated.
    pub generated_at: String,
    /// Path to the analysed repository.
    pub repo: String,
    /// Branch that was walked.
    pub branch: String,
    /// Per-month rework intervals.
    pub intervals: Vec<ReworkInterval>,
}

// ── Snapshot (monthly snapshot file, extends ProjectMetrics with commit/month) ──

/// A monthly snapshot file as written to the cache directory.
#[derive(Debug, Serialize, Deserialize)]
pub struct Snapshot {
    pub generated_at: String,
    pub project_root: String,
    pub file_count: usize,
    pub files: Vec<FileMetrics>,
    /// The commit hash this snapshot was taken at.
    pub commit: String,
    /// Month in YYYY-MM format.
    pub month: String,
    /// If set, the snapshot is an error stub (e.g. no commit found).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// Test file metrics (populated since v0.2).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub test_files: Option<Vec<TestFileMetrics>>,
    /// Circular dependency groups.
    pub cycles: Vec<CycleGroup>,
}

// ── Event annotations ───────────────────────────────────────────────

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EventAnnotation {
    pub date: String,
    pub label: String,
    #[serde(rename = "type", skip_serializing_if = "Option::is_none")]
    pub event_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
}

// ── Aggregate output types ──────────────────────────────────────────

use std::collections::HashMap;
use crate::stats::{ConfidenceInterval, HistogramBin, TrendLine};

/// A detected trend discontinuity in a metric time series.
// r[impl aggregate.changepoints]
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MetricChangepoint {
    /// Month string (YYYY-MM) where the break occurs.
    pub month: String,
    /// Index in the months array.
    pub index: usize,
    /// OLS slope of the segment before the break.
    pub slope_before: f64,
    /// OLS slope of the segment after the break.
    pub slope_after: f64,
}

/// Top-level aggregated output.
#[derive(Debug, Serialize, Deserialize)]
pub struct AggregatedOutput {
    pub generated_at: String,
    pub months: Vec<MonthAggregate>,
    pub distributions: HashMap<String, Vec<HistogramBin>>,
    pub events: Vec<EventAnnotation>,
    pub persistent_hotspots: Vec<PersistentHotspot>,
    pub complexity_leaderboard: Vec<LeaderboardEntry>,
    pub trends: HashMap<String, TrendLine>,
    pub segment_trends: HashMap<String, Vec<SegmentTrend>>,
    pub effect_sizes: EffectSizes,
    pub groups: Vec<GroupData>,
    pub simpsons_paradox_warnings: Vec<SimpsonsParadoxWarning>,
    // r[impl aggregate.changepoints]
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub changepoints: HashMap<String, Vec<MetricChangepoint>>,
}

/// Per-month aggregated data.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MonthAggregate {
    pub month: String,
    pub commit: String,
    pub file_count: usize,

    pub total_loc: usize,
    pub total_blank_lines: usize,
    pub total_functions: usize,
    pub total_any_count: usize,
    pub any_per_kloc: f64,

    pub complexity_median: f64,
    pub complexity_p90: f64,
    pub complexity_p99: f64,
    pub complexity_mean: f64,
    pub complexity_skewness: f64,

    pub avg_imports_per_file: f64,
    pub avg_imported_by_per_file: f64,

    pub new_files: Option<usize>,
    pub removed_files: Option<usize>,
    pub surviving_files: Option<usize>,
    pub churn_ratio: Option<f64>,

    pub total_commits: Option<usize>,
    pub files_changed: Option<usize>,
    pub total_lines_added: Option<usize>,
    pub total_lines_removed: Option<usize>,
    pub change_volume: Option<usize>,

    pub top_hotspots: Option<Vec<HotspotEntry>>,
    pub hotspot_summary: Option<HotspotSummary>,

    pub top_complex_files: Vec<TopComplexFile>,
    pub leaderboard_newcomers: Vec<LeaderboardNewcomer>,
    pub leaderboard_departures: Vec<LeaderboardDeparture>,

    pub rolling_avg: HashMap<String, Option<f64>>,
    pub ci: HashMap<String, Option<ConfidenceInterval>>,

    // ── Test metrics (all Option for backwards compatibility) ────────
    // ── Code health metrics ────────────────────────────────────────────
    pub loc_median: f64,
    pub loc_p90: f64,
    pub orphan_count: usize,
    pub top_orphans: Vec<OrphanEntry>,
    pub top_coupled: Vec<CouplingEntry>,
    pub unsafe_type_ops_per_kloc: f64,
    pub comment_density: f64,
    pub total_comment_lines: usize,

    // ── Function size metrics ───────────────────────────────────────
    pub fn_loc_avg: f64,
    pub fn_loc_median: f64,
    pub fn_loc_p90: f64,

    // ── Dependency surface ──────────────────────────────────────────
    pub distinct_external_deps: usize,
    pub external_dep_count: usize,

    // ── Code age metrics (only present when churn data available) ───
    pub stale_files: Vec<StaleFileEntry>,
    pub stale_complex_count: usize,
    pub median_file_age_months: f64,
    pub p90_file_age_months: f64,

    // ── Export / API surface ────────────────────────────────────────
    pub total_exports: usize,
    pub exports_per_file: f64,

    // ── Circular dependencies ───────────────────────────────────────
    pub cycle_count: usize,
    pub files_in_cycles: usize,
    pub top_cycles: Vec<CycleGroup>,

    // ── Test metrics (all Option for backwards compatibility) ────────
    // ── Derived statistical metrics ────────────────────────────────────
    // r[impl aggregate.gini]
    pub complexity_gini: f64,
    pub loc_gini: f64,
    // r[impl aggregate.churn-concentration]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub churn_concentration: Option<f64>,
    // r[impl aggregate.knowledge-concentration]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub single_author_files: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub single_author_ratio: Option<f64>,
    // r[impl aggregate.test-complexity-ratio]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub test_complexity_ratio: Option<f64>,
    // r[impl aggregate.import-depth]
    pub max_import_depth: usize,
    pub avg_import_depth: f64,

    // ── Rework metrics ───────────────────────────────────────────────
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rework_lines_2w: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rework_lines_4w: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rework_lines_8w: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rework_ratio_2w: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rework_ratio_4w: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rework_ratio_8w: Option<f64>,

    // ── Test metrics (all Option for backwards compatibility) ────────
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub test_file_count: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub test_loc: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub test_count: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub test_to_code_ratio: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub test_coverage_breadth: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assertion_density: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub avg_test_size: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mock_density: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TopComplexFile {
    pub file: String,
    pub max_cognitive_complexity: u32,
    pub avg_cognitive_complexity: f64,
    pub loc: usize,
    pub functions: usize,
    pub any_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HotspotEntry {
    pub file: String,
    pub commits: usize,
    pub lines_added: usize,
    pub lines_removed: usize,
    pub distinct_authors: usize,
    pub max_cognitive_complexity: u32,
    pub hotspot_score: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HotspotSummary {
    pub mean_hotspot_score: f64,
    pub median_hotspot_score: f64,
    pub p90_hotspot_score: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OrphanEntry {
    pub file: String,
    pub loc: usize,
    pub max_cognitive_complexity: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CouplingEntry {
    pub file: String,
    pub fan_in: usize,
    pub fan_out: usize,
    pub loc: usize,
}

/// A group of files forming a circular dependency (strongly connected component).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CycleGroup {
    pub files: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StaleFileEntry {
    pub file: String,
    pub months_since_touched: usize,
    pub max_cognitive_complexity: u32,
    pub loc: usize,
    /// months_since_touched * max_cognitive_complexity
    pub risk_score: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LeaderboardNewcomer {
    pub file: String,
    pub complexity: u32,
    pub rank: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LeaderboardDeparture {
    pub file: String,
    pub complexity: u32,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PersistentHotspot {
    pub file: String,
    pub months_in_top_20: usize,
    pub total_commits: usize,
    pub avg_complexity: f64,
    pub peak_hotspot_score: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LeaderboardEntry {
    pub file: String,
    pub first_appeared: String,
    pub last_appeared: String,
    pub months_in_top_10: usize,
    pub peak_rank: usize,
    pub current_rank: Option<usize>,
    pub current_complexity: Option<u32>,
    pub history: Vec<LeaderboardHistoryEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LeaderboardHistoryEntry {
    pub month: String,
    pub rank: usize,
    pub complexity: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SegmentTrend {
    pub segment: String,
    pub from_month: String,
    pub to_month: String,
    pub slope: f64,
    pub ci_lower: f64,
    pub ci_upper: f64,
    pub r_squared: f64,
    pub n: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EffectSizes {
    pub first_vs_last: EffectSizeEntry,
    pub per_event: Vec<EffectSizeEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EffectSizeEntry {
    pub label: String,
    pub cohens_d: f64,
    pub n_before: usize,
    pub n_after: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GroupData {
    pub group: String,
    pub file_count: usize,
    pub months: Vec<GroupMonthAggregate>,
    pub trends: HashMap<String, TrendLine>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GroupMonthAggregate {
    pub month: String,
    pub file_count: usize,
    pub total_loc: usize,
    pub complexity_median: f64,
    pub complexity_p90: f64,
    pub complexity_mean: f64,
    pub complexity_skewness: f64,
    pub any_per_kloc: f64,
    pub avg_imports_per_file: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SimpsonsParadoxWarning {
    pub metric: String,
    pub overall_direction: String,
    pub group_directions: HashMap<String, String>,
}

impl RawFileMetrics {
    /// Convert to final `FileMetrics` with an empty `imported_by` list.
    pub fn into_file_metrics(self) -> FileMetrics {
        FileMetrics {
            file: self.file,
            loc: self.loc,
            blank_lines: self.blank_lines,
            functions: self.functions,
            max_cognitive_complexity: self.max_cognitive_complexity,
            avg_cognitive_complexity: self.avg_cognitive_complexity,
            any_count: self.any_count,
            imports: self.imports,
            imported_by: Vec::new(),
            comment_lines: self.comment_lines,
            ts_ignore_count: self.ts_ignore_count,
            ts_expect_error_count: self.ts_expect_error_count,
            type_cast_count: self.type_cast_count,
            non_null_assertion_count: self.non_null_assertion_count,
            function_locs: self.function_locs,
            export_count: self.export_count,
            in_cycle: false, // Set later by cycle detection pass.
        }
    }
}
