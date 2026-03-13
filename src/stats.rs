use serde::{Deserialize, Serialize};

// ── Rounding helpers ────────────────────────────────────────────────

/// Round to 2 decimal places.
pub fn round2(n: f64) -> f64 {
    (n * 100.0).round() / 100.0
}

/// Round to 4 decimal places.
pub fn round4(n: f64) -> f64 {
    (n * 10000.0).round() / 10000.0
}

// ── Basic statistics ────────────────────────────────────────────────

// r[impl stats.percentile]
/// Percentile of a **pre-sorted** slice using linear interpolation.
/// `p` is in 0–100. Returns 0.0 for an empty slice.
pub fn percentile(sorted: &[f64], p: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let idx = (p / 100.0) * (sorted.len() - 1) as f64;
    let lo = idx.floor() as usize;
    let hi = idx.ceil() as usize;
    if lo == hi {
        return sorted[lo];
    }
    sorted[lo] + (sorted[hi] - sorted[lo]) * (idx - lo as f64)
}

// r[impl stats.median]
/// Median of a **pre-sorted** slice.
pub fn median(sorted: &[f64]) -> f64 {
    percentile(sorted, 50.0)
}

// r[impl stats.mean]
/// Arithmetic mean. Returns 0.0 for an empty slice.
pub fn mean(values: &[f64]) -> f64 {
    if values.is_empty() {
        return 0.0;
    }
    values.iter().sum::<f64>() / values.len() as f64
}

// r[impl stats.variance]
/// Sample variance (Bessel-corrected, n−1). Returns 0.0 if fewer than 2 values.
pub fn variance(values: &[f64]) -> f64 {
    if values.len() < 2 {
        return 0.0;
    }
    let m = mean(values);
    let ss: f64 = values.iter().map(|v| (v - m).powi(2)).sum();
    ss / (values.len() - 1) as f64
}

/// Sample standard deviation.
pub fn stddev(values: &[f64]) -> f64 {
    variance(values).sqrt()
}

// r[impl stats.pearson-skewness]
/// Pearson's second skewness coefficient: 3(mean − median) / stddev.
/// Returns 0.0 if stddev is zero or fewer than 2 values.
pub fn pearson_skewness(values: &[f64], sorted: &[f64]) -> f64 {
    let sd = stddev(values);
    if sd == 0.0 || values.len() < 2 {
        return 0.0;
    }
    3.0 * (mean(values) - median(sorted)) / sd
}

// ── Gini coefficient ────────────────────────────────────────────────

// r[impl stats.gini-coefficient]
/// Gini coefficient of a **pre-sorted ascending** slice of non-negative values.
///
/// 0.0 = perfectly equal, 1.0 = maximum inequality.
/// Returns 0.0 for empty, single-element, or all-zero slices.
pub fn gini_coefficient(sorted: &[f64]) -> f64 {
    let n = sorted.len();
    if n < 2 {
        return 0.0;
    }
    let total: f64 = sorted.iter().sum();
    if total == 0.0 {
        return 0.0;
    }
    // G = (2·Σ(i·xᵢ) − (n+1)·Σxᵢ) / (n·Σxᵢ)   where i is 1-based
    let weighted_sum: f64 = sorted
        .iter()
        .enumerate()
        .map(|(i, &x)| (i + 1) as f64 * x)
        .sum();
    (2.0 * weighted_sum - (n + 1) as f64 * total) / (n as f64 * total)
}

// ── Pareto ratio ────────────────────────────────────────────────────

// r[impl stats.pareto-ratio]
/// Fraction of items accounting for `threshold` (e.g. 0.8) of the total value.
///
/// Input must be **sorted descending**. Returns 0.0 for empty or all-zero slices.
pub fn pareto_ratio(sorted_desc: &[f64], threshold: f64) -> f64 {
    let n = sorted_desc.len();
    if n == 0 {
        return 0.0;
    }
    let total: f64 = sorted_desc.iter().sum();
    if total == 0.0 {
        return 0.0;
    }
    let target = threshold * total;
    let mut cumulative = 0.0;
    for (i, &v) in sorted_desc.iter().enumerate() {
        cumulative += v;
        if cumulative >= target {
            return (i + 1) as f64 / n as f64;
        }
    }
    1.0
}

// ── Histogram ───────────────────────────────────────────────────────

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HistogramBin {
    pub bin_start: f64,
    pub bin_end: f64,
    pub count: usize,
}

