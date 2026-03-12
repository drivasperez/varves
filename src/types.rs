// r[impl output.json-format]
use serde::Serialize;

/// Metrics computed for a single TypeScript file.
#[derive(Debug, Clone, Serialize)]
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
}

/// Top-level project metrics output.
#[derive(Debug, Serialize)]
pub struct ProjectMetrics {
    /// ISO 8601 timestamp of when the report was generated.
    pub generated_at: String,
    /// Absolute path to the project root.
    pub project_root: String,
    /// Total number of files analysed.
    pub file_count: usize,
    /// Per-file metrics.
    pub files: Vec<FileMetrics>,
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
}

/// Churn metrics for a single file within one monthly interval.
#[derive(Debug, Clone, Serialize)]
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
#[derive(Debug, Clone, Serialize)]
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
#[derive(Debug, Serialize)]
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
        }
    }
}
