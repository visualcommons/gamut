//! [`Codestream`]: how a codec crate binds its coded items into the shared decode pipeline.

use gamut_codec_abi::{Registry, RegistryError};
use gamut_core::{Cicp, DecodeLimits, Error, Result};

use crate::frame::DecodedFrame;

/// The [`ErrorKind::Unsupported`](gamut_core::ErrorKind::Unsupported) message raised when no
/// pushed backend's `supports` accepted a coded item (or none was pushed) and the binding has no
/// built-in decoder ([`Codestream::decode_tail`]).
pub const NO_BACKEND: &str = "HEIF: no codestream backend accepted the coded item";

/// The [`ErrorKind::Unsupported`](gamut_core::ErrorKind::Unsupported) message raised when a
/// backend's lock was poisoned by a panic while it was held.
pub const BACKEND_POISONED: &str = "HEIF: a codestream backend's lock was poisoned by a panic";

/// A codec's binding into the shared HEIF pipeline: the questions about a coded item only its
/// codec can answer, and the typed backend trait its decodes run through.
///
/// gamut-heif owns everything around the coded picture — the derivation walk, the limits, colour
/// conversion, alpha, the transformative properties — and nothing inside it. A codec crate
/// (`gamut-avif` for `av01`, `gamut-heic` for `hvc1`/`hev1`) implements this once, on a type of
/// its own that is never instantiated, and every decode surface becomes available for its items:
/// `image.decode_item_rgba8::<Binding>(id, &backends, options)`.
///
/// The backends are a [`Registry`] of the codec's own **typed** backend trait —
/// [`Backend`](Self::Backend) is that trait as an object, `dyn HevcCodestreamDecoder + Send` for instance —
/// so a pure-Rust backend and a `gamut-codec-abi` adapter over a C one enter by the same door, and
/// the registry's contract holds unchanged: backends are tried in push order,
/// [`supports`](Self::supports) returning `false` is the only fall-through, and a backend that
/// accepts a job and then fails returns its error unchanged. A binding whose codec crate ships a
/// decoder of its own overrides [`decode_tail`](Self::decode_tail), which runs last.
///
/// Every function is an associated function, so a binding carries no state; the state lives in
/// the backends.
pub trait Codestream {
    /// The codec's typed configuration record (`av1C`, `hvcC`, …).
    type Config;

    /// The codec's typed backend trait, as the object the [`Registry`] holds.
    type Backend: ?Sized;

    /// The error origin of every refusal the pipeline raises while decoding for this binding —
    /// the codec crate's package name — so an error names the format the caller asked for
    /// rather than this shared layer.
    const ORIGIN: &'static str;

    /// The four-character type of the item property carrying [`Config`](Self::Config)
    /// (`*b"av1C"`, `*b"hvcC"`).
    const CONFIGURATION_BOX: [u8; 4];

    /// Which alpha auxiliaries the RGBA surfaces accept.
    const ALPHA: AlphaChroma;

    /// Whether `item_type` names a coded item of this codec (`av01`; `hvc1`/`hev1`).
    ///
    /// Only an item [`HeifItem::kind`](crate::HeifItem::kind) classifies as
    /// [`ItemKind::CodedImage`](crate::ItemKind::CodedImage) reaches a binding — `av01`,
    /// `hvc1`, `hev1`, `vvc1` and `vvi1` — so a type outside that set is never asked about.
    fn is_coded_item(item_type: &[u8; 4]) -> bool;

    /// Parses the [`CONFIGURATION_BOX`](Self::CONFIGURATION_BOX) property body.
    ///
    /// # Errors
    ///
    /// The codec's own refusal of a malformed record; the pipeline propagates it unchanged.
    fn parse_config(data: &[u8]) -> Result<Self::Config>;

    /// Checks that `payload` is a still picture this codec's still-image profile admits, before
    /// any backend sees it.
    ///
    /// # Errors
    ///
    /// The codec's own refusal; the pipeline propagates it unchanged.
    fn validate_still_payload(config: &Self::Config, payload: &[u8]) -> Result<()>;

    /// The colour a coded item signals in its codestream, which the RGBA surfaces de-matrix with
    /// when the presented item carries no `nclx` `colr`: AV1's sequence-header `color_config`, or
    /// the codec's documented default when its codestream signals none.
    ///
    /// # Errors
    ///
    /// The codec's own refusal of a codestream it cannot read the colour from.
    fn signalled_colour(config: &Self::Config, payload: &[u8]) -> Result<Cicp>;

    /// Whether `backend` will decode a picture under `config` — the registry's only
    /// fall-through signal.
    fn supports(backend: &mut Self::Backend, config: &Self::Config) -> bool;

    /// Decodes one still picture through `backend`, under the calling decode's `limits`.
    ///
    /// The pipeline holds an item's `ispe` to `limits` before this call and the returned frame
    /// after it, but only the backend knows the size its codestream states before it allocates
    /// that frame: an item may carry no `ispe`, or one that understates the picture. A binding
    /// therefore hands `limits` on to its typed backend trait, and a backend checks its picture
    /// against them ([`check_dimensions`](crate::check_dimensions),
    /// [`check_planar_bytes`](crate::check_planar_bytes)) before it reserves a plane.
    ///
    /// # Errors
    ///
    /// The backend's own error, which the pipeline returns unchanged.
    fn decode(
        backend: &mut Self::Backend,
        config: &Self::Config,
        payload: &[u8],
        limits: DecodeLimits,
    ) -> Result<DecodedFrame>;

