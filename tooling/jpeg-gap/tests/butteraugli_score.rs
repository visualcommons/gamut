//! `butteraugli-score` answers each pair on its input with that pair's distance, in order, and fails
//! on an input that ends inside a pair.

use std::io::{Read, Write};
use std::process::{Command, Stdio};

use iqa::{ButteraugliOptions, Image, butteraugli};

const SIZE: (u32, u32) = (32, 24);

fn image(shift: u8) -> Vec<u8> {
    (0..SIZE.0 * SIZE.1 * 3)
        .map(|i| ((i * 7 % 200) as u8).saturating_add(shift))
        .collect()
}

#[test]
fn each_pair_is_answered_with_its_own_distance() {
    let mut child = Command::new(env!("CARGO_BIN_EXE_butteraugli-score"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let reference = image(0);
    let mut input = child.stdin.take().unwrap();
    for shift in [0, 5, 40] {
        for part in [
            &SIZE.0.to_le_bytes()[..],
            &SIZE.1.to_le_bytes(),
            &reference,
            &image(shift),
        ] {
            input.write_all(part).unwrap();
        }
    }
    drop(input);
    let mut replies = Vec::new();
    child
        .stdout
        .take()
        .unwrap()
        .read_to_end(&mut replies)
        .unwrap();
    assert!(child.wait().unwrap().success());
    let distances: Vec<f64> = replies
        .as_chunks::<8>()
        .0
        .iter()
        .map(|b| f64::from_le_bytes(*b))
        .collect();
    let expected = [0, 5, 40].map(|shift| {
        let of = |samples| Image::srgb8(SIZE.0, SIZE.1, samples).unwrap();
        butteraugli(
            &of(image(0)),
            &of(image(shift)),
            ButteraugliOptions::default(),
        )
        .unwrap()
    });
    assert_eq!(distances, expected);
    assert!(expected[0] == 0.0 && expected[0] < expected[1] && expected[1] < expected[2]);
}

#[test]
fn an_input_that_ends_inside_a_pair_is_an_error() {
    let mut pair = [SIZE.0.to_le_bytes(), SIZE.1.to_le_bytes()].concat();
    pair.extend(image(0));
    pair.extend(image(5));
    for (length, ends_between_pairs) in [
        (0, true),
        (1, false),
        (7, false),
        (8, false),
        (pair.len() - 1, false),
        (pair.len(), true),
    ] {
        let mut child = Command::new(env!("CARGO_BIN_EXE_butteraugli-score"))
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let mut input = child.stdin.take().unwrap();
        input.write_all(&pair[..length]).unwrap();
        drop(input);
        let success = child.wait().unwrap().success();
        assert_eq!(success, ends_between_pairs, "{length} bytes");
    }
}
