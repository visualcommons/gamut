//! Scores image pairs with Butteraugli, in a process of its own (`Cargo.toml` says why).
//!
//! Reads pairs from standard input until it ends, each as the width and height (`u32`, little
//! endian) followed by the reference's and the shown image's interleaved 8-bit sRGB samples, and
//! answers each with its distance (`f64`, little endian): libjxl's Butteraugli as `iqa` wraps it, at
//! that crate's defaults of a 3-norm over the image and an 80-nit display. 0 is identical.

use std::io::{Read, Write};

use iqa::{ButteraugliOptions, Image, Srgb8, butteraugli};

fn main() {
    let mut input = std::io::stdin().lock();
    let mut output = std::io::stdout().lock();
    loop {
        let mut size = Vec::with_capacity(8);
        (&mut input)
            .take(8)
            .read_to_end(&mut size)
            .expect("readable input");
        // The input may end between two pairs and nowhere else.
        if size.is_empty() {
            break;
        }
        let [w0, w1, w2, w3, h0, h1, h2, h3] = size[..] else {
            panic!("the input ends inside a pair's size");
        };
        let width = u32::from_le_bytes([w0, w1, w2, w3]);
        let height = u32::from_le_bytes([h0, h1, h2, h3]);
        let mut image = || -> Image<Srgb8> {
            let mut samples = vec![0; width as usize * height as usize * 3];
            input.read_exact(&mut samples).expect("a whole image");
            Image::srgb8(width, height, samples).expect("image geometry")
        };
        let (reference, shown) = (image(), image());
        let distance = butteraugli(&reference, &shown, ButteraugliOptions::default())
            .expect("Butteraugli scores the pair");
        output.write_all(&distance.to_le_bytes()).expect("reply");
        output.flush().expect("reply");
    }
}
