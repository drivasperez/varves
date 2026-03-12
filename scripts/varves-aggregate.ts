#!/usr/bin/env npx tsx
/**
 * varves-aggregate.ts
 *
 * Reads per-month snapshot JSON files produced by varves-harness.sh,
 * optionally joins with churn data from `varves churn`, computes
 * aggregated time-series metrics (including hotspot analysis, trend
 * analysis, bootstrap CIs, and group-level decomposition), and outputs
 * a single JSON object suitable for the varves visualisation page.
 *
 * Usage:
 *   npx tsx scripts/varves-aggregate.ts --snapshots-dir ./varves-snapshots
 *   npx tsx scripts/varves-aggregate.ts --snapshots-dir ./varves-snapshots --churn churn.json
 *   npx tsx scripts/varves-aggregate.ts --snapshots-dir ./varves-snapshots --group-by 2
 *   npx tsx scripts/varves-aggregate.ts --snapshots-dir ./varves-snapshots --embed vis/index.html
 */

import { readFileSync, writeFileSync, readdirSync, existsSync } from "fs";
import { join, resolve } from "path";

// ---------------------------------------------------------------------------
// Types — input snapshots (from varves --json + harness augmentation)
// ---------------------------------------------------------------------------

interface FileEntry {
  file: string;
  loc: number;
  blank_lines: number;
  functions: number;
  max_cognitive_complexity: number;
  avg_cognitive_complexity: number;
  any_count: number;
  imports: string[];
  imported_by: string[];
}

interface Snapshot {
  generated_at: string;
  project_root: string;
  file_count: number;
  files: FileEntry[];
  commit: string;
  month: string;
  error?: string;
}

interface EventAnnotation {
  date: string;
  label: string;
  type?: string;
  color?: string;
}

// ---------------------------------------------------------------------------
// Types — churn input (from varves churn)
// ---------------------------------------------------------------------------

interface ChurnFileEntry {
  file: string;
  commits: number;
  lines_added: number;
  lines_removed: number;
  distinct_authors: number;
}

interface ChurnInterval {
  month: string;
  start_commit: string | null;
  end_commit: string | null;
  total_commits: number;
  files: ChurnFileEntry[];
}

interface ChurnReport {
  generated_at: string;
  repo: string;
  branch: string;
  intervals: ChurnInterval[];
}

// ---------------------------------------------------------------------------
// Types — aggregated output
// ---------------------------------------------------------------------------

interface HotspotEntry {
  file: string;
  commits: number;
  lines_added: number;
  lines_removed: number;
  distinct_authors: number;
  max_cognitive_complexity: number;
  hotspot_score: number;
}

interface HotspotSummary {
  mean_hotspot_score: number;
  median_hotspot_score: number;
  p90_hotspot_score: number;
}

interface ConfidenceInterval {
  lower: number;
  upper: number;
}

interface MonthAggregate {
  month: string;
  commit: string;
  file_count: number;
  total_loc: number;
  total_blank_lines: number;
  total_functions: number;
  total_any_count: number;
  any_per_kloc: number;
  complexity_median: number;
  complexity_p90: number;
  complexity_p99: number;
  complexity_mean: number;
  avg_imports_per_file: number;
  avg_imported_by_per_file: number;
  new_files: number | null;
  removed_files: number | null;
  surviving_files: number | null;
  churn_ratio: number | null;
  // Churn fields (null when no churn data)
  total_commits: number | null;
  files_changed: number | null;
  total_lines_added: number | null;
  total_lines_removed: number | null;
  change_volume: number | null;
  // Hotspot fields (null when no churn data)
  top_hotspots: HotspotEntry[] | null;
  hotspot_summary: HotspotSummary | null;
  // Top 10 files by max cognitive complexity
  top_complex_files: TopComplexFile[];
  // Leaderboard tracking
  leaderboard_newcomers: LeaderboardNewcomer[];
  leaderboard_departures: LeaderboardDeparture[];
  // Rolling averages (populated in post-processing)
  rolling_avg: Record<string, number | null>;
  // Bootstrap 95% CIs on summary statistics
  ci: Record<string, ConfidenceInterval | null>;
}

interface TopComplexFile {
  file: string;
  max_cognitive_complexity: number;
  avg_cognitive_complexity: number;
  loc: number;
  functions: number;
  any_count: number;
}

interface LeaderboardHistoryEntry {
  month: string;
  rank: number;
  complexity: number;
}

interface LeaderboardEntry {
  file: string;
  first_appeared: string;
  last_appeared: string;
  months_in_top_10: number;
  peak_rank: number;
  current_rank: number | null;
  current_complexity: number | null;
  history: LeaderboardHistoryEntry[];
}

interface LeaderboardNewcomer {
  file: string;
  complexity: number;
  rank: number;
}

type DepartureReason = "deleted" | "refactored" | "displaced";

interface LeaderboardDeparture {
  file: string;
  complexity: number;
  reason: DepartureReason;
}

interface PersistentHotspot {
  file: string;
  months_in_top_20: number;
  total_commits: number;
  avg_complexity: number;
  peak_hotspot_score: number;
}

interface HistogramBin {
  bin_start: number;
  bin_end: number;
  count: number;
}

interface TrendLine {
  slope: number;
  ci_lower: number;
  ci_upper: number;
  r_squared: number;
}

interface SegmentTrend {
  segment: string;
  from_month: string;
  to_month: string;
  slope: number;
  ci_lower: number;
  ci_upper: number;
  r_squared: number;
  n: number;
}

interface EffectSizeEntry {
  label: string;
  cohens_d: number;
  n_before: number;
  n_after: number;
}

interface GroupMonthAggregate {
  month: string;
  file_count: number;
  total_loc: number;
  complexity_median: number;
  complexity_p90: number;
  complexity_mean: number;
  any_per_kloc: number;
  avg_imports_per_file: number;
}

