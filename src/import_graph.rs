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

use crate::types::{CycleGroup, FileMetrics};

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

// r[impl import-graph.cycle-detection]
// r[impl import-graph.cycle-marking]
/// Detect circular dependencies using Tarjan's SCC algorithm.
///
/// Returns groups of files that form cycles (strongly connected components
/// of size >= 2). Also sets `in_cycle = true` on each file that participates
/// in at least one cycle.
pub fn detect_cycles(files: &mut [FileMetrics]) -> Vec<CycleGroup> {
    // Build adjacency list from resolved imports.
    let file_to_idx: HashMap<&str, usize> = files
        .iter()
        .enumerate()
        .map(|(i, f)| (f.file.as_str(), i))
        .collect();

    let n = files.len();
    let mut adj: Vec<Vec<usize>> = vec![Vec::new(); n];
    // Build edges from imported_by: if A.file ∈ B.imported_by, then A→B.
    for (target_idx, file) in files.iter().enumerate() {
        for importer in &file.imported_by {
            if let Some(&source_idx) = file_to_idx.get(importer.as_str()) {
                adj[source_idx].push(target_idx);
            }
        }
    }

    // Tarjan's SCC.
    let sccs = tarjan_scc(n, &adj);

    // Filter to SCCs of size >= 2 (actual cycles).
    let mut cycles = Vec::new();
    for scc in sccs {
        if scc.len() >= 2 {
            let mut group_files: Vec<String> = scc
                .iter()
                .map(|&i| files[i].file.clone())
                .collect();
            group_files.sort();
            for &i in &scc {
                files[i].in_cycle = true;
            }
            cycles.push(CycleGroup { files: group_files });
        }
    }

    cycles
}

