//! `score` answers each pair on its input with that pair's scores, in order and in the pair's own
//! colour space, and fails on an input that ends inside a pair.

use std::io::{Read, Write};
use std::process::{Command, Stdio};

const SIZE: (u32, u32) = (64, 48);

fn pair(space: u8, shift: u16) -> Vec<u8> {
    let image = |shift: u16| {
        (0..SIZE.0 * SIZE.1 * 3).flat_map(move |i| {
            let v = (i * 1777 % 50000) as u16;
            (v + shift).to_le_bytes()
        })
    };
    let mut pair = [SIZE.0.to_le_bytes(), SIZE.1.to_le_bytes()].concat();
    pair.push(space);
    pair.extend(image(0));
    pair.extend(image(shift));
    pair
}

/// The replies to `input`, or `None` if `score` failed.
fn score(input: &[u8]) -> Option<Vec<f64>> {
    let mut child = Command::new(env!("CARGO_BIN_EXE_score"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut pipe = child.stdin.take().unwrap();
    pipe.write_all(input).unwrap();
    drop(pipe);
    let mut replies = Vec::new();
    let mut output = child.stdout.take().unwrap();
    output.read_to_end(&mut replies).unwrap();
    let (numbers, _) = replies.as_chunks::<8>();
    let numbers = numbers.iter().map(|b| f64::from_le_bytes(*b)).collect();
    child.wait().unwrap().success().then_some(numbers)
}

#[test]
fn each_pair_is_answered_with_its_own_scores() {
    let shifts = [0, 1000, 8000];
    let together: Vec<u8> = shifts.iter().flat_map(|&s| pair(0, s)).collect();
    let together = score(&together).unwrap();
    let alone: Vec<f64> = shifts
        .iter()
        .flat_map(|&s| score(&pair(0, s)).unwrap())
        .collect();
    assert_eq!(together, alone);
    let (triples, _) = together.as_chunks::<3>();
    assert_eq!(triples[0], [100.0, 0.0, 10.0], "identical images");
    for (better, worse) in [(0, 1), (1, 2)] {
        let ([s0, b0, c0], [s1, b1, c1]) = (triples[better], triples[worse]);
        assert!(s0 > s1 && b0 < b1 && c0 > c1, "{triples:?}");
    }
}

#[test]
fn the_colour_space_changes_what_a_difference_looks_like() {
    let in_space = |space| score(&pair(space, 4000)).unwrap();
    let [srgb, p3, adobe] = [0, 1, 2].map(in_space);
    for i in 0..3 {
        assert!(srgb[i] != p3[i] && p3[i] != adobe[i] && srgb[i] != adobe[i]);
    }
}

#[test]
fn an_input_that_ends_inside_a_pair_is_an_error() {
    let whole = pair(0, 5);
    for (length, ends_between_pairs) in [
        (0, true),
        (1, false),
        (9, false),
        (whole.len() - 1, false),
        (whole.len(), true),
    ] {
        let replied = score(&whole[..length]).is_some();
        assert_eq!(replied, ends_between_pairs, "{length} bytes");
    }
}
