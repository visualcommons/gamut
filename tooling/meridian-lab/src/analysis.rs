//! From measured rows to BD-rates.

use std::collections::BTreeMap;

use rd_harness::{RdCurve, RdPoint, bd_rate};

/// The header of `measure`'s output.
pub const RD_HEADER: &str =
    "image,size,variant,arm,distance,bytes,cpu_ms,ssimulacra2,butteraugli,cvvdp";

const COMPARE_HEADER: &str = "size,variant,arm,metric,images,mean_pct,ci95_lo,ci95_hi,median_pct,\
     min_pct,max_pct,worst_image,cpu_ratio";

/// The metrics, by column. In all of [`Curve`]'s scores higher is better, so Butteraugli's distance
/// is negated.
const METRICS: [(&str, usize, f64); 3] = [
    ("ssimulacra2", 7, 1.0),
    ("butteraugli", 8, -1.0),
    ("cvvdp", 9, 1.0),
];

/// How often the images are drawn anew for the interval, and the seed of the draws.
const RESAMPLES: usize = 10_000;
const SEED: u64 = 1440;

/// One image at one size, variant and arm.
#[derive(Default)]
struct Curve {
    cpu_ms: f64,
    points: [Vec<RdPoint>; METRICS.len()],
}

/// SplitMix64 (Steele, Lea and Flood, 2014).
struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

fn mean(values: impl ExactSizeIterator<Item = f64>) -> f64 {
    let n = values.len() as f64;
    values.sum::<f64>() / n
}

/// The bootstrap 95% interval of the mean: the images are drawn with replacement, and the interval
/// holds the middle 95% of the means. It is paired, since each value already compares two arms on
/// one image.
fn interval(values: &[f64]) -> (f64, f64) {
    let mut random = Random(SEED);
    let mut means: Vec<f64> = (0..RESAMPLES)
        .map(|_| mean((0..values.len()).map(|_| values[random.below(values.len())])))
        .collect();
    means.sort_by(f64::total_cmp);
    (
        means[RESAMPLES * 25 / 1000],
        means[RESAMPLES * 975 / 1000 - 1],
    )
}

/// Size, variant and arm.
type Key<'a> = (&'a str, &'a str, &'a str);

fn curves(csv: &str) -> Result<BTreeMap<Key<'_>, BTreeMap<&str, Curve>>, String> {
    let mut lines = csv.lines();
    if lines.next() != Some(RD_HEADER) {
        return Err("not the output of `measure`".to_owned());
    }
    let mut curves: BTreeMap<_, BTreeMap<_, Curve>> = BTreeMap::new();
    for line in lines {
        let row: Vec<&str> = line.split(',').collect();
        let number = |column: usize| -> Result<f64, String> {
            let field = row
                .get(column)
                .ok_or_else(|| format!("short row: {line}"))?;
            field.parse().map_err(|_| format!("no number: {line}"))
        };
        let (bytes, cpu_ms) = (number(5)?, number(6)?);
        let curve = curves
            .entry((row[1], row[2], row[3]))
            .or_default()
            .entry(row[0])
            .or_default();
        curve.cpu_ms += cpu_ms;
        for (points, (_, column, sign)) in curve.points.iter_mut().zip(METRICS) {
            points.push(RdPoint::new(bytes, sign * number(column)?));
        }
    }
    Ok(curves)
}

