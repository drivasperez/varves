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

/// Median of a **pre-sorted** slice.
pub fn median(sorted: &[f64]) -> f64 {
    percentile(sorted, 50.0)
}

/// Arithmetic mean. Returns 0.0 for an empty slice.
pub fn mean(values: &[f64]) -> f64 {
    if values.is_empty() {
        return 0.0;
    }
    values.iter().sum::<f64>() / values.len() as f64
}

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

/// Pearson's second skewness coefficient: 3(mean − median) / stddev.
/// Returns 0.0 if stddev is zero or fewer than 2 values.
pub fn pearson_skewness(values: &[f64], sorted: &[f64]) -> f64 {
    let sd = stddev(values);
    if sd == 0.0 || values.len() < 2 {
        return 0.0;
    }
    3.0 * (mean(values) - median(sorted)) / sd
}

// ── Histogram ───────────────────────────────────────────────────────

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HistogramBin {
    pub bin_start: f64,
    pub bin_end: f64,
    pub count: usize,
}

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

    #[test]
    fn percentile_empty() {
        assert_eq!(percentile(&[], 50.0), 0.0);
    }

    #[test]
    fn percentile_single_element() {
        assert_eq!(percentile(&[7.0], 0.0), 7.0);
        assert_eq!(percentile(&[7.0], 50.0), 7.0);
        assert_eq!(percentile(&[7.0], 100.0), 7.0);
    }

    #[test]
    fn percentile_interpolation() {
        let data = vec![1.0, 2.0, 3.0, 4.0, 5.0];
        assert_eq!(percentile(&data, 0.0), 1.0);
        assert_eq!(percentile(&data, 25.0), 2.0);
        assert_eq!(percentile(&data, 50.0), 3.0);
        assert_eq!(percentile(&data, 75.0), 4.0);
        assert_eq!(percentile(&data, 100.0), 5.0);
    }

    #[test]
    fn percentile_interpolates_between_values() {
        let data = vec![10.0, 20.0, 30.0, 40.0];
        // p=50 → idx = 0.5 * 3 = 1.5 → lerp(20, 30, 0.5) = 25
        assert_eq!(percentile(&data, 50.0), 25.0);
    }

    #[test]
    fn median_of_odd_count() {
        let data = vec![1.0, 3.0, 5.0];
        assert_eq!(median(&data), 3.0);
    }

    #[test]
    fn median_of_even_count() {
        let data = vec![1.0, 2.0, 3.0, 4.0];
        assert_eq!(median(&data), 2.5);
    }

    // ── Mean / variance / stddev ────────────────────────────────────

    #[test]
    fn mean_empty() {
        assert_eq!(mean(&[]), 0.0);
    }

    #[test]
    fn mean_basic() {
        assert_eq!(mean(&[2.0, 4.0, 6.0]), 4.0);
    }

    #[test]
    fn variance_less_than_2() {
        assert_eq!(variance(&[]), 0.0);
        assert_eq!(variance(&[5.0]), 0.0);
    }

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

    #[test]
    fn pearson_skewness_symmetric() {
        // Symmetric data → skewness ≈ 0
        let data = vec![1.0, 2.0, 3.0, 4.0, 5.0];
        let mut sorted = data.clone();
        sorted.sort_by(|a, b| a.partial_cmp(b).unwrap());
        assert!(approx_eq(pearson_skewness(&data, &sorted), 0.0, 1e-10));
    }

    #[test]
    fn pearson_skewness_right_skewed() {
        // Right-skewed: mean > median → positive skewness
        let data = vec![1.0, 1.0, 1.0, 1.0, 1.0, 10.0];
        let mut sorted = data.clone();
        sorted.sort_by(|a, b| a.partial_cmp(b).unwrap());
        // mean = 2.5, median = 1.0, sd > 0 → positive
        assert!(pearson_skewness(&data, &sorted) > 0.0);
    }

    #[test]
    fn pearson_skewness_zero_stddev() {
        let data = vec![5.0, 5.0, 5.0];
        assert_eq!(pearson_skewness(&data, &data), 0.0);
    }

    #[test]
    fn pearson_skewness_too_few() {
        assert_eq!(pearson_skewness(&[1.0], &[1.0]), 0.0);
    }

    // ── Histogram ───────────────────────────────────────────────────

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

    #[test]
    fn histogram_empty() {
        let bins = build_histogram(&[], 1.0, 5.0);
        assert_eq!(bins.len(), 6);
        assert!(bins.iter().all(|b| b.count == 0));
    }

    // ── OLS regression ──────────────────────────────────────────────

    #[test]
    fn ols_too_few_points() {
        assert!(ols_regression(&[1.0, 2.0], &[1.0, 2.0]).is_none());
    }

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

    #[test]
    fn ols_constant_x_returns_none() {
        let xs = vec![3.0, 3.0, 3.0];
        let ys = vec![1.0, 2.0, 3.0];
        assert!(ols_regression(&xs, &ys).is_none());
    }

    // ── Trend fitting ───────────────────────────────────────────────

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

    #[test]
    fn bootstrap_ci_too_few() {
        assert!(bootstrap_ci(&[1.0], median, 1000).is_none());
    }

    #[test]
    fn bootstrap_ci_deterministic() {
        let data = vec![1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0, 9.0, 10.0];
        let ci1 = bootstrap_ci(&data, median, 1000).unwrap();
        let ci2 = bootstrap_ci(&data, median, 1000).unwrap();
        assert_eq!(ci1.lower, ci2.lower);
        assert_eq!(ci1.upper, ci2.upper);
    }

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

    #[test]
    fn cohens_d_too_few() {
        assert_eq!(cohens_d(&[1.0], &[2.0, 3.0]), 0.0);
        assert_eq!(cohens_d(&[1.0, 2.0], &[3.0]), 0.0);
    }

    #[test]
    fn cohens_d_identical_groups() {
        let a = vec![5.0, 5.0, 5.0];
        let b = vec![5.0, 5.0, 5.0];
        assert_eq!(cohens_d(&a, &b), 0.0);
    }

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

    #[test]
    fn rolling_average_all_none() {
        let vals = vec![None, None, None];
        let result = rolling_average(&vals, 2);
        assert!(result.iter().all(|v| v.is_none()));
    }

    #[test]
    fn rolling_average_window_1() {
        let vals = vec![Some(10.0), Some(20.0), Some(30.0)];
        let result = rolling_average(&vals, 1);
        assert_eq!(result[0], Some(10.0));
        assert_eq!(result[1], Some(20.0));
        assert_eq!(result[2], Some(30.0));
    }
}