    /// Decodes one still picture with the codec crate's **built-in** decoder: the registry's
    /// implicit tail, run only when no pushed backend accepted the item.
    ///
    /// The default is a binding with no built-in decoder, which refuses with [`NO_BACKEND`].
    ///
    /// `limits` are the calling decode's. The pipeline holds the item's `ispe` to them before
    /// this call and the returned frame after it, but an item may carry no `ispe`, or one that
    /// understates its codestream, so an override must hold the size the *codestream* states to
    /// `limits` before it allocates the frame.
    ///
    /// # Errors
    ///
    /// The built-in decoder's own error, which the pipeline returns unchanged; by default an
    /// [`ErrorKind::Unsupported`](gamut_core::ErrorKind::Unsupported) error under
    /// [`ORIGIN`](Self::ORIGIN).
    fn decode_tail(
        config: &Self::Config,
        payload: &[u8],
        limits: DecodeLimits,
    ) -> Result<DecodedFrame> {
        let _ = (config, payload, limits);
        Err(Error::unsupported(Self::ORIGIN, NO_BACKEND))
    }
}

/// Which alpha auxiliaries a binding's RGBA surfaces accept. Only the auxiliary's luma plane is
/// ever read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum AlphaChroma {
    /// The auxiliary must be monochrome; a coloured one is refused.
    Monochrome,
    /// Any chroma layout; the chroma planes are ignored. Real-world AVIF alpha items are
    /// routinely coded 4:2:0 or 4:4:4 with meaningless chroma, and libavif reads only Y.
    Any,
}

/// Runs one coded-item decode through `backends` and then `C`'s built-in tail under `C`'s contract
/// and the caller's `limits`, turning a registry failure into `C`'s error.
pub(crate) fn run<C: Codestream>(
    backends: &Registry<C::Backend>,
    config: &C::Config,
    payload: &[u8],
    limits: DecodeLimits,
) -> Result<DecodedFrame> {
    backends
        .run_or(
            |backend| C::supports(backend, config),
            |backend| C::decode(backend, config, payload, limits),
            || C::decode_tail(config, payload, limits),
        )
        .map_err(|error| match error {
            RegistryError::Backend(error) => error,
            // `run_or` runs the tail instead of returning this; the refusal is the default tail's.
            RegistryError::Unsupported => Error::unsupported(C::ORIGIN, NO_BACKEND),
            RegistryError::Poisoned => Error::unsupported(C::ORIGIN, BACKEND_POISONED),
        })
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use gamut_color::ChromaSubsampling;
    use gamut_core::Dimensions;

    use super::*;
    use crate::invariants::{StubBackend, StubCodec, StubConfig};

    /// [`StubCodec`] with a built-in decoder: a `max_width × payload.len()` monochrome frame, so a
    /// test reads back what the tail was handed.
    enum Tailed {}

    impl Codestream for Tailed {
        type Config = StubConfig;
        type Backend = StubBackend;
        const ORIGIN: &'static str = StubCodec::ORIGIN;
        const CONFIGURATION_BOX: [u8; 4] = StubCodec::CONFIGURATION_BOX;
        const ALPHA: AlphaChroma = StubCodec::ALPHA;

        fn is_coded_item(item_type: &[u8; 4]) -> bool {
            StubCodec::is_coded_item(item_type)
        }

        fn parse_config(data: &[u8]) -> Result<StubConfig> {
            StubCodec::parse_config(data)
        }

        fn validate_still_payload(config: &StubConfig, payload: &[u8]) -> Result<()> {
            StubCodec::validate_still_payload(config, payload)
        }

        fn signalled_colour(config: &StubConfig, payload: &[u8]) -> Result<Cicp> {
            StubCodec::signalled_colour(config, payload)
        }

        fn supports(backend: &mut StubBackend, config: &StubConfig) -> bool {
            StubCodec::supports(backend, config)
        }

        fn decode(
            backend: &mut StubBackend,
            config: &StubConfig,
            payload: &[u8],
            limits: DecodeLimits,
        ) -> Result<DecodedFrame> {
            StubCodec::decode(backend, config, payload, limits)
        }

        fn decode_tail(
            config: &StubConfig,
            payload: &[u8],
            limits: DecodeLimits,
        ) -> Result<DecodedFrame> {
            let size = Dimensions::new(limits.max_width(), payload.len() as u32)?;
            let luma = vec![0; size.width() as usize * payload.len()];
            DecodedFrame::new(size, config.bit_depth, config.chroma, luma, vec![], vec![])
        }
    }

    /// The size, depth and layout `Tailed` decodes a 3-byte payload to at 10 bits under a width
    /// limit of 5, through one backend that declines or accepts.
    fn decoded(declines: bool) -> (u32, u32, u8, ChromaSubsampling) {
        let mut backends = Registry::new();
        backends.push(Arc::new(Mutex::new(StubBackend {
            declines,
            ..StubBackend::default()
        })));
        let config = Tailed::parse_config(&[3, 10, 1, 1]).unwrap();
        let limits = DecodeLimits::new().with_max_width(5);
        let frame = run::<Tailed>(&backends, &config, &[0, 0, 0], limits).unwrap();
        (
            frame.width(),
            frame.height(),
            frame.bit_depth(),
            frame.chroma(),
        )
    }

    #[test]
    fn a_declined_item_reaches_the_tail_with_its_config_payload_and_limits() {
        assert_eq!(decoded(true), (5, 3, 10, ChromaSubsampling::Cs400));
    }

    #[test]
    fn an_accepting_backend_is_preferred_to_the_tail() {
        assert_eq!(decoded(false), (1, 1, 10, ChromaSubsampling::Cs400));
    }
}
