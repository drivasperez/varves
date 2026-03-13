// r[verify cli.positional-root]
// r[verify cli.exclude-flag]
// r[verify cli.json-flag]
// r[verify cli.default-exclusions]
// r[verify walk.ts-files]
// r[verify walk.applies-exclusions]
// r[verify metrics.loc]
// r[verify metrics.blank-lines]
// r[verify metrics.functions]
// r[verify metrics.any-count]
// r[verify metrics.imports]
// r[verify metrics.max-cognitive-complexity]
// r[verify metrics.avg-cognitive-complexity]
// r[verify import-graph.imported-by]
// r[verify import-graph.relative-resolution]
// r[verify import-graph.skip-bare-specifiers]
// r[verify output.json-format]
// r[verify output.summary]
// r[verify errors.malformed-files]
// r[verify errors.graceful]
// r[verify metrics.comment-lines]
// r[verify metrics.ts-ignore-count]
// r[verify metrics.ts-expect-error-count]
// r[verify metrics.type-cast-count]
// r[verify metrics.non-null-assertion-count]
// r[verify metrics.function-locs]
// r[verify metrics.export-count]
// r[verify metrics.in-cycle]
// r[verify import-graph.cycle-detection]
// r[verify import-graph.cycle-marking]
// r[verify test-metrics.counting]
// r[verify test-metrics.coverage-breadth]
// r[verify test-metrics.file-detection]

//! End-to-end tests for the codebase-metrics CLI.
//!
//! These tests run the actual binary against the fixture project in
//! `tests/fixtures/sample_project/` and verify the full JSON output.

use assert_cmd::Command;
use serde_json::Value;
use std::path::PathBuf;

fn fixture_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("sample_project")
}

fn run_json() -> Value {
    let output = Command::cargo_bin("varves")
        .unwrap()
        .arg(fixture_path())
        .arg("--json")
        .output()
        .expect("failed to execute");

    assert!(output.status.success(), "stderr: {}", String::from_utf8_lossy(&output.stderr));
    serde_json::from_slice(&output.stdout).expect("invalid JSON output")
}

fn get_file<'a>(json: &'a Value, name: &str) -> &'a Value {
    json["files"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["file"].as_str().unwrap().ends_with(name))
        .unwrap_or_else(|| panic!("file {name} not found in output"))
}

// --- JSON output structure ---

#[test]
fn json_output_has_required_fields() {
    let json = run_json();
    assert!(json["generated_at"].is_string());
    assert!(json["project_root"].is_string());
    assert!(json["file_count"].is_number());
    assert!(json["files"].is_array());
}

#[test]
fn file_count_matches_array_length() {
    let json = run_json();
    let count = json["file_count"].as_u64().unwrap();
    let files = json["files"].as_array().unwrap();
    assert_eq!(count as usize, files.len());
}

// --- File discovery and exclusions ---