interface GroupData {
  group: string;
  file_count: number;
  months: GroupMonthAggregate[];
  trends: Record<string, TrendLine>;
}

interface SimpsonsParadoxWarning {
  metric: string;
  overall_direction: string;
  group_directions: Record<string, string>;
}

interface AggregatedOutput {
  generated_at: string;
  months: MonthAggregate[];
  distributions: Record<string, HistogramBin[]>;
  events: EventAnnotation[];
  persistent_hotspots: PersistentHotspot[];
  complexity_leaderboard: LeaderboardEntry[];
  trends: Record<string, TrendLine>;
  segment_trends: Record<string, SegmentTrend[]>;
  effect_sizes: {
    first_vs_last: EffectSizeEntry;
    per_event: EffectSizeEntry[];
  };
  groups: GroupData[];
  simpsons_paradox_warnings: SimpsonsParadoxWarning[];
}

// ---------------------------------------------------------------------------
// CLI argument parsing
// ---------------------------------------------------------------------------

function parseArgs(): {
  snapshotsDir: string;
  eventsPath: string | null;
  outputPath: string | null;
  embedPath: string | null;
  churnPath: string | null;
  groupByDepth: number;
} {
  const args = process.argv.slice(2);
  let snapshotsDir = "./varves-snapshots";
  let eventsPath: string | null = null;
  let outputPath: string | null = null;
  let embedPath: string | null = null;
  let churnPath: string | null = null;
  let groupByDepth = 1;

  for (let i = 0; i < args.length; i++) {
    switch (args[i]) {
      case "--snapshots-dir":
        snapshotsDir = args[++i];
        break;
      case "--events":
        eventsPath = args[++i];
        break;
      case "--output":
        outputPath = args[++i];
        break;
      case "--embed":
        embedPath = args[++i];
        break;
      case "--churn":
        churnPath = args[++i];
        break;
      case "--group-by":
        groupByDepth = parseInt(args[++i], 10);
        if (isNaN(groupByDepth) || groupByDepth < 1) {
          console.error("error: --group-by must be a positive integer");
          process.exit(1);
        }
        break;
      case "--help":
      case "-h":
        console.error(
          `Usage: npx tsx varves-aggregate.ts [OPTIONS]

Options:
  --snapshots-dir <path>  Directory with per-month JSON files (default: ./varves-snapshots)
  --churn <path>          Path to varves churn JSON output for hotspot analysis
  --events <path>         Path to events.json for annotations
  --output <path>         Output file path (default: stdout)
  --embed <html-path>     Inject aggregated JSON into the HTML file's <script id="varves-data"> tag
  --group-by <depth>      Group files by first N path segments (default: 1)`
        );
        process.exit(0);
      default:
        console.error(`Unknown option: ${args[i]}`);
        process.exit(1);
    }
  }

  return { snapshotsDir, eventsPath, outputPath, embedPath, churnPath, groupByDepth };
}

// ---------------------------------------------------------------------------
// Statistics helpers
// ---------------------------------------------------------------------------

function percentile(sorted: number[], p: number): number {
  if (sorted.length === 0) return 0;
  const idx = (p / 100) * (sorted.length - 1);
  const lo = Math.floor(idx);
  const hi = Math.ceil(idx);
  if (lo === hi) return sorted[lo];
  return sorted[lo] + (sorted[hi] - sorted[lo]) * (idx - lo);
}

function medianSorted(sorted: number[]): number {
  return percentile(sorted, 50);
}

function mean(values: number[]): number {
  if (values.length === 0) return 0;
  return values.reduce((a, b) => a + b, 0) / values.length;
}

function variance(values: number[]): number {
  if (values.length < 2) return 0;
  const m = mean(values);
  return values.reduce((s, v) => s + (v - m) ** 2, 0) / (values.length - 1);
}

function stddev(values: number[]): number {
  return Math.sqrt(variance(values));
}

function buildHistogram(
  values: number[],
  binWidth: number,
  maxVal: number
): HistogramBin[] {
  const bins: HistogramBin[] = [];
  for (let start = 0; start <= maxVal; start += binWidth) {
    bins.push({
      bin_start: start,
      bin_end: start + binWidth,
      count: 0,
    });
  }
  for (const v of values) {
    const idx = Math.min(Math.floor(v / binWidth), bins.length - 1);
    bins[idx].count++;
  }
  return bins;
}

function round2(n: number): number {
  return Math.round(n * 100) / 100;
}

function round4(n: number): number {
  return Math.round(n * 10000) / 10000;
}

// ---------------------------------------------------------------------------
// OLS regression
// ---------------------------------------------------------------------------

interface OlsResult {
  slope: number;
  intercept: number;
  r_squared: number;
  slope_se: number;
}

function olsRegression(xs: number[], ys: number[]): OlsResult | null {
  const n = xs.length;
  if (n < 3) return null;

  const mx = mean(xs);
  const my = mean(ys);

  let ssxx = 0, ssxy = 0, ssyy = 0;
  for (let i = 0; i < n; i++) {
    const dx = xs[i] - mx;
    const dy = ys[i] - my;
    ssxx += dx * dx;
    ssxy += dx * dy;
    ssyy += dy * dy;
  }

  if (ssxx === 0) return null;

  const slope = ssxy / ssxx;
  const intercept = my - slope * mx;
  const r_squared = ssyy > 0 ? (ssxy * ssxy) / (ssxx * ssyy) : 0;

  // Standard error of slope
  let sse = 0;
  for (let i = 0; i < n; i++) {
    const predicted = intercept + slope * xs[i];
    sse += (ys[i] - predicted) ** 2;
  }
  const mse = sse / (n - 2);
  const slope_se = Math.sqrt(mse / ssxx);

  return { slope, intercept, r_squared, slope_se };
}