// r[impl stats.histogram]
/// Build a histogram from 0 to `max_val` with the given `bin_width`.
/// Values ≥ max_val are clamped to the last bin.
pub fn build_histogram(values: &[f64], bin_width: f64, max_val: f64) -> Vec<HistogramBin> {
    let mut bins = Vec::new();
    let mut start = 0.0;
    while start <= max_val {
        bins.push(HistogramBin {
            bin_start: start,
            bin_end: start + bin_width,
            count: 0,
        });
        start += bin_width;
    }
    if bins.is_empty() {
        return bins;
    }
    for &v in values {
        let idx = (v / bin_width).floor() as usize;
        let idx = idx.min(bins.len() - 1);
        bins[idx].count += 1;
    }
    bins
}

// ── OLS regression ──────────────────────────────────────────────────

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OlsResult {
    pub slope: f64,
    pub intercept: f64,
    pub r_squared: f64,
    pub slope_se: f64,
}

// r[impl stats.ols-regression]
/// Ordinary least squares regression. Returns `None` if n < 3 or x has no variance.
pub fn ols_regression(xs: &[f64], ys: &[f64]) -> Option<OlsResult> {
    let n = xs.len();
    if n < 3 || n != ys.len() {
        return None;
    }

    let mx = mean(xs);
    let my = mean(ys);

    let mut ssxx: f64 = 0.0;
    let mut ssxy: f64 = 0.0;
    let mut ssyy: f64 = 0.0;
    for i in 0..n {
        let dx = xs[i] - mx;
        let dy = ys[i] - my;
        ssxx += dx * dx;
        ssxy += dx * dy;
        ssyy += dy * dy;
    }

    if ssxx == 0.0 {
        return None;
    }

    let slope = ssxy / ssxx;
    let intercept = my - slope * mx;
    let r_squared = if ssyy > 0.0 {
        (ssxy * ssxy) / (ssxx * ssyy)
    } else {
        0.0
    };

    let sse: f64 = xs
        .iter()
        .zip(ys.iter())
        .map(|(&x, &y)| {
            let predicted = intercept + slope * x;
            (y - predicted).powi(2)
        })
        .sum();
    let mse = sse / (n - 2) as f64;
    let slope_se = (mse / ssxx).sqrt();

    Some(OlsResult {
        slope,
        intercept,
        r_squared,
        slope_se,
    })
}

// ── T-critical lookup ───────────────────────────────────────────────

/// Two-tailed t-critical value for 95% CI.
fn t_critical_95(df: usize) -> f64 {
    const TABLE: &[(usize, f64)] = &[
        (1, 12.706),
        (2, 4.303),
        (3, 3.182),
        (4, 2.776),
        (5, 2.571),
        (6, 2.447),
        (7, 2.365),
        (8, 2.306),
        (9, 2.262),
        (10, 2.228),
        (15, 2.131),
        (20, 2.086),
        (30, 2.042),
        (60, 2.000),
        (120, 1.980),
    ];
    // Exact match.
    for &(d, t) in TABLE {
        if d == df {
            return t;
        }
    }
    // Largest entry ≤ df.
    let mut best = 1.96_f64; // fallback to z
    for &(d, t) in TABLE {
        if d <= df {
            best = t;
        }
    }
    best
}

// ── Trend fitting ───────────────────────────────────────────────────

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TrendLine {
    pub slope: f64,
    pub ci_lower: f64,
    pub ci_upper: f64,
    pub r_squared: f64,
}

// r[impl stats.trend-fitting]
/// Fit an OLS trend line with a 95% CI on the slope.
pub fn fit_trend(xs: &[f64], ys: &[f64]) -> Option<TrendLine> {
    let ols = ols_regression(xs, ys)?;
    let df = xs.len() - 2;
    let t = t_critical_95(df);
    Some(TrendLine {
        slope: round4(ols.slope),
        ci_lower: round4(ols.slope - t * ols.slope_se),
        ci_upper: round4(ols.slope + t * ols.slope_se),
        r_squared: round4(ols.r_squared),
    })
}

// ── Seeded RNG (xorshift32) ────────────────────────────────────────

/// Xorshift32 PRNG matching the TypeScript implementation exactly.
struct Xorshift32 {
    state: u32,
}

impl Xorshift32 {
    fn new(seed: u32) -> Self {
        let state = if seed == 0 { 1 } else { seed };
        Self { state }
    }

    /// Returns a value in [0.0, 1.0).
    fn next_f64(&mut self) -> f64 {
        self.state ^= self.state << 13;
        self.state ^= self.state >> 17;
        self.state ^= self.state << 5;
        self.state as f64 / 0xFFFF_FFFF_u32 as f64
    }
}

