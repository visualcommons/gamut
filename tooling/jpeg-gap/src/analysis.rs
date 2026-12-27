//! From measured rows to gaps: which reference is the better one, and how far gamut-jpeg is from it.

use std::collections::{BTreeMap, BTreeSet};

use rd_harness::{BdRate, NotComparable, RdCurve, RdPoint, bd_rate};

/// The header of `measure`'s output.
pub const RD_HEADER: &str = "set,image,layout,config,quality,bytes,ssimulacra2,butteraugli";

/// The metrics a BD-rate is taken over, in the order [`Curves`] holds them.
const METRICS: [&str; 2] = ["ssimulacra2", "butteraugli"];

/// The largest mean BD-rate that counts as within the target, in percent (issue #19).
const TARGET: f64 = 2.0;

/// One curve per metric and image, for each layout and configuration. A curve's score is
/// SSIMULACRA 2 itself, and minus the Butteraugli distance, so higher is better in both.
struct Curves(BTreeMap<(String, String), BTreeMap<String, [RdCurve; 2]>>);

/// A BD-rate per image, summarised.
struct Summary {
    mean: f64,
    median: f64,
    min: f64,
    max: f64,
    images: usize,
}

fn number(field: &str) -> f64 {
    field
        .parse()
        .unwrap_or_else(|_| panic!("{field:?} is no number"))
}

/// The rows of a CSV under `header`.
fn rows<'a>(csv: &'a str, header: &str) -> Vec<Vec<&'a str>> {
    let mut lines = csv.lines();
    assert_eq!(lines.next(), Some(header), "not the expected CSV");
    lines.map(|line| line.split(',').collect()).collect()
}

impl Curves {
    fn new(rd: &str) -> Self {
        let mut points: BTreeMap<_, BTreeMap<String, [Vec<RdPoint>; 2]>> = BTreeMap::new();
        for row in rows(rd, RD_HEADER) {
            let curves = points
                .entry((row[2].to_owned(), row[3].to_owned()))
                .or_default()
                .entry(row[1].to_owned())
                .or_default();
            let bytes = number(row[5]);
            curves[0].push(RdPoint::new(bytes, number(row[6])));
            curves[1].push(RdPoint::new(bytes, -number(row[7])));
        }
        let curves = |images: BTreeMap<String, [Vec<RdPoint>; 2]>| {
            images
                .into_iter()
                .map(|(image, curves)| (image, curves.map(RdCurve::new)))
                .collect()
        };
        Self(
            points
                .into_iter()
                .map(|(key, images)| (key, curves(images)))
                .collect(),
        )
    }

    /// The BD-rate of `test` against `anchor` on each image, in name order.
    fn compare(
        &self,
        layout: &str,
        metric: usize,
        anchor: &str,
        test: &str,
    ) -> Vec<Result<BdRate, NotComparable>> {
        let curves = |config: &str| {
            self.0
                .get(&(layout.to_owned(), config.to_owned()))
                .unwrap_or_else(|| panic!("{config} was not measured at {layout}"))
        };
        let (anchor, test) = (curves(anchor), curves(test));
        assert!(anchor.keys().eq(test.keys()), "the images differ");
        anchor
            .values()
            .zip(test.values())
            .map(|(a, t)| bd_rate(&a[metric], &t[metric]))
            .collect()
    }

    fn summary(&self, layout: &str, metric: usize, anchor: &str, test: &str) -> Summary {
        let mut percents: Vec<f64> = self
            .compare(layout, metric, anchor, test)
            .into_iter()
            .map(|bd| {
                bd.unwrap_or_else(|e| panic!("{test} against {anchor} at {layout}: {e}"))
                    .percent
            })
            .collect();
        percents.sort_by(f64::total_cmp);
        let n = percents.len();
        Summary {
            mean: percents.iter().sum::<f64>() / n as f64,
            median: (percents[(n - 1) / 2] + percents[n / 2]) / 2.0,
            min: percents[0],
            max: percents[n - 1],
            images: n,
        }
    }

    fn layouts(&self) -> BTreeSet<&str> {
        self.0.keys().map(|(layout, _)| layout.as_str()).collect()
    }

    fn configs(&self, layout: &str) -> Vec<&str> {
        self.0
            .keys()
            .filter(|(l, _)| l == layout)
            .map(|(_, config)| config.as_str())
            .collect()
    }
}

/// The encoder a configuration's name starts with.
fn family(config: &str) -> &str {
    config.split(':').next().unwrap_or(config)
}

const REFERENCES_HEADER: &str =
    "layout,metric,config,anchor,bd_rate_mean_pct,images,best_of_encoder,reference";