#[test]
fn discovers_ts_and_tsx_files() {
    let json = run_json();
    let files: Vec<&str> = json["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["file"].as_str().unwrap())
        .collect();

    // Should include these files
    assert!(files.iter().any(|f| f.ends_with("src/index.ts")));
    assert!(files.iter().any(|f| f.ends_with("src/utils/greet.ts")));
    assert!(files.iter().any(|f| f.ends_with("src/components/Button.tsx")));
    assert!(files.iter().any(|f| f.ends_with("src/utils/math.ts")));
    assert!(files.iter().any(|f| f.ends_with("src/any_heavy.ts")));
}

#[test]
fn excludes_test_files() {
    let json = run_json();
    let files: Vec<&str> = json["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["file"].as_str().unwrap())
        .collect();

    // Should NOT include test files
    assert!(!files.iter().any(|f| f.contains(".test.")));
    assert!(!files.iter().any(|f| f.contains(".spec.")));
    assert!(!files.iter().any(|f| f.contains("__tests__")));
}

#[test]
fn excludes_generated_and_dist() {
    let json = run_json();
    let files: Vec<&str> = json["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["file"].as_str().unwrap())
        .collect();

    assert!(!files.iter().any(|f| f.contains("dist/")));
    assert!(!files.iter().any(|f| f.contains("generated/")));
    assert!(!files.iter().any(|f| f.contains(".generated.")));
    assert!(!files.iter().any(|f| f.contains(".graphql.")));
}

// --- Per-file metrics ---

#[test]
fn loc_is_counted() {
    let json = run_json();
    let index = get_file(&json, "src/index.ts");
    let loc = index["loc"].as_u64().unwrap();
    assert!(loc > 0, "LOC should be positive");
}

#[test]
fn blank_lines_counted() {
    let json = run_json();
    let blank = get_file(&json, "blank_lines.ts");
    let blank_lines = blank["blank_lines"].as_u64().unwrap();
    assert!(blank_lines >= 5, "Expected at least 5 blank lines, got {blank_lines}");
}

#[test]
fn function_count() {
    let json = run_json();
    // greet.ts has: greet (fn decl) + complexGreet (fn decl) = 2
    let greet = get_file(&json, "utils/greet.ts");
    assert_eq!(greet["functions"].as_u64().unwrap(), 2);
}

#[test]
fn any_count() {
    let json = run_json();
    let any_heavy = get_file(&json, "any_heavy.ts");
    let count = any_heavy["any_count"].as_u64().unwrap();
    assert!(count >= 9, "Expected at least 9 any annotations, got {count}");
}

#[test]
fn imports_extracted() {
    let json = run_json();
    let index = get_file(&json, "src/index.ts");
    let imports: Vec<&str> = index["imports"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    assert!(imports.contains(&"./utils/greet"));
    assert!(imports.contains(&"./components/Button"));
}

#[test]
fn cognitive_complexity_for_simple_function() {
    let json = run_json();
    let greet = get_file(&json, "utils/greet.ts");
    // greet() has no control flow: complexity 0
    // complexGreet() has: if(+1) for(+1+1) if(+1+2) else-if(+1) else(+1) = 7
    // max should be > 0
    let max_cc = greet["max_cognitive_complexity"].as_u64().unwrap();
    assert!(max_cc > 0, "Expected non-zero max complexity for greet.ts");
}

#[test]
fn cognitive_complexity_for_deeply_nested() {
    let json = run_json();
    let math = get_file(&json, "utils/math.ts");
    let max_cc = math["max_cognitive_complexity"].as_u64().unwrap();
    // deeplyNested has deep nesting — should have high complexity
    assert!(max_cc >= 10, "Expected high complexity for math.ts, got {max_cc}");
}

#[test]
fn avg_cognitive_complexity_is_mean() {
    let json = run_json();
    let greet = get_file(&json, "utils/greet.ts");
    let avg = greet["avg_cognitive_complexity"].as_f64().unwrap();
    let max = greet["max_cognitive_complexity"].as_u64().unwrap();
    // avg <= max always
    assert!(avg <= max as f64 + 0.001);
    // With 2 functions (one zero, one non-zero), avg should be > 0 and < max
    assert!(avg > 0.0);
}

// --- Import graph ---

#[test]
fn imported_by_populated() {
    let json = run_json();
    let greet = get_file(&json, "utils/greet.ts");
    let imported_by: Vec<&str> = greet["imported_by"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();

    // greet.ts is imported by: index.ts, Button.tsx, and utils/index.ts
    assert!(
        imported_by.iter().any(|f| f.ends_with("src/index.ts")),
        "greet.ts should be imported by index.ts, but imported_by = {imported_by:?}"
    );
}

#[test]
fn imported_by_tsx() {
    let json = run_json();
    let greet = get_file(&json, "utils/greet.ts");
    let imported_by: Vec<&str> = greet["imported_by"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();

    // Button.tsx imports from ../utils/greet
    assert!(
        imported_by.iter().any(|f| f.ends_with("Button.tsx")),
        "greet.ts should be imported by Button.tsx, but imported_by = {imported_by:?}"
    );
}

#[test]
fn bare_specifiers_not_in_import_graph() {
    let json = run_json();
    let files = json["files"].as_array().unwrap();
    for file in files {
        let imported_by = file["imported_by"].as_array().unwrap();
        for importer in imported_by {
            let s = importer.as_str().unwrap();
            // No imported_by entry should be a bare specifier
            assert!(!s.starts_with("react"), "bare specifier found in imported_by");
        }
    }
}

// --- CLI flags ---

#[test]
fn no_json_flag_prints_only_summary() {
    let output = Command::cargo_bin("varves")
        .unwrap()
        .arg(fixture_path())
        .output()
        .expect("failed to execute");

    assert!(output.status.success());
    // stdout should be empty (no --json)
    assert!(output.stdout.is_empty(), "stdout should be empty without --json");
    // stderr should have summary
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("Files analysed:"));
    assert!(stderr.contains("Total LOC:"));
}

#[test]
fn summary_to_stderr_with_json() {
    let output = Command::cargo_bin("varves")
        .unwrap()
        .arg(fixture_path())
        .arg("--json")
        .output()
        .expect("failed to execute");

    assert!(output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("Files analysed:"));
    assert!(stderr.contains("Time elapsed:"));
}

#[test]
fn exclude_flag_filters_additional_files() {
    let output = Command::cargo_bin("varves")
        .unwrap()
        .arg(fixture_path())
        .arg("--json")
        .arg("--exclude")
        .arg("**/any_heavy.*")
        .output()
        .expect("failed to execute");

    assert!(output.status.success());
    let json: Value = serde_json::from_slice(&output.stdout).unwrap();
    let files: Vec<&str> = json["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["file"].as_str().unwrap())
        .collect();
    assert!(!files.iter().any(|f| f.contains("any_heavy")));
}

// --- Error handling ---

#[test]
fn malformed_file_does_not_crash() {
    let tmp = tempfile::TempDir::new().unwrap();
    let root = tmp.path();
    std::fs::write(root.join("bad.ts"), "function {{{{{ if if if").unwrap();
    std::fs::write(root.join("good.ts"), "const x: number = 1;").unwrap();

    let output = Command::cargo_bin("varves")
        .unwrap()
        .arg(root)
        .arg("--json")
        .output()
        .expect("failed to execute");

    assert!(output.status.success(), "tool should not crash on malformed files");
    let json: Value = serde_json::from_slice(&output.stdout).unwrap();
    // Should have at least the good file
    let files = json["files"].as_array().unwrap();
    assert!(
        files.iter().any(|f| f["file"].as_str().unwrap().contains("good.ts")),
        "good.ts should be in output"
    );
    // stderr should contain warning
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("warning"), "should warn about malformed file");
}

#[test]
fn nonexistent_root_fails_gracefully() {
    let output = Command::cargo_bin("varves")
        .unwrap()
        .arg("/nonexistent/path/to/project")
        .output()
        .expect("failed to execute");

    assert!(!output.status.success());
}

// --- File metric fields ---

#[test]
fn every_file_has_all_metric_fields() {
    let json = run_json();
    for file in json["files"].as_array().unwrap() {
        assert!(file["file"].is_string(), "missing file field");
        assert!(file["loc"].is_number(), "missing loc");
        assert!(file["blank_lines"].is_number(), "missing blank_lines");
        assert!(file["functions"].is_number(), "missing functions");
        assert!(file["max_cognitive_complexity"].is_number(), "missing max_cognitive_complexity");
        assert!(file["avg_cognitive_complexity"].is_number(), "missing avg_cognitive_complexity");
        assert!(file["any_count"].is_number(), "missing any_count");
        assert!(file["imports"].is_array(), "missing imports");
        assert!(file["imported_by"].is_array(), "missing imported_by");
        assert!(file["comment_lines"].is_number(), "missing comment_lines");
        assert!(file["ts_ignore_count"].is_number(), "missing ts_ignore_count");
        assert!(file["ts_expect_error_count"].is_number(), "missing ts_expect_error_count");
        assert!(file["type_cast_count"].is_number(), "missing type_cast_count");
        assert!(file["non_null_assertion_count"].is_number(), "missing non_null_assertion_count");
        assert!(file["function_locs"].is_array(), "missing function_locs");
        assert!(file["export_count"].is_number(), "missing export_count");
        assert!(file["in_cycle"].is_boolean(), "missing in_cycle");
    }
}

// --- Type safety fields ---

#[test]
fn type_safety_fields_present() {
    let json = run_json();
    let tu = get_file(&json, "type_unsafe.ts");
    assert_eq!(tu["ts_ignore_count"].as_u64().unwrap(), 1);
    assert_eq!(tu["ts_expect_error_count"].as_u64().unwrap(), 1);
    // `(1 as any) as string` = 2 casts
    assert_eq!(tu["type_cast_count"].as_u64().unwrap(), 2);
    // `document.getElementById("app")!.textContent` = 1 non-null assertion
    assert_eq!(tu["non_null_assertion_count"].as_u64().unwrap(), 1);
}

// --- Comment lines ---

#[test]
fn comment_lines_field_present() {
    let json = run_json();
    let cm = get_file(&json, "commented.ts");
    // 1 line comment + 1 single-line block + 4 lines multi-line block = 6
    let comment_lines = cm["comment_lines"].as_u64().unwrap();
    assert_eq!(comment_lines, 6, "expected 6 comment lines, got {comment_lines}");
}

// --- Orphan detection ---

#[test]
fn orphan_detection() {
    let json = run_json();
    let files = json["files"].as_array().unwrap();
    // At least one file should have empty imported_by (an orphan candidate)
    let has_orphan = files.iter().any(|f| {
        let imported_by = f["imported_by"].as_array().unwrap();
        imported_by.is_empty()
    });
    assert!(has_orphan, "expected at least one file with empty imported_by");
}

// --- Test file metrics ---

#[test]
fn scan_includes_test_files() {
    let json = run_json();
    let test_files = json["test_files"].as_array()
        .expect("test_files should be present in scan output");
    assert!(!test_files.is_empty(), "should find test files in fixture project");

    // Should include our known test files.
    let names: Vec<&str> = test_files.iter()
        .map(|f| f["file"].as_str().unwrap())
        .collect();
    assert!(names.iter().any(|n| n.contains("index.test.ts")), "should find index.test.ts");
    assert!(names.iter().any(|n| n.contains("greet.test.ts")), "should find greet.test.ts");
    assert!(names.iter().any(|n| n.contains("index.spec.ts")), "should find index.spec.ts");
}

#[test]
fn test_files_have_expected_fields() {
    let json = run_json();
    let test_files = json["test_files"].as_array().unwrap();
    for tf in test_files {
        assert!(tf["file"].is_string(), "missing file field");
        assert!(tf["loc"].is_number(), "missing loc");
        assert!(tf["blank_lines"].is_number(), "missing blank_lines");
        assert!(tf["test_count"].is_number(), "missing test_count");
        assert!(tf["describe_count"].is_number(), "missing describe_count");
        assert!(tf["expect_count"].is_number(), "missing expect_count");
        assert!(tf["assert_count"].is_number(), "missing assert_count");
        assert!(tf["mock_count"].is_number(), "missing mock_count");
    }
}

#[test]
fn test_file_metrics_are_correct() {
    let json = run_json();
    let test_files = json["test_files"].as_array().unwrap();

    // index.test.ts: 2 tests (it + test), 1 describe, 2 expects, 1 mock (jest.mock)
    let index_test = test_files.iter()
        .find(|f| f["file"].as_str().unwrap().ends_with("index.test.ts"))
        .expect("should find index.test.ts");
    assert_eq!(index_test["test_count"].as_u64().unwrap(), 2);
    assert_eq!(index_test["describe_count"].as_u64().unwrap(), 1);
    assert_eq!(index_test["expect_count"].as_u64().unwrap(), 2);
    assert_eq!(index_test["mock_count"].as_u64().unwrap(), 1);

    // greet.test.ts: 3 tests (2 it + 1 test), 1 describe, 3 expects, 0 mocks
    let greet_test = test_files.iter()
        .find(|f| f["file"].as_str().unwrap().ends_with("greet.test.ts"))
        .expect("should find greet.test.ts");
    assert_eq!(greet_test["test_count"].as_u64().unwrap(), 3);
    assert_eq!(greet_test["describe_count"].as_u64().unwrap(), 1);
    assert_eq!(greet_test["expect_count"].as_u64().unwrap(), 3);
    assert_eq!(greet_test["mock_count"].as_u64().unwrap(), 0);

    // index.spec.ts: 1 test (it), 1 describe, 1 expect, 1 mock (vi.mock)
    let spec_test = test_files.iter()
        .find(|f| f["file"].as_str().unwrap().ends_with("index.spec.ts"))
        .expect("should find index.spec.ts");
    assert_eq!(spec_test["test_count"].as_u64().unwrap(), 1);
    assert_eq!(spec_test["describe_count"].as_u64().unwrap(), 1);
    assert_eq!(spec_test["expect_count"].as_u64().unwrap(), 1);
    assert_eq!(spec_test["mock_count"].as_u64().unwrap(), 1);
}

#[test]
fn test_files_not_in_source_files() {
    let json = run_json();
    let source_files: Vec<&str> = json["files"].as_array().unwrap()
        .iter()
        .map(|f| f["file"].as_str().unwrap())
        .collect();
    let test_files: Vec<&str> = json["test_files"].as_array().unwrap()
        .iter()
        .map(|f| f["file"].as_str().unwrap())
        .collect();

    for tf in &test_files {
        assert!(!source_files.contains(tf), "test file {tf} should not appear in source files");
    }
}

// --- Function size metrics ---

#[test]
fn function_locs_present() {
    let json = run_json();
    let math = get_file(&json, "utils/math.ts");
    let locs = math["function_locs"].as_array()
        .expect("function_locs should be an array");
    assert!(!locs.is_empty(), "math.ts has functions, so function_locs should be non-empty");
}

#[test]
fn function_locs_empty_for_no_functions() {
    let json = run_json();
    let blank = get_file(&json, "blank_lines.ts");
    let locs = blank["function_locs"].as_array()
        .expect("function_locs should be an array");
    // blank_lines.ts has no functions
    assert!(locs.is_empty(), "blank_lines.ts has no functions");
}

// --- External dependencies ---

#[test]
fn external_imports_detected() {
    let json = run_json();
    let ext = get_file(&json, "with_externals.ts");
    let imports: Vec<&str> = ext["imports"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    // Should have both relative and external imports
    assert!(imports.contains(&"react"));
    assert!(imports.contains(&"lodash"));
    assert!(imports.contains(&"path"));
    assert!(imports.contains(&"./utils/greet"));
}

#[test]
fn export_count_present() {
    let json = run_json();
    let exports_heavy = get_file(&json, "exports_heavy.ts");
    // 4 named exports + 1 default export = 5
    assert_eq!(exports_heavy["export_count"].as_u64().unwrap(), 5);
}

#[test]
fn cycle_detection() {
    let json = run_json();
    let cycle_a = get_file(&json, "cycle_a.ts");
    let cycle_b = get_file(&json, "cycle_b.ts");
    assert!(cycle_a["in_cycle"].as_bool().unwrap());
    assert!(cycle_b["in_cycle"].as_bool().unwrap());

    // The cycles array should contain the cycle group.
    let cycles = json["cycles"].as_array().unwrap();
    assert!(!cycles.is_empty());

    let cycle_files: Vec<&str> = cycles
        .iter()
        .flat_map(|c| c["files"].as_array().unwrap())
        .map(|v| v.as_str().unwrap())
        .collect();
    assert!(cycle_files.iter().any(|f| f.contains("cycle_a.ts")));
    assert!(cycle_files.iter().any(|f| f.contains("cycle_b.ts")));
}

#[test]
fn non_cyclic_files_not_in_cycle() {
    let json = run_json();
    let utils = get_file(&json, "utils/greet.ts");
    assert!(!utils["in_cycle"].as_bool().unwrap());
}