/// Tarjan's strongly connected components algorithm.
///
/// Returns SCCs in reverse topological order.
fn tarjan_scc(n: usize, adj: &[Vec<usize>]) -> Vec<Vec<usize>> {
    struct State {
        index_counter: usize,
        stack: Vec<usize>,
        on_stack: Vec<bool>,
        index: Vec<Option<usize>>,
        lowlink: Vec<usize>,
        result: Vec<Vec<usize>>,
    }

    fn strongconnect(v: usize, adj: &[Vec<usize>], state: &mut State) {
        state.index[v] = Some(state.index_counter);
        state.lowlink[v] = state.index_counter;
        state.index_counter += 1;
        state.stack.push(v);
        state.on_stack[v] = true;

        for &w in &adj[v] {
            if state.index[w].is_none() {
                strongconnect(w, adj, state);
                state.lowlink[v] = state.lowlink[v].min(state.lowlink[w]);
            } else if state.on_stack[w] {
                state.lowlink[v] = state.lowlink[v].min(state.index[w].unwrap());
            }
        }

        if state.lowlink[v] == state.index[v].unwrap() {
            let mut scc = Vec::new();
            loop {
                let w = state.stack.pop().unwrap();
                state.on_stack[w] = false;
                scc.push(w);
                if w == v {
                    break;
                }
            }
            state.result.push(scc);
        }
    }

    let mut state = State {
        index_counter: 0,
        stack: Vec::new(),
        on_stack: vec![false; n],
        index: vec![None; n],
        lowlink: vec![0; n],
        result: Vec::new(),
    };

    for v in 0..n {
        if state.index[v].is_none() {
            strongconnect(v, adj, &mut state);
        }
    }

    state.result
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

// r[impl import-graph.depth-computation]
// r[impl import-graph.depth-cycle-handling]
// r[impl import-graph.depth-output]
/// Compute the maximum and mean transitive import chain depth across all files.
///
/// `depth(f) = 0` if f has no resolved imports, otherwise `1 + max(depth(imports))`.
/// Cycles are broken by returning 0 when a node is revisited during DFS.
/// Returns `(max_depth, mean_depth)`.
pub fn compute_import_depths(files: &[FileMetrics]) -> (usize, f64) {
    if files.is_empty() {
        return (0, 0.0);
    }

    let file_to_idx: HashMap<&str, usize> = files
        .iter()
        .enumerate()
        .map(|(i, f)| (f.file.as_str(), i))
        .collect();

    // Build adjacency: file → its resolved imports (edges to targets that exist in file set).
    let n = files.len();
    let known: HashSet<String> = file_to_idx.keys().map(|&s| s.to_string()).collect();
    let mut adj: Vec<Vec<usize>> = vec![Vec::new(); n];
    for (i, file) in files.iter().enumerate() {
        for specifier in &file.imports {
            if !is_relative_specifier(specifier) {
                continue;
            }
            let importer_dir = Path::new(&file.file)
                .parent()
                .unwrap_or(Path::new(""));
            if let Some(resolved) = resolve_relative(importer_dir, specifier, &known) {
                if let Some(&target_idx) = file_to_idx.get(resolved.as_str()) {
                    adj[i].push(target_idx);
                }
            }
        }
    }

    #[derive(Clone, Copy, PartialEq)]
    enum State {
        Unvisited,
        Visiting,
        Done,
    }

    let mut depths: Vec<usize> = vec![0; n];
    let mut states: Vec<State> = vec![State::Unvisited; n];

    fn dfs(
        node: usize,
        adj: &[Vec<usize>],
        depths: &mut [usize],
        states: &mut [State],
    ) -> usize {
        if states[node] == State::Done {
            return depths[node];
        }
        if states[node] == State::Visiting {
            // Cycle detected — break it.
            return 0;
        }
        states[node] = State::Visiting;
        let mut max_child = 0;
        let neighbors: Vec<usize> = adj[node].clone();
        for &target in &neighbors {
            let child_depth = dfs(target, adj, depths, states);
            max_child = max_child.max(child_depth);
        }
        let depth = if adj[node].is_empty() { 0 } else { 1 + max_child };
        depths[node] = depth;
        states[node] = State::Done;
        depth
    }

    for i in 0..n {
        if states[i] == State::Unvisited {
            dfs(i, &adj, &mut depths, &mut states);
        }
    }

    let max_depth = depths.iter().copied().max().unwrap_or(0);
    let mean_depth = if n > 0 {
        depths.iter().sum::<usize>() as f64 / n as f64
    } else {
        0.0
    };

    (max_depth, mean_depth)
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
            export_count: 0,
            in_cycle: false,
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

    // r[verify import-graph.cycle-detection]
    #[test]
    fn detect_simple_cycle() {
        let mut files = vec![
            make_file("src/a.ts", vec!["./b"]),
            make_file("src/b.ts", vec!["./a"]),
        ];
        let known: HashSet<String> = files.iter().map(|f| f.file.clone()).collect();
        resolve_import_graph(&mut files, &known);
        let cycles = detect_cycles(&mut files);

        assert_eq!(cycles.len(), 1);
        assert_eq!(cycles[0].files, vec!["src/a.ts", "src/b.ts"]);
        assert!(files[0].in_cycle);
        assert!(files[1].in_cycle);
    }

    // r[verify import-graph.cycle-detection]
    #[test]
    fn no_cycle_in_dag() {
        let mut files = vec![
            make_file("src/a.ts", vec!["./b"]),
            make_file("src/b.ts", vec!["./c"]),
            make_file("src/c.ts", vec![]),
        ];
        let known: HashSet<String> = files.iter().map(|f| f.file.clone()).collect();
        resolve_import_graph(&mut files, &known);
        let cycles = detect_cycles(&mut files);

        assert!(cycles.is_empty());
        assert!(!files[0].in_cycle);
        assert!(!files[1].in_cycle);
        assert!(!files[2].in_cycle);
    }

    // r[verify import-graph.cycle-detection]
    // r[verify import-graph.cycle-marking]
    #[test]
    fn three_node_cycle() {
        let mut files = vec![
            make_file("src/a.ts", vec!["./b"]),
            make_file("src/b.ts", vec!["./c"]),
            make_file("src/c.ts", vec!["./a"]),
        ];
        let known: HashSet<String> = files.iter().map(|f| f.file.clone()).collect();
        resolve_import_graph(&mut files, &known);
        let cycles = detect_cycles(&mut files);

        assert_eq!(cycles.len(), 1);
        assert_eq!(cycles[0].files, vec!["src/a.ts", "src/b.ts", "src/c.ts"]);
    }

    // ── Import depth tests ───────────────────────────────────────────

    // r[verify import-graph.depth-computation]
    #[test]
    fn depth_no_imports() {
        let files = vec![
            make_file("src/a.ts", vec![]),
            make_file("src/b.ts", vec![]),
        ];
        let (max_d, avg_d) = compute_import_depths(&files);
        assert_eq!(max_d, 0);
        assert!((avg_d - 0.0).abs() < 1e-10);
    }

    // r[verify import-graph.depth-computation]
    // r[verify import-graph.depth-output]
    #[test]
    fn depth_linear_chain() {
        // A → B → C: depths are A=2, B=1, C=0 → max=2, mean=1.0
        let mut files = vec![
            make_file("src/a.ts", vec!["./b"]),
            make_file("src/b.ts", vec!["./c"]),
            make_file("src/c.ts", vec![]),
        ];
        let known: HashSet<String> = files.iter().map(|f| f.file.clone()).collect();
        resolve_import_graph(&mut files, &known);
        let (max_d, avg_d) = compute_import_depths(&files);
        assert_eq!(max_d, 2);
        assert!((avg_d - 1.0).abs() < 1e-10);
    }

    // r[verify import-graph.depth-cycle-handling]
    #[test]
    fn depth_with_cycle() {
        // A ↔ B: cycle should be handled gracefully without infinite recursion
        let mut files = vec![
            make_file("src/a.ts", vec!["./b"]),
            make_file("src/b.ts", vec!["./a"]),
        ];
        let known: HashSet<String> = files.iter().map(|f| f.file.clone()).collect();
        resolve_import_graph(&mut files, &known);
        let (max_d, _avg_d) = compute_import_depths(&files);
        // Should not panic; exact values depend on traversal order
        assert!(max_d <= 2);
    }

    // r[verify import-graph.depth-computation]
    #[test]
    fn depth_diamond() {
        // A→{B,C}, B→D, C→D: A=2, B=1, C=1, D=0 → max=2, mean=1.0
        let mut files = vec![
            make_file("src/a.ts", vec!["./b", "./c"]),
            make_file("src/b.ts", vec!["./d"]),
            make_file("src/c.ts", vec!["./d"]),
            make_file("src/d.ts", vec![]),
        ];
        let known: HashSet<String> = files.iter().map(|f| f.file.clone()).collect();
        resolve_import_graph(&mut files, &known);
        let (max_d, avg_d) = compute_import_depths(&files);
        assert_eq!(max_d, 2);
        assert!((avg_d - 1.0).abs() < 1e-10);
    }

    // r[verify import-graph.depth-computation]
    #[test]
    fn depth_empty() {
        let (max_d, avg_d) = compute_import_depths(&[]);
        assert_eq!(max_d, 0);
        assert!((avg_d - 0.0).abs() < 1e-10);
    }

    // r[verify import-graph.cycle-detection]
    #[test]
    fn multiple_independent_cycles() {
        let mut files = vec![
            make_file("src/a.ts", vec!["./b"]),
            make_file("src/b.ts", vec!["./a"]),
            make_file("src/x.ts", vec!["./y"]),
            make_file("src/y.ts", vec!["./x"]),
            make_file("src/standalone.ts", vec![]),
        ];
        let known: HashSet<String> = files.iter().map(|f| f.file.clone()).collect();
        resolve_import_graph(&mut files, &known);
        let cycles = detect_cycles(&mut files);

        assert_eq!(cycles.len(), 2);
        assert!(!files[4].in_cycle); // standalone not in cycle
    }
}