// ── Bootstrap CI ────────────────────────────────────────────────────

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConfidenceInterval {
    pub lower: f64,
    pub upper: f64,
}

// r[impl stats.bootstrap-ci]
/// Bootstrap confidence interval (95%, percentile method).
///
/// `stat_fn` receives a **sorted** sample and returns the statistic.
/// Seed is `42 + values.len()` for reproducibility matching the TS implementation.
pub fn bootstrap_ci(
    values: &[f64],
    stat_fn: fn(&[f64]) -> f64,
    n_resamples: usize,
) -> Option<ConfidenceInterval> {
    if values.len() < 2 {
        return None;
    }
    let seed = 42 + values.len() as u32;
    let mut rng = Xorshift32::new(seed);
    let n = values.len();
    let mut estimates = Vec::with_capacity(n_resamples);

    for _ in 0..n_resamples {
        let mut sample = Vec::with_capacity(n);
        for _ in 0..n {
            let idx = (rng.next_f64() * n as f64).floor() as usize;
            // Clamp in case of floating-point edge.
            let idx = idx.min(n - 1);
            sample.push(values[idx]);
        }
        sample.sort_by(|a, b| a.partial_cmp(b).unwrap());
        estimates.push(stat_fn(&sample));
    }
    estimates.sort_by(|a, b| a.partial_cmp(b).unwrap());

    Some(ConfidenceInterval {
        lower: round2(percentile(&estimates, 2.5)),
        upper: round2(percentile(&estimates, 97.5)),
    })
}

// ── Cohen's d ───────────────────────────────────────────────────────

// r[impl stats.cohens-d]
/// Pooled Cohen's d effect size: (mean_b − mean_a) / pooled_sd.
/// Returns 0.0 if either group has fewer than 2 values or pooled SD is zero.
pub fn cohens_d(a: &[f64], b: &[f64]) -> f64 {
    if a.len() < 2 || b.len() < 2 {
        return 0.0;
    }
    let ma = mean(a);
    let mb = mean(b);
    let va = variance(a);
    let vb = variance(b);
    let pooled_var =
        ((a.len() - 1) as f64 * va + (b.len() - 1) as f64 * vb) / (a.len() + b.len() - 2) as f64;
    let pooled_sd = pooled_var.sqrt();
    if pooled_sd == 0.0 {
        return 0.0;
    }
    (mb - ma) / pooled_sd
}

// ── Rolling average ─────────────────────────────────────────────────

// r[impl stats.rolling-average]
/// Trailing rolling average with the given window size.
/// `None` entries are skipped; if all values in a window are `None`, the result is `None`.
pub fn rolling_average(values: &[Option<f64>], window: usize) -> Vec<Option<f64>> {
    let mut result = Vec::with_capacity(values.len());
    for i in 0..values.len() {
        let start = (i + 1).saturating_sub(window);
        let window_vals: Vec<f64> = (start..=i).filter_map(|j| values[j]).collect();
        if window_vals.is_empty() {
            result.push(None);
        } else {
            result.push(Some(round2(mean(&window_vals))));
        }
    }
    result
}

// ── Changepoint detection ───────────────────────────────────────────

/// A detected changepoint in a time series where the linear slope shifts.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Changepoint {
    /// Index in the time series where the break occurs (first point of the new regime).
    pub index: usize,
    /// OLS slope of the segment before the break.
    pub slope_before: f64,
    /// OLS slope of the segment after the break.
    pub slope_after: f64,
}

/// Minimum points required in each segment for a valid split.
const CP_MIN_SEGMENT: usize = 3;

/// Residual sum of squares for an OLS fit.
fn compute_rss(xs: &[f64], ys: &[f64]) -> f64 {
    let n = xs.len();
    if n < 3 {
        return 0.0;
    }
    let ols = match ols_regression(xs, ys) {
        Some(o) => o,
        None => return 0.0,
    };
    xs.iter()
        .zip(ys.iter())
        .map(|(&x, &y)| {
            let pred = ols.intercept + ols.slope * x;
            (y - pred).powi(2)
        })
        .sum()
}

// r[impl stats.changepoint-bic]
/// BIC score for a regression model.
///
/// `rss` = residual sum of squares, `n` = sample size, `k` = number of free parameters.
fn bic_score(rss: f64, n: usize, k: usize) -> f64 {
    let rss = rss.max(1e-15); // avoid ln(0)
    n as f64 * (rss / n as f64).ln() + k as f64 * (n as f64).ln()
}