/** t-distribution critical value for 95% CI (two-tailed), approximation for df >= 3 */
function tCritical95(df: number): number {
  // Lookup for small df, otherwise use normal approximation
  const table: Record<number, number> = {
    1: 12.706, 2: 4.303, 3: 3.182, 4: 2.776, 5: 2.571,
    6: 2.447, 7: 2.365, 8: 2.306, 9: 2.262, 10: 2.228,
    15: 2.131, 20: 2.086, 30: 2.042, 60: 2.000, 120: 1.980,
  };
  if (df in table) return table[df];
  // Find closest lower df
  const keys = Object.keys(table).map(Number).sort((a, b) => a - b);
  for (let i = keys.length - 1; i >= 0; i--) {
    if (keys[i] <= df) return table[keys[i]];
  }
  return 1.96; // fallback to z
}

function fitTrend(xs: number[], ys: number[]): TrendLine | null {
  const ols = olsRegression(xs, ys);
  if (!ols) return null;
  const df = xs.length - 2;
  const t = tCritical95(df);
  return {
    slope: round4(ols.slope),
    ci_lower: round4(ols.slope - t * ols.slope_se),
    ci_upper: round4(ols.slope + t * ols.slope_se),
    r_squared: round4(ols.r_squared),
  };
}

// ---------------------------------------------------------------------------
// Bootstrap confidence intervals
// ---------------------------------------------------------------------------

/** Seeded pseudo-random for reproducibility (simple xorshift32) */
function makeRng(seed: number): () => number {
  let state = seed | 0 || 1;
  return () => {
    state ^= state << 13;
    state ^= state >> 17;
    state ^= state << 5;
    return (state >>> 0) / 0xffffffff;
  };
}

function bootstrapCI(
  values: number[],
  statFn: (sorted: number[]) => number,
  nResamples: number = 1000
): ConfidenceInterval | null {
  if (values.length < 2) return null;
  const rng = makeRng(42 + values.length);
  const estimates: number[] = [];
  for (let b = 0; b < nResamples; b++) {
    const sample: number[] = [];
    for (let i = 0; i < values.length; i++) {
      sample.push(values[Math.floor(rng() * values.length)]);
    }
    sample.sort((a, b) => a - b);
    estimates.push(statFn(sample));
  }
  estimates.sort((a, b) => a - b);
  return {
    lower: round2(percentile(estimates, 2.5)),
    upper: round2(percentile(estimates, 97.5)),
  };
}

// ---------------------------------------------------------------------------
// Cohen's d
// ---------------------------------------------------------------------------

function cohensD(a: number[], b: number[]): number {
  if (a.length < 2 || b.length < 2) return 0;
  const ma = mean(a);
  const mb = mean(b);
  const va = variance(a);
  const vb = variance(b);
  // Pooled standard deviation
  const pooledVar = ((a.length - 1) * va + (b.length - 1) * vb) / (a.length + b.length - 2);
  const pooledSd = Math.sqrt(pooledVar);
  if (pooledSd === 0) return 0;
  return (mb - ma) / pooledSd;
}

// ---------------------------------------------------------------------------
// Rolling average
// ---------------------------------------------------------------------------

function rollingAverage(values: (number | null)[], window: number): (number | null)[] {
  const result: (number | null)[] = [];
  for (let i = 0; i < values.length; i++) {
    const start = Math.max(0, i - window + 1);
    const windowVals: number[] = [];
    for (let j = start; j <= i; j++) {
      if (values[j] != null) windowVals.push(values[j]!);
    }
    result.push(windowVals.length > 0 ? round2(mean(windowVals)) : null);
  }
  return result;
}

// ---------------------------------------------------------------------------
// Group-level decomposition
// ---------------------------------------------------------------------------

function fileGroup(filePath: string, depth: number): string {
  const parts = filePath.split("/");
  if (parts.length <= depth) return filePath;
  return parts.slice(0, depth).join("/");
}

function aggregateGroupMonth(files: FileEntry[]): Omit<GroupMonthAggregate, "month"> {
  const totalLoc = files.reduce((s, f) => s + f.loc, 0);
  const totalAny = files.reduce((s, f) => s + f.any_count, 0);

  const complexityValues = files
    .filter((f) => f.functions > 0)
    .map((f) => f.max_cognitive_complexity)
    .sort((a, b) => a - b);

  return {
    file_count: files.length,
    total_loc: totalLoc,
    complexity_median: round2(medianSorted(complexityValues)),
    complexity_p90: round2(percentile(complexityValues, 90)),
    complexity_mean: round2(mean(complexityValues)),
    any_per_kloc: totalLoc > 0 ? round2((totalAny / totalLoc) * 1000) : 0,
    avg_imports_per_file: round2(mean(files.map((f) => f.imports.length))),
  };
}

// ---------------------------------------------------------------------------
// Snapshot processing
// ---------------------------------------------------------------------------

function loadSnapshots(dir: string): Snapshot[] {
  const files = readdirSync(dir)
    .filter((f) => f.endsWith(".json"))
    .sort();

  const snapshots: Snapshot[] = [];
  for (const file of files) {
    const raw = readFileSync(join(dir, file), "utf-8");
    const parsed = JSON.parse(raw) as Snapshot;
    // Skip error stubs
    if (parsed.error) {
      console.error(`warning: skipping ${file} (error snapshot)`);
      continue;
    }
    snapshots.push(parsed);
  }

  return snapshots.sort((a, b) => a.month.localeCompare(b.month));
}

function loadChurnData(path: string): Map<string, ChurnInterval> {
  const raw = readFileSync(path, "utf-8");
  const report = JSON.parse(raw) as ChurnReport;
  const map = new Map<string, ChurnInterval>();
  for (const interval of report.intervals) {
    map.set(interval.month, interval);
  }
  return map;
}

