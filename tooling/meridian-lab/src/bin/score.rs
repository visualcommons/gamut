//! Scores image pairs with `iqa`, in a process of its own (`Cargo.toml` says why).
//!
//! Reads pairs from standard input until it ends. Each is the width and height (`u32`), the number
//! of the colour space (`u8`: 0 sRGB, 1 Display P3, 2 Adobe RGB), then the reference's and the shown
//! image's interleaved 16-bit samples, all little endian. Answers each with three `f64`, little
//! endian:
//!
//! - SSIMULACRA 2, 100 being identical;
//! - Butteraugli's 3-norm on an 80 cd/m² display, 0 being identical;
//! - CVVDP in JOD, 10 being identical, on the model's standard 4K display with the primaries and
//!   transfer function of the image's own colour space.

use std::io::{ErrorKind, Read, Write};

use iqa::{
    ButteraugliOptions, ColorSpace, CvvdpDisplay, CvvdpOptions, ImageView, Primaries, Rgb16,
    TransferFunction, butteraugli, cvvdp, ssimulacra2,
};

fn color_space(code: u8) -> ColorSpace {
    match code {
        0 => ColorSpace::SRGB,
        1 => ColorSpace::DISPLAY_P3,
        2 => {
            let white = (0.3127, 0.3290);
            let primaries = Primaries::new((0.64, 0.33), (0.21, 0.71), (0.15, 0.06), white);
            let gamma = TransferFunction::Gamma(563.0 / 256.0);
            ColorSpace::new(primaries.expect("Adobe RGB's primaries"), gamma)
                .expect("Adobe RGB (1998)")
        }
        _ => panic!("no colour space has the number {code}"),
    }
}

fn main() {
    let mut input = std::io::stdin().lock();
    let mut output = std::io::stdout().lock();
    loop {
        // The input may end between two pairs and nowhere else.
        let mut first = [0];
        match input.read_exact(&mut first) {
            Err(e) if e.kind() == ErrorKind::UnexpectedEof => break,
            read => read.expect("readable input"),
        }
        let mut rest = [0; 8];
        input.read_exact(&mut rest).expect("a whole header");
        let [w1, w2, w3, h0, h1, h2, h3, space] = rest;
        let width = u32::from_le_bytes([first[0], w1, w2, w3]);
        let height = u32::from_le_bytes([h0, h1, h2, h3]);
        let space = color_space(space);
        let mut samples = || -> Vec<u16> {
            let mut bytes = vec![0; width as usize * height as usize * 6];
            input.read_exact(&mut bytes).expect("a whole image");
            let (pairs, _) = bytes.as_chunks::<2>();
            pairs.iter().map(|b| u16::from_le_bytes(*b)).collect()
        };
        let (reference, shown) = (samples(), samples());
        let view = |samples| {
            ImageView::<Rgb16>::new(width, height, samples, space).expect("image geometry")
        };
        let (reference, shown) = (view(&reference), view(&shown));
        let display = CvvdpDisplay::STANDARD_4K
            .with_color_space(space)
            .expect("an SDR display");
        let scores = [
            ssimulacra2(reference, shown).expect("SSIMULACRA 2"),
            butteraugli(reference, shown, ButteraugliOptions::default()).expect("Butteraugli"),
            cvvdp(reference, shown, CvvdpOptions::new(display)).expect("CVVDP"),
        ];
        for score in scores {
            output.write_all(&score.to_le_bytes()).expect("reply");
        }
        output.flush().expect("reply");
    }
}