// r[impl stats.changepoint-detection]
/// Detect changepoints in a time series using binary segmentation with BIC.
///
/// Finds up to `max_changepoints` locations where the linear slope shifts significantly.
/// Uses piecewise OLS regression: a split is accepted only if the two-segment model
/// has a lower BIC than the single-segment model (the penalty prevents overfitting).
pub fn detect_changepoints(xs: &[f64], ys: &[f64], max_changepoints: usize) -> Vec<Changepoint> {
    assert_eq!(xs.len(), ys.len());
    let mut result = Vec::new();
    find_changepoints_recursive(xs, ys, 0, &mut result, max_changepoints);
    result.sort_by_key(|c| c.index);
    result
}

fn find_changepoints_recursive(
    xs: &[f64],
    ys: &[f64],
    offset: usize,
    result: &mut Vec<Changepoint>,
    remaining: usize,
) {
    let n = xs.len();
    if remaining == 0 || n < 2 * CP_MIN_SEGMENT {
        return;
    }

    let total_rss = compute_rss(xs, ys);
    // Null model: single line, k=2 (slope + intercept)
    let bic_null = bic_score(total_rss, n, 2);

    let mut best_bic = bic_null;
    let mut best_split = None;

    // Try every candidate split point
    for k in CP_MIN_SEGMENT..=(n - CP_MIN_SEGMENT) {
        let rss_left = compute_rss(&xs[..k], &ys[..k]);
        let rss_right = compute_rss(&xs[k..], &ys[k..]);
        // Split model: two lines + split position, k=5
        let split_bic = bic_score(rss_left + rss_right, n, 5);
        if split_bic < best_bic {
            best_bic = split_bic;
            best_split = Some(k);
        }
    }

    // Require meaningful BIC improvement (at least 10 units — "very strong
    // evidence" on the Kass–Raftery scale) to avoid flagging minor wiggles.
    const MIN_BIC_IMPROVEMENT: f64 = 10.0;

    if let Some(k) = best_split {
        if bic_null - best_bic < MIN_BIC_IMPROVEMENT {
            return;
        }

        let slope_before = ols_regression(&xs[..k], &ys[..k])
            .map(|o| round4(o.slope))
            .unwrap_or(0.0);
        let slope_after = ols_regression(&xs[k..], &ys[k..])
            .map(|o| round4(o.slope))
            .unwrap_or(0.0);

        result.push(Changepoint {
            index: offset + k,
            slope_before,
            slope_after,
        });

        // Recurse on both halves
        find_changepoints_recursive(&xs[..k], &ys[..k], offset, result, remaining - 1);
        find_changepoints_recursive(&xs[k..], &ys[k..], offset + k, result, remaining - 1);
    }
}