function computeHotspots(
  snapshot: Snapshot,
  churnInterval: ChurnInterval
): { topHotspots: HotspotEntry[]; summary: HotspotSummary } {
  const snapshotMap = new Map<string, FileEntry>();
  for (const f of snapshot.files) {
    snapshotMap.set(f.file, f);
  }

  const allHotspots: HotspotEntry[] = [];
  for (const churnFile of churnInterval.files) {
    const snapshotFile = snapshotMap.get(churnFile.file);
    if (!snapshotFile) continue;

    const score = churnFile.commits * snapshotFile.max_cognitive_complexity;
    allHotspots.push({
      file: churnFile.file,
      commits: churnFile.commits,
      lines_added: churnFile.lines_added,
      lines_removed: churnFile.lines_removed,
      distinct_authors: churnFile.distinct_authors,
      max_cognitive_complexity: snapshotFile.max_cognitive_complexity,
      hotspot_score: score,
    });
  }

  allHotspots.sort((a, b) => b.hotspot_score - a.hotspot_score);
  const topHotspots = allHotspots.slice(0, 20);

  const scores = allHotspots
    .filter((h) => h.hotspot_score > 0)
    .map((h) => h.hotspot_score)
    .sort((a, b) => a - b);

  const summary: HotspotSummary = {
    mean_hotspot_score: round2(mean(scores)),
    median_hotspot_score: round2(medianSorted(scores)),
    p90_hotspot_score: round2(percentile(scores, 90)),
  };

  return { topHotspots, summary };
}

function aggregateSnapshot(
  snapshot: Snapshot,
  prevSnapshot: Snapshot | null,
  churnInterval: ChurnInterval | undefined
): MonthAggregate {
  const { files, month, commit } = snapshot;

  const totalLoc = files.reduce((s, f) => s + f.loc, 0);
  const totalBlankLines = files.reduce((s, f) => s + f.blank_lines, 0);
  const totalFunctions = files.reduce((s, f) => s + f.functions, 0);
  const totalAnyCount = files.reduce((s, f) => s + f.any_count, 0);
  const anyPerKloc = totalLoc > 0 ? (totalAnyCount / totalLoc) * 1000 : 0;

  const complexityValues = files
    .filter((f) => f.functions > 0)
    .map((f) => f.max_cognitive_complexity)
    .sort((a, b) => a - b);

  const complexityMedian = medianSorted(complexityValues);
  const complexityP90 = percentile(complexityValues, 90);
  const complexityP99 = percentile(complexityValues, 99);
  const complexityMean = mean(complexityValues);

  const avgImports = mean(files.map((f) => f.imports.length));
  const avgImportedBy = mean(files.map((f) => f.imported_by.length));

  let newFiles: number | null = null;
  let removedFiles: number | null = null;
  let survivingFiles: number | null = null;
  let churnRatio: number | null = null;

  if (prevSnapshot) {
    const prevPaths = new Set(prevSnapshot.files.map((f) => f.file));
    const currPaths = new Set(files.map((f) => f.file));

    newFiles = 0;
    removedFiles = 0;
    survivingFiles = 0;

    for (const p of currPaths) {
      if (prevPaths.has(p)) survivingFiles++;
      else newFiles++;
    }
    for (const p of prevPaths) {
      if (!currPaths.has(p)) removedFiles++;
    }

    churnRatio =
      prevPaths.size > 0
        ? (newFiles + removedFiles) / prevPaths.size
        : 0;
  }

  let totalCommits: number | null = null;
  let filesChanged: number | null = null;
  let totalLinesAdded: number | null = null;
  let totalLinesRemoved: number | null = null;
  let changeVolume: number | null = null;
  let topHotspots: HotspotEntry[] | null = null;
  let hotspotSummary: HotspotSummary | null = null;

  if (churnInterval) {
    totalCommits = churnInterval.total_commits;
    filesChanged = churnInterval.files.length;
    totalLinesAdded = churnInterval.files.reduce((s, f) => s + f.lines_added, 0);
    totalLinesRemoved = churnInterval.files.reduce((s, f) => s + f.lines_removed, 0);
    changeVolume = totalLinesAdded + totalLinesRemoved;

    const hotspots = computeHotspots(snapshot, churnInterval);
    topHotspots = hotspots.topHotspots;
    hotspotSummary = hotspots.summary;
  }

  // Top 10 files by max cognitive complexity
  const filesWithFunctions = files.filter((f) => f.functions > 0);
  const sortedByComplexity = [...filesWithFunctions].sort(
    (a, b) => b.max_cognitive_complexity - a.max_cognitive_complexity
  );
  const topComplexFiles: TopComplexFile[] = sortedByComplexity.slice(0, 10).map((f) => ({
    file: f.file,
    max_cognitive_complexity: f.max_cognitive_complexity,
    avg_cognitive_complexity: round2(f.avg_cognitive_complexity),
    loc: f.loc,
    functions: f.functions,
    any_count: f.any_count,
  }));

  // Bootstrap CIs on per-file level data
  const ci: Record<string, ConfidenceInterval | null> = {};
  const allComplexity = complexityValues; // already sorted
  ci.complexity_median = bootstrapCI(allComplexity, (s) => medianSorted(s));
  ci.complexity_p90 = bootstrapCI(allComplexity, (s) => percentile(s, 90));
  ci.complexity_mean = bootstrapCI(allComplexity, (s) => mean(s));

  const anyValues = files.map((f) => f.any_count);
  const locValues = files.map((f) => f.loc);
  ci.any_per_kloc = bootstrapCI(
    files.map((_, i) => i),
    (indices) => {
      const tl = indices.reduce((s, idx) => s + locValues[idx], 0);
      const ta = indices.reduce((s, idx) => s + anyValues[idx], 0);
      return tl > 0 ? (ta / tl) * 1000 : 0;
    }
  );

  const importCounts = files.map((f) => f.imports.length);
  ci.avg_imports_per_file = bootstrapCI(importCounts, (s) => mean(s));

  return {
    month,
    commit,
    file_count: files.length,
    total_loc: totalLoc,
    total_blank_lines: totalBlankLines,
    total_functions: totalFunctions,
    total_any_count: totalAnyCount,
    any_per_kloc: round2(anyPerKloc),
    complexity_median: round2(complexityMedian),
    complexity_p90: round2(complexityP90),
    complexity_p99: round2(complexityP99),
    complexity_mean: round2(complexityMean),
    avg_imports_per_file: round2(avgImports),
    avg_imported_by_per_file: round2(avgImportedBy),
    new_files: newFiles,
    removed_files: removedFiles,
    surviving_files: survivingFiles,
    churn_ratio: churnRatio !== null ? Math.round(churnRatio * 1000) / 1000 : null,
    total_commits: totalCommits,
    files_changed: filesChanged,
    total_lines_added: totalLinesAdded,
    total_lines_removed: totalLinesRemoved,
    change_volume: changeVolume,
    top_hotspots: topHotspots,
    hotspot_summary: hotspotSummary,
    top_complex_files: topComplexFiles,
    leaderboard_newcomers: [], // populated after all months are aggregated
    leaderboard_departures: [], // populated after all months are aggregated
    rolling_avg: {},
    ci,
  };
}

