#!/usr/bin/env npx tsx
/**
 * varves-aggregate.ts
 *
 * Reads per-month snapshot JSON files produced by varves-harness.sh,
 * optionally joins with churn data from `varves churn`, computes
 * aggregated time-series metrics (including hotspot analysis), and
 * outputs a single JSON object suitable for the varves visualisation page.
 *
 * Usage:
 *   npx tsx scripts/varves-aggregate.ts --snapshots-dir ./varves-snapshots
 *   npx tsx scripts/varves-aggregate.ts --snapshots-dir ./varves-snapshots --churn churn.json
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

interface AggregatedOutput {
  generated_at: string;
  months: MonthAggregate[];
  distributions: Record<string, HistogramBin[]>;
  events: EventAnnotation[];
  persistent_hotspots: PersistentHotspot[];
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
} {
  const args = process.argv.slice(2);
  let snapshotsDir = "./varves-snapshots";
  let eventsPath: string | null = null;
  let outputPath: string | null = null;
  let embedPath: string | null = null;
  let churnPath: string | null = null;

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
      case "--help":
      case "-h":
        console.error(
          `Usage: npx tsx varves-aggregate.ts [OPTIONS]

Options:
  --snapshots-dir <path>  Directory with per-month JSON files (default: ./varves-snapshots)
  --churn <path>          Path to varves churn JSON output for hotspot analysis
  --events <path>         Path to events.json for annotations
  --output <path>         Output file path (default: stdout)
  --embed <html-path>     Inject aggregated JSON into the HTML file's <script id="varves-data"> tag`
        );
        process.exit(0);
      default:
        console.error(`Unknown option: ${args[i]}`);
        process.exit(1);
    }
  }

  return { snapshotsDir, eventsPath, outputPath, embedPath, churnPath };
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

function median(sorted: number[]): number {
  return percentile(sorted, 50);
}

function mean(values: number[]): number {
  if (values.length === 0) return 0;
  return values.reduce((a, b) => a + b, 0) / values.length;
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
  // Build lookup from snapshot files by relative path
  const snapshotMap = new Map<string, FileEntry>();
  for (const f of snapshot.files) {
    snapshotMap.set(f.file, f);
  }

  // Join churn files with snapshot files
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

  // Sort by hotspot_score descending
  allHotspots.sort((a, b) => b.hotspot_score - a.hotspot_score);

  // Top 20
  const topHotspots = allHotspots.slice(0, 20);

  // Summary across all files that had any churn
  const scores = allHotspots
    .filter((h) => h.hotspot_score > 0)
    .map((h) => h.hotspot_score)
    .sort((a, b) => a - b);

  const summary: HotspotSummary = {
    mean_hotspot_score: round2(mean(scores)),
    median_hotspot_score: round2(median(scores)),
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

  // Complexity stats — only for files that have at least one function
  const complexityValues = files
    .filter((f) => f.functions > 0)
    .map((f) => f.max_cognitive_complexity)
    .sort((a, b) => a - b);

  const complexityMedian = median(complexityValues);
  const complexityP90 = percentile(complexityValues, 90);
  const complexityP99 = percentile(complexityValues, 99);
  const complexityMean = mean(complexityValues);

  // Import coupling
  const avgImports = mean(files.map((f) => f.imports.length));
  const avgImportedBy = mean(files.map((f) => f.imported_by.length));

  // Churn analysis (file-level new/removed)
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

  // Git churn metrics (from varves churn)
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
  };
}

function selectDistributionMonths(months: string[]): string[] {
  if (months.length === 0) return [];
  const selected = new Set<string>();
  selected.add(months[0]);
  selected.add(months[months.length - 1]);

  // Add every 12 months from the first
  const firstDate = months[0];
  const firstYear = parseInt(firstDate.split("-")[0]);
  const firstMonth = parseInt(firstDate.split("-")[1]);

  for (let i = 1; ; i++) {
    let y = firstYear + Math.floor((firstMonth - 1 + i * 12) / 12);
    let m = ((firstMonth - 1 + i * 12) % 12) + 1;
    const key = `${y}-${String(m).padStart(2, "0")}`;
    if (key > months[months.length - 1]) break;
    // Find closest available month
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
  // Track how often each file appears in top_hotspots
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
// Main
// ---------------------------------------------------------------------------

function main() {
  const { snapshotsDir, eventsPath, outputPath, embedPath, churnPath } = parseArgs();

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

  // Build distributions for selected months
  const allMonthKeys = snapshots.map((s) => s.month);
  const distMonths = selectDistributionMonths(allMonthKeys);

  // Find global max complexity for consistent histogram bins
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

  // Compute persistent hotspots
  const persistentHotspots = computePersistentHotspots(months);
  if (persistentHotspots.length > 0) {
    console.error(`Found ${persistentHotspots.length} persistent hotspots (top 20 for 3+ months)`);
  }

  // Build output
  const output: AggregatedOutput = {
    generated_at: new Date().toISOString(),
    months,
    distributions,
    events,
    persistent_hotspots: persistentHotspots,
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

    // Replace content between <script id="varves-data" ...> and </script>
    const tagRe =
      /(<script\s+id="varves-data"\s+type="application\/json">)([\s\S]*?)(<\/script>)/;
    if (!tagRe.test(html)) {
      console.error(
        'error: could not find <script id="varves-data" type="application/json"> tag in HTML'
      );
      process.exit(1);
    }

    html = html.replace(tagRe, `$1\n${json}\n$3`);
    writeFileSync(embedPath, html);
    console.error(`Embedded data into ${embedPath}`);

    // Also write standalone data.json alongside the HTML
    if (outputPath) {
      writeFileSync(outputPath, json + "\n");
      console.error(`Also written to ${outputPath}`);
    }
  }
}

main();
