use std::collections::HashSet;
use std::path::Path;

use anyhow::Result;
use rayon::prelude::*;

use crate::test_metrics::{self, TestFileMetrics};
use crate::types::ProjectMetrics;
use crate::{import_graph, metrics, walk};

/// Scan a TypeScript project and return structured metrics.
///
/// This is the core scan logic, separated from CLI concerns (printing, timing).
/// Used by both the `scan` subcommand and the snapshot loop.
pub fn scan_project(root: &Path, excludes: &[String]) -> Result<ProjectMetrics> {
    let root = root.canonicalize()?;

    // Discover files.
    let files = walk::discover_files(&root, excludes)?;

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

    // Detect circular dependencies.
    let cycles = import_graph::detect_cycles(&mut file_metrics);

    // Sort by file path for deterministic output.
    file_metrics.sort_by(|a, b| a.file.cmp(&b.file));

    Ok(ProjectMetrics {
        generated_at: chrono::Utc::now().to_rfc3339(),
        project_root: root.to_string_lossy().into_owned(),
        file_count: file_metrics.len(),
        files: file_metrics,
        test_files: None,
        cycles,
    })
}

/// Scan test files under `root` and return per-file test metrics.
pub fn scan_test_files(root: &Path) -> Result<Vec<TestFileMetrics>> {
    let test_paths = walk::discover_test_files(root)?;

    let metrics: Vec<_> = test_paths
        .par_iter()
        .filter_map(|rel_path| {
            let abs_path = root.join(rel_path);
            let source = match std::fs::read_to_string(&abs_path) {
                Ok(s) => s,
                Err(e) => {
                    eprintln!("warning: cannot read test file {}: {e}", rel_path.display());
                    return None;
                }
            };
            Some(test_metrics::compute_test_file_metrics(rel_path, &source))
        })
        .collect();

    Ok(metrics)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::TempDir;

    fn create_ts_file(dir: &Path, rel_path: &str, content: &str) {
        let full = dir.join(rel_path);
        if let Some(parent) = full.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(&full, content).unwrap();
    }

    #[test]
    fn scan_project_returns_metrics() {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path();
        create_ts_file(root, "src/index.ts", "const x: number = 1;\nexport default x;\n");
        create_ts_file(root, "src/utils.ts", "export function add(a: number, b: number) { return a + b; }\n");

        let result = scan_project(root, &[]).unwrap();
        assert_eq!(result.file_count, 2);
        assert_eq!(result.files.len(), 2);
        // Files should be sorted by path.
        assert!(result.files[0].file < result.files[1].file);
    }

    #[test]
    fn scan_project_respects_excludes() {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path();
        create_ts_file(root, "src/index.ts", "const x = 1;\n");
        create_ts_file(root, "src/legacy.ts", "const y = 2;\n");

        let result = scan_project(root, &["**/legacy.*".to_string()]).unwrap();
        assert_eq!(result.file_count, 1);
        assert_eq!(result.files[0].file, "src/index.ts");
    }
}