function selectDistributionMonths(months: string[]): string[] {
  if (months.length === 0) return [];
  const selected = new Set<string>();
  selected.add(months[0]);
  selected.add(months[months.length - 1]);

  const firstDate = months[0];
  const firstYear = parseInt(firstDate.split("-")[0]);
  const firstMonth = parseInt(firstDate.split("-")[1]);

  for (let i = 1; ; i++) {
    let y = firstYear + Math.floor((firstMonth - 1 + i * 12) / 12);
    let m = ((firstMonth - 1 + i * 12) % 12) + 1;
    const key = `${y}-${String(m).padStart(2, "0")}`;
    if (key > months[months.length - 1]) break;
    const closest = months.reduce((prev, curr) =>
      Math.abs(curr.localeCompare(key)) < Math.abs(prev.localeCompare(key))
        ? curr
        : prev
    );
    selected.add(closest);
  }

  return [...selected].sort();
}

function computePersistentHotspots(months: MonthAggregate[]): PersistentHotspot[] {
  const fileStats = new Map<
    string,
    { months: number; totalCommits: number; complexities: number[]; peakScore: number }
  >();

  for (const m of months) {
    if (!m.top_hotspots) continue;
    for (const h of m.top_hotspots) {
      const existing = fileStats.get(h.file) || {
        months: 0,
        totalCommits: 0,
        complexities: [],
        peakScore: 0,
      };
      existing.months += 1;
      existing.totalCommits += h.commits;
      existing.complexities.push(h.max_cognitive_complexity);
      existing.peakScore = Math.max(existing.peakScore, h.hotspot_score);
      fileStats.set(h.file, existing);
    }
  }

  const persistent: PersistentHotspot[] = [];
  for (const [file, stats] of fileStats) {
    if (stats.months >= 3) {
      persistent.push({
        file,
        months_in_top_20: stats.months,
        total_commits: stats.totalCommits,
        avg_complexity: round2(mean(stats.complexities)),
        peak_hotspot_score: stats.peakScore,
      });
    }
  }

  persistent.sort((a, b) => b.months_in_top_20 - a.months_in_top_20);
  return persistent;
}

// ---------------------------------------------------------------------------
// Trend analysis — metrics to track
// ---------------------------------------------------------------------------

const TREND_METRICS = [
  "complexity_median",
  "complexity_p90",
  "complexity_p99",
  "complexity_mean",
  "any_per_kloc",
  "avg_imports_per_file",
  "avg_imported_by_per_file",
  "total_loc",
  "file_count",
] as const;

type TrendMetric = typeof TREND_METRICS[number];

const ROLLING_METRICS = TREND_METRICS;

function monthToIndex(months: MonthAggregate[]): number[] {
  // Convert months to numeric indices (0-based)
  return months.map((_, i) => i);
}

function extractMetricValues(months: MonthAggregate[], metric: TrendMetric): number[] {
  return months.map((m) => (m as any)[metric] as number);
}

function computeTrends(months: MonthAggregate[]): Record<string, TrendLine> {
  const xs = monthToIndex(months);
  const trends: Record<string, TrendLine> = {};

  for (const metric of TREND_METRICS) {
    const ys = extractMetricValues(months, metric);
    const trend = fitTrend(xs, ys);
    if (trend) trends[metric] = trend;
  }

  return trends;
}

