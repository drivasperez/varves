// r[impl import-graph.imported-by]
// r[impl import-graph.relative-resolution]
// r[impl import-graph.skip-bare-specifiers]

//! Second-pass import resolution.
//!
//! After all files have been parsed, this module resolves relative import
//! specifiers to actual files in the project, building an `imported_by` map.
//! Bare specifiers (npm packages) are skipped.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use crate::types::FileMetrics;

/// Resolve relative imports across all files and populate `imported_by` fields.
///
/// For each file, its `imports` are checked: if a specifier starts with `./` or `../`,
/// we resolve it relative to the importing file's directory and try `.ts` / `.tsx`
/// extensions. If the resolved path matches a known file, we record the relationship.
pub fn resolve_import_graph(files: &mut [FileMetrics], known_files: &HashSet<String>) {
    // Build a map: file path → list of files that import it.
    let mut imported_by_map: HashMap<String, Vec<String>> = HashMap::new();

    for file in files.iter() {
        for specifier in &file.imports {
            if !is_relative_specifier(specifier) {
                continue;
            }

            let importer_dir = Path::new(&file.file)
                .parent()
                .unwrap_or(Path::new(""));

            if let Some(resolved) = resolve_relative(importer_dir, specifier, known_files) {
                imported_by_map
                    .entry(resolved)
                    .or_default()
                    .push(file.file.clone());
            }
        }
    }

    // Apply the map to each file.
    for file in files.iter_mut() {
        if let Some(importers) = imported_by_map.remove(&file.file) {
            file.imported_by = importers;
        }
    }
}

/// Check if a specifier is a relative path (starts with `./` or `../`).
fn is_relative_specifier(specifier: &str) -> bool {
    specifier.starts_with("./") || specifier.starts_with("../")
}

/// Resolve a relative import specifier to a known file path.
///
/// Tries the specifier as-is first, then with `.ts` and `.tsx` extensions,
/// then as a directory with `index.ts` / `index.tsx`.
fn resolve_relative(
    importer_dir: &Path,
    specifier: &str,
    known_files: &HashSet<String>,
) -> Option<String> {
    let raw = importer_dir.join(specifier);
    let normalised = normalise_path(&raw);

    // Try exact match first (specifier already has extension).
    if known_files.contains(&normalised) {
        return Some(normalised);
    }

    // Try .ts and .tsx extensions.
    for ext in &["ts", "tsx"] {
        let with_ext = format!("{normalised}.{ext}");
        if known_files.contains(&with_ext) {
            return Some(with_ext);
        }
    }

    // Try as directory with index file.
    for ext in &["ts", "tsx"] {
        let candidate = if normalised.is_empty() {
            format!("index.{ext}")
        } else {
            format!("{normalised}/index.{ext}")
        };
        if known_files.contains(&candidate) {
            return Some(candidate);
        }
    }

    None
}

/// Normalise a path by resolving `.` and `..` components without touching the filesystem.
/// Returns a forward-slash separated string suitable for comparison with relative file paths.
fn normalise_path(path: &Path) -> String {
    let mut components = Vec::new();
    for comp in path.components() {
        match comp {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                components.pop();
            }
            std::path::Component::Normal(s) => {
                components.push(s.to_string_lossy().into_owned());
            }
            _ => {}
        }
    }
    let joined: PathBuf = components.iter().collect();
    joined.to_string_lossy().into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_file(path: &str, imports: Vec<&str>) -> FileMetrics {
        FileMetrics {
            file: path.to_string(),
            loc: 0,
            blank_lines: 0,
            functions: 0,
            max_cognitive_complexity: 0,
            avg_cognitive_complexity: 0.0,
            any_count: 0,
            imports: imports.into_iter().map(String::from).collect(),
            imported_by: Vec::new(),
            comment_lines: 0,
            ts_ignore_count: 0,
            ts_expect_error_count: 0,
            type_cast_count: 0,
            non_null_assertion_count: 0,
            function_locs: Vec::new(),
        }
    }

    #[test]
    fn resolves_relative_import_with_extension() {
        let mut files = vec![
            make_file("src/index.ts", vec!["./utils"]),
            make_file("src/utils.ts", vec![]),
        ];
        let known: HashSet<String> = files.iter().map(|f| f.file.clone()).collect();
        resolve_import_graph(&mut files, &known);

        assert_eq!(files[1].imported_by, vec!["src/index.ts"]);
    }

    #[test]
    fn resolves_parent_directory_import() {
        let mut files = vec![
            make_file("src/components/Button.tsx", vec!["../utils"]),
            make_file("src/utils.ts", vec![]),
        ];
        let known: HashSet<String> = files.iter().map(|f| f.file.clone()).collect();
        resolve_import_graph(&mut files, &known);

        assert_eq!(files[1].imported_by, vec!["src/components/Button.tsx"]);
    }

    #[test]
    fn resolves_index_file() {
        let mut files = vec![
            make_file("src/app.ts", vec!["./components"]),
            make_file("src/components/index.ts", vec![]),
        ];
        let known: HashSet<String> = files.iter().map(|f| f.file.clone()).collect();
        resolve_import_graph(&mut files, &known);

        assert_eq!(files[1].imported_by, vec!["src/app.ts"]);
    }

    #[test]
    fn skips_bare_specifiers() {
        let mut files = vec![
            make_file("src/index.ts", vec!["react", "@types/node", "lodash/fp"]),
        ];
        let known: HashSet<String> = files.iter().map(|f| f.file.clone()).collect();
        resolve_import_graph(&mut files, &known);

        // No imported_by entries should be created for bare specifiers.
        assert!(files[0].imported_by.is_empty());
    }

    #[test]
    fn bidirectional_imports() {
        let mut files = vec![
            make_file("src/a.ts", vec!["./b"]),
            make_file("src/b.ts", vec!["./a"]),
        ];
        let known: HashSet<String> = files.iter().map(|f| f.file.clone()).collect();
        resolve_import_graph(&mut files, &known);

        assert_eq!(files[0].imported_by, vec!["src/b.ts"]);
        assert_eq!(files[1].imported_by, vec!["src/a.ts"]);
    }

    #[test]
    fn tsx_extension_resolution() {
        let mut files = vec![
            make_file("src/app.ts", vec!["./Button"]),
            make_file("src/Button.tsx", vec![]),
        ];
        let known: HashSet<String> = files.iter().map(|f| f.file.clone()).collect();
        resolve_import_graph(&mut files, &known);

        assert_eq!(files[1].imported_by, vec!["src/app.ts"]);
    }

    #[test]
    fn import_with_explicit_extension() {
        let mut files = vec![
            make_file("src/app.ts", vec!["./utils.ts"]),
            make_file("src/utils.ts", vec![]),
        ];
        let known: HashSet<String> = files.iter().map(|f| f.file.clone()).collect();
        resolve_import_graph(&mut files, &known);

        assert_eq!(files[1].imported_by, vec!["src/app.ts"]);
    }
}
