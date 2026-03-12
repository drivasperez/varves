// r[impl walk.ts-files]
// r[impl walk.respects-gitignore]
// r[impl walk.applies-exclusions]
// r[impl cli.default-exclusions]
use std::path::{Path, PathBuf};

use anyhow::Result;
use globset::{Glob, GlobSet, GlobSetBuilder};
use ignore::WalkBuilder;

/// Default exclusion patterns baked into the tool.
pub const DEFAULT_EXCLUSIONS: &[&str] = &[
    "**/*.test.ts",
    "**/*.test.tsx",
    "**/*.spec.ts",
    "**/*.spec.tsx",
    "**/__tests__/**",
    "**/*.generated.ts",
    "**/*.generated.tsx",
    "**/generated/**",
    "**/node_modules/**",
    "**/dist/**",
    "**/build/**",
    "**/*.graphql.ts",
    "**/*.graphql.tsx",
];

/// Build a `GlobSet` from the default exclusions plus any user-supplied patterns.
pub fn build_exclusion_set(extra_excludes: &[String]) -> Result<GlobSet> {
    let mut builder = GlobSetBuilder::new();
    for pattern in DEFAULT_EXCLUSIONS {
        builder.add(Glob::new(pattern)?);
    }
    for pattern in extra_excludes {
        builder.add(Glob::new(pattern)?);
    }
    Ok(builder.build()?)
}

/// Discover all `.ts` and `.tsx` files under `root`, respecting `.gitignore`
/// and filtering out files matching default or user-supplied exclusion globs.
///
/// Returns paths relative to `root`.
pub fn discover_files(root: &Path, extra_excludes: &[String]) -> Result<Vec<PathBuf>> {
    let exclusions = build_exclusion_set(extra_excludes)?;
    let mut files = Vec::new();

    for entry in WalkBuilder::new(root).hidden(false).build() {
        let entry = entry?;
        let path = entry.path();

        // Only .ts and .tsx files
        let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
        if ext != "ts" && ext != "tsx" {
            continue;
        }

        // Make path relative to root for exclusion matching and output
        let rel = path.strip_prefix(root).unwrap_or(path);

        if exclusions.is_match(rel) {
            continue;
        }

        files.push(rel.to_path_buf());
    }

    files.sort();
    Ok(files)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::TempDir;

    fn create_file(dir: &Path, rel_path: &str) {
        let full = dir.join(rel_path);
        if let Some(parent) = full.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(&full, "// placeholder").unwrap();
    }

    #[test]
    fn discovers_ts_and_tsx_files() {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path();
        create_file(root, "src/index.ts");
        create_file(root, "src/App.tsx");
        create_file(root, "src/styles.css");
        create_file(root, "README.md");

        let files = discover_files(root, &[]).unwrap();
        let names: Vec<&str> = files.iter().map(|p| p.to_str().unwrap()).collect();
        assert!(names.contains(&"src/App.tsx"));
        assert!(names.contains(&"src/index.ts"));
        assert!(!names.contains(&"src/styles.css"));
        assert!(!names.contains(&"README.md"));
    }

    #[test]
    fn excludes_test_files() {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path();
        create_file(root, "src/index.ts");
        create_file(root, "src/index.test.ts");
        create_file(root, "src/index.spec.tsx");
        create_file(root, "src/__tests__/helper.ts");

        let files = discover_files(root, &[]).unwrap();
        let names: Vec<&str> = files.iter().map(|p| p.to_str().unwrap()).collect();
        assert!(names.contains(&"src/index.ts"));
        assert!(!names.contains(&"src/index.test.ts"));
        assert!(!names.contains(&"src/index.spec.tsx"));
        assert!(!names.contains(&"src/__tests__/helper.ts"));
    }

    #[test]
    fn excludes_generated_and_dist() {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path();
        create_file(root, "src/real.ts");
        create_file(root, "src/schema.generated.ts");
        create_file(root, "generated/output.ts");
        create_file(root, "dist/bundle.ts");
        create_file(root, "build/out.ts");
        create_file(root, "node_modules/pkg/index.ts");

        let files = discover_files(root, &[]).unwrap();
        let names: Vec<&str> = files.iter().map(|p| p.to_str().unwrap()).collect();
        assert!(names.contains(&"src/real.ts"));
        assert!(!names.contains(&"src/schema.generated.ts"));
        assert!(!names.contains(&"generated/output.ts"));
        assert!(!names.contains(&"dist/bundle.ts"));
        assert!(!names.contains(&"build/out.ts"));
        assert!(!names.contains(&"node_modules/pkg/index.ts"));
    }

    #[test]
    fn applies_extra_excludes() {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path();
        create_file(root, "src/index.ts");
        create_file(root, "src/legacy.ts");

        let files = discover_files(root, &["**/legacy.*".to_string()]).unwrap();
        let names: Vec<&str> = files.iter().map(|p| p.to_str().unwrap()).collect();
        assert!(names.contains(&"src/index.ts"));
        assert!(!names.contains(&"src/legacy.ts"));
    }

    #[test]
    fn respects_gitignore() {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path();
        // The `ignore` crate needs a git repo to respect .gitignore.
        std::process::Command::new("git")
            .args(["init"])
            .current_dir(root)
            .output()
            .unwrap();
        fs::write(root.join(".gitignore"), "ignored_dir/\n").unwrap();
        create_file(root, "src/index.ts");
        create_file(root, "ignored_dir/secret.ts");

        let files = discover_files(root, &[]).unwrap();
        let names: Vec<&str> = files.iter().map(|p| p.to_str().unwrap()).collect();
        assert!(names.contains(&"src/index.ts"));
        assert!(!names.contains(&"ignored_dir/secret.ts"));
    }
}