function computeSegmentTrends(
  months: MonthAggregate[],
  events: EventAnnotation[]
): Record<string, SegmentTrend[]> {
  if (events.length === 0) return {};

  // Sort events by date
  const sortedEvents = [...events].sort((a, b) => a.date.localeCompare(b.date));
  const monthKeys = months.map((m) => m.month);

  // Build segment boundaries
  const boundaries: { label: string; startIdx: number; endIdx: number }[] = [];
  let prevIdx = 0;

  for (const event of sortedEvents) {
    // Find the month index closest to this event date (YYYY-MM from YYYY-MM-DD or YYYY-MM)
    const eventMonth = event.date.substring(0, 7);
    let eventIdx = monthKeys.findIndex((m) => m >= eventMonth);
    if (eventIdx < 0) eventIdx = months.length;

    if (eventIdx > prevIdx) {
      boundaries.push({
        label: prevIdx === 0 ? `start → ${event.label}` : `→ ${event.label}`,
        startIdx: prevIdx,
        endIdx: eventIdx - 1,
      });
    }
    prevIdx = eventIdx;
  }

  // Final segment after last event
  if (prevIdx < months.length) {
    boundaries.push({
      label: `${sortedEvents[sortedEvents.length - 1].label} → end`,
      startIdx: prevIdx,
      endIdx: months.length - 1,
    });
  }

  const segmentTrends: Record<string, SegmentTrend[]> = {};

  for (const metric of TREND_METRICS) {
    const segments: SegmentTrend[] = [];
    for (const seg of boundaries) {
      const segMonths = months.slice(seg.startIdx, seg.endIdx + 1);
      if (segMonths.length < 3) continue;
      const xs = monthToIndex(segMonths);
      const ys = extractMetricValues(segMonths, metric);
      const trend = fitTrend(xs, ys);
      if (trend) {
        segments.push({
          segment: seg.label,
          from_month: segMonths[0].month,
          to_month: segMonths[segMonths.length - 1].month,
          ...trend,
          n: segMonths.length,
        });
      }
    }
    if (segments.length > 0) segmentTrends[metric] = segments;
  }

  return segmentTrends;
}

function computeRollingAverages(months: MonthAggregate[]): void {
  for (const metric of ROLLING_METRICS) {
    const values = months.map((m) => (m as any)[metric] as number | null);
    const rolling = rollingAverage(values, 3);
    for (let i = 0; i < months.length; i++) {
      months[i].rolling_avg[metric] = rolling[i];
    }
  }
}

function computeEffectSizes(
  snapshots: Snapshot[],
  events: EventAnnotation[]
): { first_vs_last: EffectSizeEntry; per_event: EffectSizeEntry[] } {
  const firstValues = snapshots[0].files
    .filter((f) => f.functions > 0)
    .map((f) => f.max_cognitive_complexity);
  const lastValues = snapshots[snapshots.length - 1].files
    .filter((f) => f.functions > 0)
    .map((f) => f.max_cognitive_complexity);

  const first_vs_last: EffectSizeEntry = {
    label: `${snapshots[0].month} vs ${snapshots[snapshots.length - 1].month}`,
    cohens_d: round4(cohensD(firstValues, lastValues)),
    n_before: firstValues.length,
    n_after: lastValues.length,
  };

  const per_event: EffectSizeEntry[] = [];
  const monthKeys = snapshots.map((s) => s.month);

  for (const event of events) {
    const eventMonth = event.date.substring(0, 7);
    const eventIdx = monthKeys.findIndex((m) => m >= eventMonth);
    if (eventIdx < 0) continue;

    // 6 months before and after
    const beforeStart = Math.max(0, eventIdx - 6);
    const beforeEnd = eventIdx;
    const afterStart = eventIdx;
    const afterEnd = Math.min(snapshots.length, eventIdx + 6);

    // Collect complexity values from all files in the windows
    const beforeVals: number[] = [];
    for (let i = beforeStart; i < beforeEnd; i++) {
      for (const f of snapshots[i].files) {
        if (f.functions > 0) beforeVals.push(f.max_cognitive_complexity);
      }
    }
    const afterVals: number[] = [];
    for (let i = afterStart; i < afterEnd; i++) {
      for (const f of snapshots[i].files) {
        if (f.functions > 0) afterVals.push(f.max_cognitive_complexity);
      }
    }

    if (beforeVals.length > 0 && afterVals.length > 0) {
      per_event.push({
        label: event.label,
        cohens_d: round4(cohensD(beforeVals, afterVals)),
        n_before: beforeVals.length,
        n_after: afterVals.length,
      });
    }
  }

  return { first_vs_last, per_event };
}

// ---------------------------------------------------------------------------
// Group-level decomposition + Simpson's paradox detection
// ---------------------------------------------------------------------------

function computeGroups(
  snapshots: Snapshot[],
  months: MonthAggregate[],
  groupByDepth: number
): { groups: GroupData[]; warnings: SimpsonsParadoxWarning[] } {
  // Discover all groups
  const allGroups = new Set<string>();
  for (const s of snapshots) {
    for (const f of s.files) {
      allGroups.add(fileGroup(f.file, groupByDepth));
    }
  }

  // Compute per-group per-month aggregates
  const groupDataMap = new Map<string, { months: GroupMonthAggregate[]; totalFiles: number }>();

  for (const g of allGroups) {
    const groupMonths: GroupMonthAggregate[] = [];
    let maxFiles = 0;

    for (const s of snapshots) {
      const groupFiles = s.files.filter((f) => fileGroup(f.file, groupByDepth) === g);
      if (groupFiles.length > maxFiles) maxFiles = groupFiles.length;
      const agg = aggregateGroupMonth(groupFiles);
      groupMonths.push({ month: s.month, ...agg });
    }

    groupDataMap.set(g, { months: groupMonths, totalFiles: maxFiles });
  }

  // Build GroupData with trends for each group
  const groups: GroupData[] = [];
  for (const [g, data] of groupDataMap) {
    const trends: Record<string, TrendLine> = {};
    const xs = data.months.map((_, i) => i);

    for (const metric of ["complexity_median", "complexity_p90", "complexity_mean", "any_per_kloc", "avg_imports_per_file"] as const) {
      const ys = data.months.map((m) => (m as any)[metric] as number);
      const trend = fitTrend(xs, ys);
      if (trend) trends[metric] = trend;
    }

    groups.push({
      group: g,
      file_count: data.totalFiles,
      months: data.months,
      trends,
    });
  }

  // Sort by file count descending
  groups.sort((a, b) => b.file_count - a.file_count);

  // Detect Simpson's paradox
  const warnings: SimpsonsParadoxWarning[] = [];
  const overallTrends = computeTrends(months);

  for (const metric of ["complexity_median", "complexity_p90", "any_per_kloc", "avg_imports_per_file"] as const) {
    const overallTrend = overallTrends[metric];
    if (!overallTrend) continue;

    const overallDir = overallTrend.slope > 0 ? "increasing" : overallTrend.slope < 0 ? "decreasing" : "flat";

    const groupDirs: Record<string, string> = {};
    let agreeing = 0;
    let disagreeing = 0;

    // Only check groups with enough data
    for (const g of groups) {
      const gTrend = g.trends[metric];
      if (!gTrend) continue;
      const gDir = gTrend.slope > 0 ? "increasing" : gTrend.slope < 0 ? "decreasing" : "flat";
      groupDirs[g.group] = gDir;
      if (gDir === overallDir) agreeing++;
      else if (gDir !== "flat" && overallDir !== "flat") disagreeing++;
    }

    // Flag if majority disagrees with overall
    if (disagreeing > agreeing && disagreeing > 0) {
      warnings.push({
        metric,
        overall_direction: overallDir,
        group_directions: groupDirs,
      });
    }
  }

  return { groups, warnings };
}

