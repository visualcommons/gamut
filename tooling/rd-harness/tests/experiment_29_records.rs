//! Drift guard: [`rd_harness::bd_rate`] reproduces, byte for byte, the BD-rate tables experiment
//! #29 recorded (`experiments/29/raw/bdrate-vs-*.csv`) from the measurements it recorded beside
//! them (`raw/measurements.csv`), so the port of `experiment_29.rs`'s `bdrate` subcommand onto
//! this crate changed no published number. Experiments #30 and #974 reached the same subcommand,
//! so this one definition is the one every recorded `RESULTS.md` table was computed with.

use std::collections::BTreeMap;
use std::path::PathBuf;

use rd_harness::{RdCurve, RdPoint, bd_rate};

const METRICS: [&str; 4] = ["psnr_y", "psnr_rgb", "ssim_y_db", "ssimulacra2"];

/// Per `(image, variant)`, one point list per metric of [`METRICS`].
type Curves = BTreeMap<(String, String), [Vec<RdPoint>; 4]>;

fn record(name: &str) -> String {
    let path: PathBuf = [env!("CARGO_MANIFEST_DIR"), "../../experiments/29/raw", name]
        .iter()
        .collect();
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

/// The recorded measurements as `experiment_29.rs` reads them: per `(image, variant)`, one point
/// list per metric (rate in bpp; SSIM as `-10 log10(1 - SSIM)`), and the variants in CSV order.
fn measurements() -> (Curves, Vec<String>) {
    let text = record("measurements.csv");
    let mut curves = Curves::new();
    let mut variants: Vec<String> = Vec::new();
    for line in text.lines().skip(1) {
        let c: Vec<&str> = line.split(',').collect();
        let num = |i: usize| c[i].parse::<f64>().unwrap();
        let ssim_db = -10.0 * (1.0 - num(9)).log10();
        let e = curves
            .entry((c[0].to_owned(), c[3].to_owned()))
            .or_default();
        for (points, m) in e.iter_mut().zip([num(7), num(8), ssim_db, num(10)]) {
            points.push(RdPoint::new(num(6), m));
        }
        if !variants.iter().any(|v| v == c[3]) {
            variants.push(c[3].to_owned());
        }
    }
    (curves, variants)
}

/// `experiment_29 bdrate --baseline BASELINE`'s output over the recorded measurements, through
/// this crate.
fn table(baseline: &str) -> String {
    let (curves, variants) = measurements();
    let mut images: Vec<&String> = curves.keys().map(|k| &k.0).collect();
    images.dedup();
    let mut out = String::from("image,variant,baseline,metric,bd_rate_pct,overlap_lo,overlap_hi\n");
    for variant in variants.iter().filter(|v| *v != baseline) {
        for (mi, metric) in METRICS.iter().enumerate() {
            let (mut sum, mut count) = (0.0, 0u32);
            for &image in &images {
                let curve =
                    |v: &str| RdCurve::new(curves[&(image.clone(), v.to_owned())][mi].clone());
                match bd_rate(&curve(baseline), &curve(variant)) {
                    Ok(bd) => {
                        sum += bd.percent;
                        count += 1;
                        out += &format!(
                            "{image},{variant},{baseline},{metric},{:.2},{:.3},{:.3}\n",
                            bd.percent, bd.overlap_lo, bd.overlap_hi
                        );
                    }
                    Err(_) => out += &format!("{image},{variant},{baseline},{metric},,,\n"),
                }
            }
            out += &if count > 0 {
                format!(
                    "mean,{variant},{baseline},{metric},{:.2},,\n",
                    sum / f64::from(count)
                )
            } else {
                format!("mean,{variant},{baseline},{metric},,,\n")
            };
        }
    }
    out
}

#[test]
fn the_recorded_bd_rate_tables_against_annex_k_are_reproduced() {
    assert_eq!(table("annexk"), record("bdrate-vs-annexk.csv"));
}

#[test]
fn the_recorded_bd_rate_tables_against_xyb_annex_k_are_reproduced() {
    assert_eq!(table("xyb-annexk"), record("bdrate-vs-xyb-annexk.csv"));
}