/// Chooses the references from the tuning set's rows. In each layout and metric every reference
/// configuration's mean BD-rate is taken against the first one in name order; each encoder's best
/// is its lowest, and the reference is the lowest of all.
pub fn references(tuning: &str) -> String {
    let curves = Curves::new(tuning);
    let mut out = format!("{REFERENCES_HEADER}\n");
    for layout in curves.layouts() {
        let configs: Vec<&str> = curves
            .configs(layout)
            .into_iter()
            .filter(|c| family(c) != "gamut")
            .collect();
        let anchor = configs[0];
        for (m, metric) in METRICS.iter().enumerate() {
            let means: Vec<(&str, Summary)> = configs
                .iter()
                .map(|&config| (config, curves.summary(layout, m, anchor, config)))
                .collect();
            let best = |of: Option<&str>| {
                means
                    .iter()
                    .filter(|(config, _)| of.is_none_or(|f| family(config) == f))
                    .min_by(|a, b| a.1.mean.total_cmp(&b.1.mean))
                    .map(|(config, _)| *config)
            };
            for (config, summary) in &means {
                let yes = |chosen| if chosen { "yes" } else { "no" };
                out.push_str(&format!(
                    "{layout},{metric},{config},{anchor},{:.2},{},{},{}\n",
                    summary.mean,
                    summary.images,
                    yes(best(Some(family(config))) == Some(config)),
                    yes(best(None) == Some(config)),
                ));
            }
        }
    }
    out
}

/// The gap of every gamut-jpeg configuration in `rd` to each encoder's best configuration, as
/// `references` chose them. `reference` marks the rows against the better of the two, which the
/// target is about; `within_target` is whether the mean is at most +2%.
pub fn gaps(references: &str, rd: &str) -> String {
    let curves = Curves::new(rd);
    let mut out = String::from(
        "layout,metric,config,anchor,reference,bd_rate_mean_pct,median,min,max,images,within_target\n",
    );
    for chosen in rows(references, REFERENCES_HEADER) {
        let &[layout, metric, anchor, _, _, _, "yes", reference] = chosen.as_slice() else {
            continue;
        };
        let m = METRICS
            .iter()
            .position(|&name| name == metric)
            .expect("a metric");
        for config in curves.configs(layout) {
            if family(config) != "gamut" {
                continue;
            }
            let s = curves.summary(layout, m, anchor, config);
            out.push_str(&format!(
                "{layout},{metric},{config},{anchor},{reference},{:.2},{:.2},{:.2},{:.2},{},{}\n",
                s.mean,
                s.median,
                s.min,
                s.max,
                s.images,
                if s.mean <= TARGET { "yes" } else { "no" },
            ));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Rows whose Butteraugli and SSIMULACRA 2 curves cost `scale` and `butteraugli_scale` times
    /// the same base rate.
    fn rows_of(config: &str, image: &str, scale: f64, butteraugli_scale: f64) -> String {
        // The scores move with the scale of the metric they belong to, never with the bytes.
        (0..4)
            .map(|q| {
                let bytes = 1000.0 * f64::from(1 << q);
                let score = |scale: f64| 10.0 * (bytes / scale).log2();
                format!(
                    "set,{image},420,{config},{q},{bytes},{},{}\n",
                    score(scale),
                    200.0 - score(butteraugli_scale)
                )
            })
            .collect()
    }

    fn table(rows: &[(&str, f64, f64)]) -> String {
        let body: String = ["a", "b"]
            .iter()
            .flat_map(|image| rows.iter().map(move |&(c, s, b)| rows_of(c, image, s, b)))
            .collect();
        format!("{RD_HEADER}\n{body}")
    }

    fn tuning() -> String {
        table(&[
            ("jpegli:a", 1.2, 0.9),
            ("jpegli:b", 1.1, 1.0),
            ("mozjpeg:a", 1.0, 1.3),
            ("mozjpeg:b", 1.4, 1.2),
        ])
    }

    /// The configurations `references` marked in column `column`, per metric.
    fn marked(references: &str, metric: &str, column: usize) -> Vec<String> {
        rows(references, REFERENCES_HEADER)
            .iter()
            .filter(|r| r[1] == metric && r[column] == "yes")
            .map(|r| r[2].to_owned())
            .collect()
    }

    #[test]
    fn the_reference_is_the_cheapest_configuration_of_each_metric() {
        let chosen = references(&tuning());
        assert_eq!(marked(&chosen, "ssimulacra2", 6), ["jpegli:b", "mozjpeg:a"]);
        assert_eq!(marked(&chosen, "ssimulacra2", 7), ["mozjpeg:a"]);
        assert_eq!(marked(&chosen, "butteraugli", 6), ["jpegli:a", "mozjpeg:b"]);
        assert_eq!(marked(&chosen, "butteraugli", 7), ["jpegli:a"]);
    }

    #[test]
    fn a_gap_is_the_extra_rate_at_equal_score() {
        let held_out = table(&[
            ("gamut:x", 1.05, 0.9),
            ("jpegli:a", 1.2, 0.9),
            ("jpegli:b", 1.1, 1.0),
            ("mozjpeg:a", 1.0, 1.3),
            ("mozjpeg:b", 1.4, 1.2),
        ]);
        let gaps = gaps(&references(&tuning()), &held_out);
        let against_reference: Vec<&str> = gaps.lines().filter(|l| l.contains(",yes,")).collect();
        assert_eq!(
            against_reference,
            [
                "420,butteraugli,gamut:x,jpegli:a,yes,0.00,0.00,0.00,0.00,2,yes",
                "420,ssimulacra2,gamut:x,mozjpeg:a,yes,5.00,5.00,5.00,5.00,2,no",
            ]
            .iter()
            .rev()
            .copied()
            .collect::<Vec<_>>()
        );
        assert_eq!(gaps.lines().count(), 5, "one row per encoder and metric");
    }
}