// ---------------------------------------------------------------------------
// Complexity leaderboard tracking
// ---------------------------------------------------------------------------

function computeLeaderboard(
  months: MonthAggregate[],
  snapshots: Snapshot[]
): LeaderboardEntry[] {
  // Build per-month top 10 rankings
  const monthlyRankings: Map<string, { rank: number; complexity: number }>[] = [];
  for (const m of months) {
    const rankings = new Map<string, { rank: number; complexity: number }>();
    for (let i = 0; i < m.top_complex_files.length; i++) {
      const f = m.top_complex_files[i];
      rankings.set(f.file, { rank: i + 1, complexity: f.max_cognitive_complexity });
    }
    monthlyRankings.push(rankings);
  }

  // Collect all files that ever appeared in a top 10
  const allFiles = new Set<string>();
  for (const rankings of monthlyRankings) {
    for (const file of rankings.keys()) {
      allFiles.add(file);
    }
  }

  // Build the last month's file set for detecting deletions
  const lastSnapshotFiles = new Set(
    snapshots[snapshots.length - 1].files.map((f) => f.file)
  );

  const entries: LeaderboardEntry[] = [];
  for (const file of allFiles) {
    const history: LeaderboardHistoryEntry[] = [];
    let firstAppeared: string | null = null;
    let lastAppeared: string | null = null;
    let peakRank = 11;

    for (let i = 0; i < months.length; i++) {
      const ranking = monthlyRankings[i].get(file);
      if (ranking) {
        const month = months[i].month;
        history.push({ month, rank: ranking.rank, complexity: ranking.complexity });
        if (!firstAppeared) firstAppeared = month;
        lastAppeared = month;
        if (ranking.rank < peakRank) peakRank = ranking.rank;
      }
    }

    // Current rank and complexity (from latest month)
    const lastRanking = monthlyRankings[monthlyRankings.length - 1].get(file);

    entries.push({
      file,
      first_appeared: firstAppeared!,
      last_appeared: lastAppeared!,
      months_in_top_10: history.length,
      peak_rank: peakRank,
      current_rank: lastRanking ? lastRanking.rank : null,
      current_complexity: lastRanking ? lastRanking.complexity : null,
      history,
    });
  }

  // Sort by months_in_top_10 descending
  entries.sort((a, b) => b.months_in_top_10 - a.months_in_top_10);
  return entries;
}

function computeLeaderboardChanges(
  months: MonthAggregate[],
  snapshots: Snapshot[]
): void {
  for (let i = 0; i < months.length; i++) {
    const currentTop = new Map<string, { rank: number; complexity: number }>();
    for (let j = 0; j < months[i].top_complex_files.length; j++) {
      const f = months[i].top_complex_files[j];
      currentTop.set(f.file, { rank: j + 1, complexity: f.max_cognitive_complexity });
    }

    if (i === 0) {
      // All files in the first month are newcomers
      months[i].leaderboard_newcomers = months[i].top_complex_files.map((f, idx) => ({
        file: f.file,
        complexity: f.max_cognitive_complexity,
        rank: idx + 1,
      }));
      continue;
    }

    const prevTop = new Set(months[i - 1].top_complex_files.map((f) => f.file));
    const currFileSet = new Set(snapshots[i].files.map((f) => f.file));
    const prevFileSet = new Set(snapshots[i - 1].files.map((f) => f.file));

    // Newcomers: in current top 10 but not in previous top 10
    const newcomers: LeaderboardNewcomer[] = [];
    for (const [file, info] of currentTop) {
      if (!prevTop.has(file)) {
        newcomers.push({ file, complexity: info.complexity, rank: info.rank });
      }
    }
    months[i].leaderboard_newcomers = newcomers;

    // Departures: in previous top 10 but not in current top 10
    const departures: LeaderboardDeparture[] = [];
    for (const file of prevTop) {
      if (!currentTop.has(file)) {
        let reason: DepartureReason;
        if (!currFileSet.has(file)) {
          reason = "deleted";
        } else {
          // File still exists — was it refactored or just displaced?
          const currFile = snapshots[i].files.find((f) => f.file === file);
          const prevFile = snapshots[i - 1].files.find((f) => f.file === file);
          if (currFile && prevFile && currFile.max_cognitive_complexity < prevFile.max_cognitive_complexity) {
            reason = "refactored";
          } else {
            reason = "displaced";
          }
        }

        const prevFileEntry = snapshots[i - 1].files.find((f) => f.file === file);
        departures.push({
          file,
          complexity: prevFileEntry?.max_cognitive_complexity ?? 0,
          reason,
        });
      }
    }
    months[i].leaderboard_departures = departures;
  }
}