/// The BD-rate of every arm against `anchor`, per size, variant and metric: taken on each image,
/// then averaged. Fails if the two did not measure the same images, or an image has no BD-rate.
pub fn compare(csv: &str, anchor: &str) -> Result<String, String> {
    let curves = curves(csv)?;
    let mut out = format!("{COMPARE_HEADER}\n");
    for (&(size, variant, arm), test) in &curves {
        if arm == anchor {
            continue;
        }
        let place = format!("{arm} at {size} {variant}");
        let base = curves
            .get(&(size, variant, anchor))
            .ok_or_else(|| format!("{place}: {anchor} was not measured"))?;
        if !base.keys().eq(test.keys()) {
            return Err(format!("{place}: not the images of {anchor}"));
        }
        let cpu = |curves: &BTreeMap<&str, Curve>| curves.values().map(|c| c.cpu_ms).sum::<f64>();
        let cpu_ratio = cpu(test) / cpu(base);
        for (metric, (name, ..)) in METRICS.iter().enumerate() {
            let mut rates = Vec::new();
            for ((image, a), t) in base.iter().zip(test.values()) {
                let curve = |c: &Curve| RdCurve::new(c.points[metric].iter().copied());
                let rate = bd_rate(&curve(a), &curve(t))
                    .map_err(|e| format!("{place}, {image}, {name}: {e}"))?;
                rates.push((rate.percent, *image));
            }
            rates.sort_by(|a, b| a.0.total_cmp(&b.0));
            let values: Vec<f64> = rates.iter().map(|r| r.0).collect();
            let n = values.len();
            let (lo, hi) = interval(&values);
            let median = f64::midpoint(values[(n - 1) / 2], values[n / 2]);
            let (max, worst) = rates[n - 1];
            out += &format!(
                "{size},{variant},{arm},{name},{n},{:.2},{lo:.2},{hi:.2},{median:.2},{:.2},{max:.2},\
                 {worst},{cpu_ratio:.2}\n",
                mean(values.iter().copied()),
                values[0],
            );
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Rows of `arm` whose files are `scale` times as large as the anchor's at the same scores.
    fn rows(image: &str, arm: &str, scale: f64) -> String {
        [(4000.0, 90.0, 0.5, 9.8), (1000.0, 70.0, 2.0, 9.0)]
            .map(|(bytes, s, b, c)| {
                format!(
                    "{image},full,srgb-8,{arm},1,{},50,{s},{b},{c}\n",
                    bytes * scale
                )
            })
            .concat()
    }

    #[test]
    fn a_file_of_the_same_quality_and_a_tenth_more_bytes_is_ten_percent_worse() {
        let csv = [
            format!("{RD_HEADER}\n"),
            rows("a", "old", 1.0),
            rows("b", "old", 3.0),
            rows("a", "new", 1.1),
            rows("b", "new", 3.3),
        ]
        .concat();
        let expected: String = ["ssimulacra2", "butteraugli", "cvvdp"]
            .map(|metric| {
                format!("full,srgb-8,new,{metric},2,10.00,10.00,10.00,10.00,10.00,10.00,b,1.00\n")
            })
            .concat();
        let compared = compare(&csv, "old").unwrap();
        let body = compared
            .strip_prefix(&format!("{COMPARE_HEADER}\n"))
            .unwrap();
        assert_eq!(body.replace(",a,", ",b,"), expected);
    }

    #[test]
    fn arms_that_did_not_see_the_same_images_are_not_compared() {
        let csv = [
            format!("{RD_HEADER}\n"),
            rows("a", "old", 1.0),
            rows("b", "new", 1.0),
        ]
        .concat();
        assert!(compare(&csv, "old").unwrap_err().contains("not the images"));
        assert!(compare(&csv, "older").unwrap_err().contains("not measured"));
    }

    #[test]
    fn the_interval_holds_the_mean_and_narrows_with_more_images() {
        let few: Vec<f64> = (0..10).map(f64::from).collect();
        let many = few.repeat(16);
        let (lo, hi) = interval(&few);
        let (near_lo, near_hi) = interval(&many);
        // The standard error of the mean of 0..10 is 0.908.
        let half = 1.96 * 0.908;
        assert!((lo - (4.5 - half)).abs() < 0.15, "{lo}");
        assert!((hi - (4.5 + half)).abs() < 0.15, "{hi}");
        assert!((near_hi - near_lo - (hi - lo) / 4.0).abs() < 0.1);
        assert_eq!(interval(&[5.0; 4]), (5.0, 5.0));
    }
}