// ── Tests ───────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    fn approx_eq(a: f64, b: f64, eps: f64) -> bool {
        (a - b).abs() < eps
    }

    // ── Rounding ────────────────────────────────────────────────────

    #[test]
    fn round2_works() {
        assert_eq!(round2(1.236), 1.24);
        assert_eq!(round2(3.14159), 3.14);
        assert_eq!(round2(-2.555), -2.56);
    }

    #[test]
    fn round4_works() {
        assert_eq!(round4(1.00005), 1.0001);
        assert_eq!(round4(3.14159265), 3.1416);
    }

    // ── Percentile ──────────────────────────────────────────────────

    // r[verify stats.percentile]
    #[test]
    fn percentile_empty() {
        assert_eq!(percentile(&[], 50.0), 0.0);
    }

    // r[verify stats.percentile]
    #[test]
    fn percentile_single_element() {
        assert_eq!(percentile(&[7.0], 0.0), 7.0);
        assert_eq!(percentile(&[7.0], 50.0), 7.0);
        assert_eq!(percentile(&[7.0], 100.0), 7.0);
    }

    // r[verify stats.percentile]
    #[test]
    fn percentile_interpolation() {
        let data = vec![1.0, 2.0, 3.0, 4.0, 5.0];
        assert_eq!(percentile(&data, 0.0), 1.0);
        assert_eq!(percentile(&data, 25.0), 2.0);
        assert_eq!(percentile(&data, 50.0), 3.0);
        assert_eq!(percentile(&data, 75.0), 4.0);
        assert_eq!(percentile(&data, 100.0), 5.0);
    }

    // r[verify stats.percentile]
    #[test]
    fn percentile_interpolates_between_values() {
        let data = vec![10.0, 20.0, 30.0, 40.0];
        // p=50 → idx = 0.5 * 3 = 1.5 → lerp(20, 30, 0.5) = 25
        assert_eq!(percentile(&data, 50.0), 25.0);
    }

    // r[verify stats.median]
    #[test]
    fn median_of_odd_count() {
        let data = vec![1.0, 3.0, 5.0];
        assert_eq!(median(&data), 3.0);
    }

    // r[verify stats.median]
    #[test]
    fn median_of_even_count() {
        let data = vec![1.0, 2.0, 3.0, 4.0];
        assert_eq!(median(&data), 2.5);
    }

    // ── Mean / variance / stddev ────────────────────────────────────

    // r[verify stats.mean]
    #[test]
    fn mean_empty() {
        assert_eq!(mean(&[]), 0.0);
    }

    // r[verify stats.mean]
    #[test]
    fn mean_basic() {
        assert_eq!(mean(&[2.0, 4.0, 6.0]), 4.0);
    }

    // r[verify stats.variance]
    #[test]
    fn variance_less_than_2() {
        assert_eq!(variance(&[]), 0.0);
        assert_eq!(variance(&[5.0]), 0.0);
    }

    // r[verify stats.variance]
    #[test]
    fn variance_known() {
        // [2, 4, 4, 4, 5, 5, 7, 9] → mean=5, sample var = 4.571428...
        let data = vec![2.0, 4.0, 4.0, 4.0, 5.0, 5.0, 7.0, 9.0];
        let v = variance(&data);
        assert!(approx_eq(v, 4.571428571, 1e-6));
    }

    #[test]
    fn stddev_known() {
        let data = vec![2.0, 4.0, 4.0, 4.0, 5.0, 5.0, 7.0, 9.0];
        let sd = stddev(&data);
        assert!(approx_eq(sd, 4.571428571_f64.sqrt(), 1e-6));
    }

    // ── Pearson skewness ─────────────────────────────────────────────

    // r[verify stats.pearson-skewness]
    #[test]
    fn pearson_skewness_symmetric() {
        // Symmetric data → skewness ≈ 0
        let data = vec![1.0, 2.0, 3.0, 4.0, 5.0];
        let mut sorted = data.clone();
        sorted.sort_by(|a, b| a.partial_cmp(b).unwrap());
        assert!(approx_eq(pearson_skewness(&data, &sorted), 0.0, 1e-10));
    }

    // r[verify stats.pearson-skewness]
    #[test]
    fn pearson_skewness_right_skewed() {
        // Right-skewed: mean > median → positive skewness
        let data = vec![1.0, 1.0, 1.0, 1.0, 1.0, 10.0];
        let mut sorted = data.clone();
        sorted.sort_by(|a, b| a.partial_cmp(b).unwrap());
        // mean = 2.5, median = 1.0, sd > 0 → positive
        assert!(pearson_skewness(&data, &sorted) > 0.0);
    }

    // r[verify stats.pearson-skewness]
    #[test]
    fn pearson_skewness_zero_stddev() {
        let data = vec![5.0, 5.0, 5.0];
        assert_eq!(pearson_skewness(&data, &data), 0.0);
    }

    // r[verify stats.pearson-skewness]
    #[test]
    fn pearson_skewness_too_few() {
        assert_eq!(pearson_skewness(&[1.0], &[1.0]), 0.0);
    }

    // ── Histogram ───────────────────────────────────────────────────

    // r[verify stats.histogram]
    #[test]
    fn histogram_basic() {
        let values = vec![0.5, 1.5, 2.5, 3.5, 4.5, 5.5, 10.0];
        let bins = build_histogram(&values, 2.0, 10.0);
        // Bins: [0,2), [2,4), [4,6), [6,8), [8,10), [10,12)
        assert_eq!(bins.len(), 6);
        // 0.5→idx0, 1.5→idx0, 2.5→idx1, 3.5→idx1, 4.5→idx2, 5.5→idx2, 10.0→idx5(clamped)
        assert_eq!(bins[0].count, 2); // 0.5, 1.5
        assert_eq!(bins[1].count, 2); // 2.5, 3.5
        assert_eq!(bins[2].count, 2); // 4.5, 5.5
        assert_eq!(bins[3].count, 0);
        assert_eq!(bins[4].count, 0);
        assert_eq!(bins[5].count, 1); // 10.0 clamped to last
    }

    // r[verify stats.histogram]
    #[test]
    fn histogram_empty() {
        let bins = build_histogram(&[], 1.0, 5.0);
        assert_eq!(bins.len(), 6);
        assert!(bins.iter().all(|b| b.count == 0));
    }

    // ── OLS regression ──────────────────────────────────────────────

    // r[verify stats.ols-regression]
    #[test]
    fn ols_too_few_points() {
        assert!(ols_regression(&[1.0, 2.0], &[1.0, 2.0]).is_none());
    }

    // r[verify stats.ols-regression]
    #[test]
    fn ols_perfect_line() {
        // y = 2x + 1
        let xs = vec![1.0, 2.0, 3.0, 4.0, 5.0];
        let ys = vec![3.0, 5.0, 7.0, 9.0, 11.0];
        let result = ols_regression(&xs, &ys).unwrap();
        assert!(approx_eq(result.slope, 2.0, 1e-10));
        assert!(approx_eq(result.intercept, 1.0, 1e-10));
        assert!(approx_eq(result.r_squared, 1.0, 1e-10));
        assert!(approx_eq(result.slope_se, 0.0, 1e-10));
    }

    // r[verify stats.ols-regression]
    #[test]
    fn ols_noisy_data() {
        let xs = vec![0.0, 1.0, 2.0, 3.0, 4.0];
        let ys = vec![0.1, 1.9, 4.1, 5.9, 8.1];
        let result = ols_regression(&xs, &ys).unwrap();
        // Approximately y = 2x + 0.1
        assert!(approx_eq(result.slope, 2.0, 0.1));
        assert!(result.r_squared > 0.99);
        assert!(result.slope_se > 0.0);
    }

    // r[verify stats.ols-regression]
    #[test]
    fn ols_constant_x_returns_none() {
        let xs = vec![3.0, 3.0, 3.0];
        let ys = vec![1.0, 2.0, 3.0];
        assert!(ols_regression(&xs, &ys).is_none());
    }

    // ── Trend fitting ───────────────────────────────────────────────

    // r[verify stats.trend-fitting]
    #[test]
    fn fit_trend_perfect_line() {
        let xs = vec![0.0, 1.0, 2.0, 3.0, 4.0];
        let ys = vec![3.0, 5.0, 7.0, 9.0, 11.0];
        let trend = fit_trend(&xs, &ys).unwrap();
        assert_eq!(trend.slope, 2.0);
        assert_eq!(trend.r_squared, 1.0);
        // CI should be tight around 2.0 for a perfect fit.
        assert!(approx_eq(trend.ci_lower, 2.0, 0.001));
        assert!(approx_eq(trend.ci_upper, 2.0, 0.001));
    }

    // r[verify stats.trend-fitting]
    #[test]
    fn fit_trend_too_few_points() {
        assert!(fit_trend(&[1.0, 2.0], &[1.0, 2.0]).is_none());
    }

    // ── Xorshift32 RNG ──────────────────────────────────────────────

    #[test]
    fn xorshift32_deterministic() {
        let mut rng1 = Xorshift32::new(42);
        let mut rng2 = Xorshift32::new(42);
        for _ in 0..100 {
            assert_eq!(rng1.next_f64(), rng2.next_f64());
        }
    }

    #[test]
    fn xorshift32_in_range() {
        let mut rng = Xorshift32::new(123);
        for _ in 0..1000 {
            let v = rng.next_f64();
            assert!((0.0..1.0).contains(&v));
        }
    }

    #[test]
    fn xorshift32_seed_zero_uses_one() {
        let mut rng = Xorshift32::new(0);
        let mut rng_one = Xorshift32::new(1);
        assert_eq!(rng.next_f64(), rng_one.next_f64());
    }

    // ── Bootstrap CI ────────────────────────────────────────────────

    // r[verify stats.bootstrap-ci]
    #[test]
    fn bootstrap_ci_too_few() {
        assert!(bootstrap_ci(&[1.0], median, 1000).is_none());
    }

    // r[verify stats.bootstrap-ci]
    #[test]
    fn bootstrap_ci_deterministic() {
        let data = vec![1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0, 9.0, 10.0];
        let ci1 = bootstrap_ci(&data, median, 1000).unwrap();
        let ci2 = bootstrap_ci(&data, median, 1000).unwrap();
        assert_eq!(ci1.lower, ci2.lower);
        assert_eq!(ci1.upper, ci2.upper);
    }

    // r[verify stats.bootstrap-ci]
    #[test]
    fn bootstrap_ci_reasonable_bounds() {
        let data = vec![1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0, 9.0, 10.0];
        let ci = bootstrap_ci(&data, median, 1000).unwrap();
        // Median is 5.5; CI should bracket it.
        assert!(ci.lower <= 5.5);
        assert!(ci.upper >= 5.5);
        // CI should be within the data range.
        assert!(ci.lower >= 1.0);
        assert!(ci.upper <= 10.0);
    }

    // ── Cohen's d ───────────────────────────────────────────────────

    // r[verify stats.cohens-d]
    #[test]
    fn cohens_d_too_few() {
        assert_eq!(cohens_d(&[1.0], &[2.0, 3.0]), 0.0);
        assert_eq!(cohens_d(&[1.0, 2.0], &[3.0]), 0.0);
    }

    // r[verify stats.cohens-d]
    #[test]
    fn cohens_d_identical_groups() {
        let a = vec![5.0, 5.0, 5.0];
        let b = vec![5.0, 5.0, 5.0];
        assert_eq!(cohens_d(&a, &b), 0.0);
    }

    // r[verify stats.cohens-d]
    #[test]
    fn cohens_d_known_effect() {
        // Two groups with known mean difference and variance.
        let a = vec![2.0, 4.0, 6.0]; // mean=4, var=4
        let b = vec![8.0, 10.0, 12.0]; // mean=10, var=4
        let d = cohens_d(&a, &b);
        // pooled_var = (2*4 + 2*4) / 4 = 4, pooled_sd = 2
        // d = (10 - 4) / 2 = 3.0
        assert!(approx_eq(d, 3.0, 1e-10));
    }

    // r[verify stats.cohens-d]
    #[test]
    fn cohens_d_sign_convention() {
        // b > a → positive d
        let a = vec![1.0, 2.0, 3.0];
        let b = vec![4.0, 5.0, 6.0];
        assert!(cohens_d(&a, &b) > 0.0);
        // Reverse → negative d
        assert!(cohens_d(&b, &a) < 0.0);
    }

    // ── Rolling average ─────────────────────────────────────────────

    // r[verify stats.rolling-average]
    #[test]
    fn rolling_average_basic() {
        let vals = vec![Some(1.0), Some(2.0), Some(3.0), Some(4.0), Some(5.0)];
        let result = rolling_average(&vals, 3);
        // i=0: [1] → 1.0
        // i=1: [1,2] → 1.5
        // i=2: [1,2,3] → 2.0
        // i=3: [2,3,4] → 3.0
        // i=4: [3,4,5] → 4.0
        assert_eq!(result[0], Some(1.0));
        assert_eq!(result[1], Some(1.5));
        assert_eq!(result[2], Some(2.0));
        assert_eq!(result[3], Some(3.0));
        assert_eq!(result[4], Some(4.0));
    }

    // r[verify stats.rolling-average]
    #[test]
    fn rolling_average_skips_none() {
        let vals = vec![Some(1.0), None, Some(3.0), Some(4.0)];
        let result = rolling_average(&vals, 3);
        // i=0: [1] → 1.0
        // i=1: [1] → 1.0 (None skipped)
        // i=2: [1, 3] → 2.0 (None skipped)
        // i=3: [3, 4] → 3.5 (None skipped)
        assert_eq!(result[0], Some(1.0));
        assert_eq!(result[1], Some(1.0));
        assert_eq!(result[2], Some(2.0));
        assert_eq!(result[3], Some(3.5));
    }

    // r[verify stats.rolling-average]
    #[test]
    fn rolling_average_all_none() {
        let vals = vec![None, None, None];
        let result = rolling_average(&vals, 2);
        assert!(result.iter().all(|v| v.is_none()));
    }

    // ── Gini coefficient ──────────────────────────────────────────────

    // r[verify stats.gini-coefficient]
    #[test]
    fn gini_all_equal() {
        assert_eq!(gini_coefficient(&[5.0, 5.0, 5.0, 5.0]), 0.0);
    }

    // r[verify stats.gini-coefficient]
    #[test]
    fn gini_maximum_inequality() {
        // All value in last element: G = (n-1)/n
        let data = vec![0.0, 0.0, 0.0, 0.0, 100.0];
        let g = gini_coefficient(&data);
        assert!(approx_eq(g, 4.0 / 5.0, 1e-10));
    }

    // r[verify stats.gini-coefficient]
    #[test]
    fn gini_known_value() {
        // [1,2,3,4,5] → G = 4/15
        let data = vec![1.0, 2.0, 3.0, 4.0, 5.0];
        let g = gini_coefficient(&data);
        assert!(approx_eq(g, 4.0 / 15.0, 1e-10));
    }

    // r[verify stats.gini-coefficient]
    #[test]
    fn gini_empty() {
        assert_eq!(gini_coefficient(&[]), 0.0);
    }

    // r[verify stats.gini-coefficient]
    #[test]
    fn gini_single() {
        assert_eq!(gini_coefficient(&[42.0]), 0.0);
    }

    // r[verify stats.gini-coefficient]
    #[test]
    fn gini_all_zero() {
        assert_eq!(gini_coefficient(&[0.0, 0.0, 0.0]), 0.0);
    }

    // ── Pareto ratio ────────────────────────────────────────────────

    // r[verify stats.pareto-ratio]
    #[test]
    fn pareto_concentrated() {
        // [100, 1, 1, 1, 1] → 100 is 96% of total, so 1 file = 0.2
        let data = vec![100.0, 1.0, 1.0, 1.0, 1.0];
        assert!(approx_eq(pareto_ratio(&data, 0.8), 0.2, 1e-10));
    }

    // r[verify stats.pareto-ratio]
    #[test]
    fn pareto_all_equal() {
        // 10 equal values → need 8 of 10 to reach 80% → 0.8
        let data = vec![10.0; 10];
        assert!(approx_eq(pareto_ratio(&data, 0.8), 0.8, 1e-10));
    }

    // r[verify stats.pareto-ratio]
    #[test]
    fn pareto_empty() {
        assert_eq!(pareto_ratio(&[], 0.8), 0.0);
    }

    // r[verify stats.pareto-ratio]
    #[test]
    fn pareto_single() {
        assert!(approx_eq(pareto_ratio(&[42.0], 0.8), 1.0, 1e-10));
    }

    // r[verify stats.pareto-ratio]
    #[test]
    fn pareto_all_zero() {
        assert_eq!(pareto_ratio(&[0.0, 0.0, 0.0], 0.8), 0.0);
    }

    // ── Changepoint detection ────────────────────────────────────────

    // r[verify stats.changepoint-detection]
    #[test]
    fn changepoint_perfect_line_has_none() {
        // y = 2x + 1 — no kink
        let xs: Vec<f64> = (0..20).map(|i| i as f64).collect();
        let ys: Vec<f64> = xs.iter().map(|&x| 2.0 * x + 1.0).collect();
        let cps = detect_changepoints(&xs, &ys, 3);
        assert!(cps.is_empty());
    }

    // r[verify stats.changepoint-detection]
    #[test]
    fn changepoint_v_shape() {
        // Decreasing then increasing — clear kink at the middle
        let n = 20;
        let xs: Vec<f64> = (0..n).map(|i| i as f64).collect();
        let ys: Vec<f64> = xs
            .iter()
            .map(|&x| if x < 10.0 { 100.0 - 5.0 * x } else { -50.0 + 10.0 * x })
            .collect();
        let cps = detect_changepoints(&xs, &ys, 3);
        assert!(!cps.is_empty(), "should detect at least one changepoint");
        // The changepoint should be near the middle (index 10, give or take 1)
        let cp = &cps[0];
        assert!(
            (8..=12).contains(&cp.index),
            "expected changepoint near 10, got {}",
            cp.index
        );
        // Slope before should be negative, slope after positive
        assert!(cp.slope_before < 0.0, "slope_before should be negative");
        assert!(cp.slope_after > 0.0, "slope_after should be positive");
    }

    // r[verify stats.changepoint-detection]
    #[test]
    fn changepoint_flat_data() {
        let xs: Vec<f64> = (0..15).map(|i| i as f64).collect();
        let ys = vec![5.0; 15];
        let cps = detect_changepoints(&xs, &ys, 3);
        assert!(cps.is_empty());
    }

    // r[verify stats.changepoint-detection]
    #[test]
    fn changepoint_too_few_points() {
        let xs = vec![0.0, 1.0, 2.0, 3.0, 4.0];
        let ys = vec![0.0, 1.0, 10.0, 11.0, 12.0];
        // Only 5 points — less than 2*MIN_SEGMENT(3) = 6
        let cps = detect_changepoints(&xs, &ys, 3);
        assert!(cps.is_empty());
    }

    // r[verify stats.changepoint-detection]
    #[test]
    fn changepoint_step_function() {
        // Flat at 0, then flat at 100 — sharp step
        let xs: Vec<f64> = (0..20).map(|i| i as f64).collect();
        let ys: Vec<f64> = xs
            .iter()
            .map(|&x| if x < 10.0 { 0.0 } else { 100.0 })
            .collect();
        let cps = detect_changepoints(&xs, &ys, 3);
        assert!(!cps.is_empty(), "should detect the step");
    }

    // ── Rolling average ─────────────────────────────────────────────

    // r[verify stats.rolling-average]
    #[test]
    fn rolling_average_window_1() {
        let vals = vec![Some(10.0), Some(20.0), Some(30.0)];
        let result = rolling_average(&vals, 1);
        assert_eq!(result[0], Some(10.0));
        assert_eq!(result[1], Some(20.0));
        assert_eq!(result[2], Some(30.0));
    }
}