// ---------------------------------------------------------------------------
// Main
// ---------------------------------------------------------------------------

function main() {
  const { snapshotsDir, eventsPath, outputPath, embedPath, churnPath, groupByDepth } = parseArgs();

  // Load snapshots
  const absDir = resolve(snapshotsDir);
  if (!existsSync(absDir)) {
    console.error(`error: snapshots directory not found: ${absDir}`);
    process.exit(1);
  }

  const snapshots = loadSnapshots(absDir);
  if (snapshots.length === 0) {
    console.error("error: no valid snapshots found");
    process.exit(1);
  }

  console.error(`Loaded ${snapshots.length} snapshots`);

  // Load churn data if provided
  let churnByMonth: Map<string, ChurnInterval> | null = null;
  if (churnPath) {
    const absChurn = resolve(churnPath);
    if (!existsSync(absChurn)) {
      console.error(`error: churn file not found: ${absChurn}`);
      process.exit(1);
    }
    churnByMonth = loadChurnData(absChurn);
    console.error(`Loaded churn data: ${churnByMonth.size} intervals`);
  }

  // Aggregate each month
  const months: MonthAggregate[] = [];
  for (let i = 0; i < snapshots.length; i++) {
    const prev = i > 0 ? snapshots[i - 1] : null;
    const churnInterval = churnByMonth?.get(snapshots[i].month);
    months.push(aggregateSnapshot(snapshots[i], prev, churnInterval));
  }

  // Compute 3-month rolling averages
  computeRollingAverages(months);

  // Build distributions for selected months
  const allMonthKeys = snapshots.map((s) => s.month);
  const distMonths = selectDistributionMonths(allMonthKeys);

  let globalMax = 0;
  for (const s of snapshots) {
    for (const f of s.files) {
      if (f.max_cognitive_complexity > globalMax) {
        globalMax = f.max_cognitive_complexity;
      }
    }
  }

  const distributions: Record<string, HistogramBin[]> = {};
  for (const month of distMonths) {
    const snapshot = snapshots.find((s) => s.month === month);
    if (!snapshot) continue;
    const values = snapshot.files
      .filter((f) => f.functions > 0)
      .map((f) => f.max_cognitive_complexity);
    distributions[month] = buildHistogram(values, 5, globalMax);
  }

  // Load events if provided
  let events: EventAnnotation[] = [];
  if (eventsPath) {
    const raw = readFileSync(eventsPath, "utf-8");
    events = JSON.parse(raw) as EventAnnotation[];
    console.error(`Loaded ${events.length} events`);
  }

  // Compute leaderboard changes (newcomers and departures per month)
  computeLeaderboardChanges(months, snapshots);

  // Compute complexity leaderboard
  const complexityLeaderboard = computeLeaderboard(months, snapshots);
  console.error(`Complexity leaderboard: ${complexityLeaderboard.length} files tracked`);

  // Compute persistent hotspots
  const persistentHotspots = computePersistentHotspots(months);
  if (persistentHotspots.length > 0) {
    console.error(`Found ${persistentHotspots.length} persistent hotspots (top 20 for 3+ months)`);
  }

  // Compute OLS trend lines
  const trends = computeTrends(months);
  console.error(`Computed trends for ${Object.keys(trends).length} metrics`);

  // Compute segment trends (between events)
  const segmentTrends = computeSegmentTrends(months, events);
  if (Object.keys(segmentTrends).length > 0) {
    console.error(`Computed segment trends for ${Object.keys(segmentTrends).length} metrics`);
  }

  // Compute effect sizes
  const effectSizes = computeEffectSizes(snapshots, events);
  console.error(`Cohen's d (first vs last): ${effectSizes.first_vs_last.cohens_d}`);

  // Compute group-level decomposition
  const { groups, warnings } = computeGroups(snapshots, months, groupByDepth);
  console.error(`Computed ${groups.length} groups (depth=${groupByDepth})`);
  if (warnings.length > 0) {
    console.error(`Simpson's paradox warnings: ${warnings.length}`);
    for (const w of warnings) {
      console.error(`  ${w.metric}: overall ${w.overall_direction}, majority of groups disagree`);
    }
  }

  // Build output
  const output: AggregatedOutput = {
    generated_at: new Date().toISOString(),
    months,
    distributions,
    events,
    persistent_hotspots: persistentHotspots,
    complexity_leaderboard: complexityLeaderboard,
    trends,
    segment_trends: segmentTrends,
    effect_sizes: effectSizes,
    groups,
    simpsons_paradox_warnings: warnings,
  };

  const json = JSON.stringify(output, null, 2);

  // Write output
  if (outputPath) {
    writeFileSync(outputPath, json + "\n");
    console.error(`Written to ${outputPath}`);
  } else if (!embedPath) {
    process.stdout.write(json + "\n");
  }

  // Embed into HTML if requested
  if (embedPath) {
    if (!existsSync(embedPath)) {
      console.error(`error: HTML file not found: ${embedPath}`);
      process.exit(1);
    }
    let html = readFileSync(embedPath, "utf-8");

    const tagRe =
      /(<script\s+id="varves-data"\s+type="application\/json">)([\s\S]*?)(<\/script>)/;
    if (!tagRe.test(html)) {
      console.error(
        'error: could not find <script id="varves-data" type="application/json"> tag in HTML'
      );
      process.exit(1);
    }

    html = html.replace(tagRe, (_, open, _body, close) => `${open}\n${json}\n${close}`);
    writeFileSync(embedPath, html);
    console.error(`Embedded data into ${embedPath}`);

    if (outputPath) {
      writeFileSync(outputPath, json + "\n");
      console.error(`Also written to ${outputPath}`);
    }
  }
}

main();
