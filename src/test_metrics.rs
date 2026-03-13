use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;
use serde::{Deserialize, Serialize};

/// Metrics computed for a single test file using regex-based counting.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TestFileMetrics {
    /// Path relative to the project root.
    pub file: String,
    /// Total line count.
    pub loc: usize,
    /// Number of blank (empty or whitespace-only) lines.
    pub blank_lines: usize,
    /// Count of `it(` / `test(` calls.
    pub test_count: usize,
    /// Count of `describe(` calls.
    pub describe_count: usize,
    /// Count of `expect(` calls.
    pub expect_count: usize,
    /// Count of `assert*()` calls (e.g. `assert(`, `assertEquals(`).
    pub assert_count: usize,
    /// Count of mocking calls (`jest.mock(`, `vi.mock(`, `sinon.stub(`).
    pub mock_count: usize,
}

static RE_TEST: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b(?:it|test)\s*\(").unwrap());
static RE_DESCRIBE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\bdescribe\s*\(").unwrap());
static RE_EXPECT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\bexpect\s*\(").unwrap());
static RE_ASSERT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\bassert\w*\s*\(").unwrap());
static RE_MOCK: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\b(?:jest\.mock|vi\.mock|sinon\.stub)\s*\(").unwrap());

/// Compute test-file metrics for a single file using regex matching.
// r[impl test-metrics.counting]
pub fn compute_test_file_metrics(rel_path: &Path, source: &str) -> TestFileMetrics {
    let loc = source.lines().count();
    let blank_lines = source.lines().filter(|l| l.trim().is_empty()).count();

    TestFileMetrics {
        file: rel_path.to_string_lossy().into_owned(),
        loc,
        blank_lines,
        test_count: RE_TEST.find_iter(source).count(),
        describe_count: RE_DESCRIBE.find_iter(source).count(),
        expect_count: RE_EXPECT.find_iter(source).count(),
        assert_count: RE_ASSERT.find_iter(source).count(),
        mock_count: RE_MOCK.find_iter(source).count(),
    }
}

/// Compute test coverage breadth: fraction of source files that have a
/// corresponding test file (matched by stem in the same directory or a
/// `__tests__` sibling).
// r[impl test-metrics.coverage-breadth]
pub fn compute_coverage_breadth(source_files: &[String], test_files: &[TestFileMetrics]) -> f64 {
    if source_files.is_empty() {
        return 0.0;
    }

    // Build a set of (dir, stem) pairs from test files.
    let test_stems: std::collections::HashSet<(String, String)> = test_files
        .iter()
        .filter_map(|tf| {
            let p = Path::new(&tf.file);
            let stem = extract_test_stem(p)?;
            let dir = normalize_test_dir(p);
            Some((dir, stem))
        })
        .collect();

    let covered = source_files
        .iter()
        .filter(|src| {
            let p = Path::new(src.as_str());
            let Some(stem) = p.file_stem().and_then(|s| s.to_str()).map(|s| s.to_owned()) else {
                return false;
            };
            let dir = p.parent().map(|d| d.to_string_lossy().into_owned()).unwrap_or_default();

            // Check same dir or __tests__ subdir.
            test_stems.contains(&(dir.clone(), stem.clone()))
                || test_stems.contains(&(format!("{dir}/__tests__"), stem.clone()))
                // Also check if test is one directory up (test in parent dir).
                || {
                    let parent_dir = Path::new(&dir)
                        .parent()
                        .map(|d| d.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    test_stems.contains(&(parent_dir, stem.clone()))
                }
        })
        .count();

    covered as f64 / source_files.len() as f64
}

/// Extract the base stem from a test file, stripping `.test` / `.spec` suffixes.
fn extract_test_stem(path: &Path) -> Option<String> {
    let stem = path.file_stem()?.to_str()?;
    let stem = stem
        .strip_suffix(".test")
        .or_else(|| stem.strip_suffix(".spec"))
        .unwrap_or(stem);
    Some(stem.to_owned())
}

/// Normalize the directory of a test file: if it's inside `__tests__`, return
/// the parent of `__tests__`.
fn normalize_test_dir(path: &Path) -> String {
    let dir = path.parent().map(|d| d.to_string_lossy().into_owned()).unwrap_or_default();
    if let Some(prefix) = dir.strip_suffix("/__tests__") {
        return format!("{prefix}/__tests__");
    }
    // If the directory itself is __tests__ (no parent prefix)
    if dir == "__tests__" {
        return "__tests__".to_owned();
    }
    dir
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_test_calls() {
        let source = r#"
            describe('suite', () => {
                it('does a thing', () => {
                    expect(true).toBe(true);
                });
                test('does another', () => {
                    expect(1 + 1).toBe(2);
                });
            });
        "#;
        let m = compute_test_file_metrics(Path::new("foo.test.ts"), source);
        assert_eq!(m.test_count, 2);
        assert_eq!(m.describe_count, 1);
        assert_eq!(m.expect_count, 2);
    }

    #[test]
    fn counts_assert_calls() {
        let source = "assert(true);\nassertEquals(a, b);\nassertThrows(() => {});\n";
        let m = compute_test_file_metrics(Path::new("foo.test.ts"), source);
        assert_eq!(m.assert_count, 3);
    }

    #[test]
    fn counts_mock_calls() {
        let source = r#"
            jest.mock('./utils');
            vi.mock('./db');
            sinon.stub(obj, 'method');
        "#;
        let m = compute_test_file_metrics(Path::new("foo.test.ts"), source);
        assert_eq!(m.mock_count, 3);
    }

    #[test]
    fn empty_file() {
        let m = compute_test_file_metrics(Path::new("empty.test.ts"), "");
        assert_eq!(m.loc, 0);
        assert_eq!(m.blank_lines, 0);
        assert_eq!(m.test_count, 0);
        assert_eq!(m.expect_count, 0);
        assert_eq!(m.mock_count, 0);
    }

    #[test]
    fn loc_and_blank_lines() {
        let source = "line1\n\nline3\n   \nline5\n";
        let m = compute_test_file_metrics(Path::new("f.test.ts"), source);
        assert_eq!(m.loc, 5);
        assert_eq!(m.blank_lines, 2);
    }

    #[test]
    fn coverage_breadth_full() {
        let sources = vec!["src/foo.ts".to_string(), "src/bar.ts".to_string()];
        let tests = vec![
            TestFileMetrics {
                file: "src/foo.test.ts".into(),
                loc: 10, blank_lines: 0, test_count: 1, describe_count: 0,
                expect_count: 1, assert_count: 0, mock_count: 0,
            },
            TestFileMetrics {
                file: "src/bar.spec.ts".into(),
                loc: 10, blank_lines: 0, test_count: 1, describe_count: 0,
                expect_count: 1, assert_count: 0, mock_count: 0,
            },
        ];
        let breadth = compute_coverage_breadth(&sources, &tests);
        assert!((breadth - 1.0).abs() < f64::EPSILON);
    }

    #[test]
    fn coverage_breadth_partial() {
        let sources = vec![
            "src/foo.ts".to_string(),
            "src/bar.ts".to_string(),
            "src/baz.ts".to_string(),
        ];
        let tests = vec![TestFileMetrics {
            file: "src/foo.test.ts".into(),
            loc: 10, blank_lines: 0, test_count: 1, describe_count: 0,
            expect_count: 1, assert_count: 0, mock_count: 0,
        }];
        let breadth = compute_coverage_breadth(&sources, &tests);
        assert!((breadth - 1.0 / 3.0).abs() < 1e-9);
    }

    #[test]
    fn coverage_breadth_tests_dir() {
        let sources = vec!["src/utils/greet.ts".to_string()];
        let tests = vec![TestFileMetrics {
            file: "src/utils/__tests__/greet.test.ts".into(),
            loc: 10, blank_lines: 0, test_count: 1, describe_count: 0,
            expect_count: 1, assert_count: 0, mock_count: 0,
        }];
        let breadth = compute_coverage_breadth(&sources, &tests);
        assert!((breadth - 1.0).abs() < f64::EPSILON);
    }

    #[test]
    fn coverage_breadth_empty_sources() {
        let breadth = compute_coverage_breadth(&[], &[]);
        assert!((breadth - 0.0).abs() < f64::EPSILON);
    }

    #[test]
    fn extract_test_stem_works() {
        assert_eq!(extract_test_stem(Path::new("foo.test.ts")).unwrap(), "foo");
        assert_eq!(extract_test_stem(Path::new("bar.spec.tsx")).unwrap(), "bar");
        assert_eq!(extract_test_stem(Path::new("baz.ts")).unwrap(), "baz");
    }
}
