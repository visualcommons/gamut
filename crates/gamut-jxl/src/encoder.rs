//! The [`JxlEncoder`]: a typed front end over a stack of JPEG XL codestream encoders — any backend
//! added with [`JxlEncoder::with_backend`], and, last, the built-in libjxl wrapper
//! ([`crate::ffi`]).
//!
//! Construct one with a mode — [`JxlEncoder::lossless`] (the default) or [`JxlEncoder::lossy`] — then
//! refine it with the chainable [`JxlEncoder::with_effort`] / [`JxlEncoder::with_modular`] /
//! [`JxlEncoder::with_frame_settings`] / [`JxlEncoder::with_container`] builders, and drive it
//! through the [`EncodeImage`] trait for any of the eight supported pixel layouts.

use std::sync::{Arc, Mutex};

use gamut_color::BitDepth;
use gamut_core::{
    Dimensions, EncodeImage, Error, Gray8, Gray16, GrayAlpha8, GrayAlpha16, ImageRef, Orientation,
    Pixel, Result, Rgb8, Rgb16, Rgba8, Rgba16,
};

use crate::backend::{
    self, EncoderRegistry, JxlCodestreamEncoder, JxlEncodeRequest, JxlImageRef, JxlSamples,
};
use crate::config::{
    AlphaDistance, ColorSpec, Container, Distance, Effort, FrameSettings, Mode, ModularMode,
    validate_icc,
};
use crate::container::{CodestreamLevel, JxlContainer};

/// The refusal returned when no backend can encode: nothing was pushed, and the built-in libjxl
/// tail is not compiled into this build (no `encode` feature, or a `wasm32` target it cannot be
/// built for).
///
/// Always compiled (and unit-tested) even where the tail *is* present, so its message stays pinned
/// on every build rather than only on the targets that can return it.
#[cfg_attr(
    all(
        feature = "encode",
        any(not(target_arch = "wasm32"), target_os = "emscripten")
    ),
    allow(dead_code)
)]
pub(crate) fn no_encode_backend() -> Error {
    Error::unsupported(
        env!("CARGO_PKG_NAME"),
        "JXL: no encode backend (enable the `encode` feature or push a codestream backend)",
    )
}

/// Resolves the **coded** bit depth to declare for a raster whose samples are stored
/// `bits_per_sample` wide: the storage width, unless [`JxlEncoder::with_bit_depth`] narrowed it.
///
/// Shared by the built-in FFI driver and the backend request builder so both see one value.
///
/// # Errors
///
/// Returns an [`ErrorKind::InvalidInput`](gamut_core::ErrorKind::InvalidInput) error if the
/// override is wider than the storage width, which cannot mean anything coherent.
pub(crate) fn resolve_coded_bits(cfg: &JxlEncoder, bits_per_sample: u32) -> Result<u32> {
    match cfg.bit_depth() {
        None => Ok(bits_per_sample),
        Some(depth) => {
            let bits = u32::from(depth.bits());
            if bits > bits_per_sample {
                return Err(Error::invalid_input(
                    env!("CARGO_PKG_NAME"),
                    "JXL: coded bit depth must not exceed the sample width",
                ));
            }
            Ok(bits)
        }
    }
}

/// A JPEG XL encoder.
///
/// Encodes 8- and 16-bit grayscale, gray+alpha, RGB and RGBA images. Pick a mode at construction —
/// [`JxlEncoder::lossless`] (bit-exact; also [`JxlEncoder::new`] and [`Default`]) or
/// [`JxlEncoder::lossy`] with a Butteraugli [`Distance`] — then optionally set the [`Effort`],
/// [`ModularMode`], per-frame [`FrameSettings`] and output [`Container`] with
/// the `with_*` builders. Encode through the [`EncodeImage`](gamut_core::EncodeImage) trait, which
/// appends the JPEG XL stream to the caller's buffer.
///
/// # Backends
///
/// The codestream itself is produced by a [`JxlCodestreamEncoder`]. With the `encode` feature (and
/// an encoder-capable target) the reference libjxl wrapper is the implicit **last** backend, so the
/// default encoder needs no wiring at all. [`JxlEncoder::with_backend`] inserts a platform or
/// alternate encoder *ahead* of it — and is what supplies the encode direction on `wasm32`, where
/// the libjxl tail cannot be built. See [the crate docs](crate#backends) for the fallback contract.
/// Whichever encoder ran, this crate writes the container around its codestream ([`JxlContainer`]).
///
/// The type is `Clone` but deliberately not `Copy`: it owns the metadata and ICC profile bytes and
/// a backend list. Cloning copies the list, sharing the backend instances themselves (see
/// [`with_backend`](Self::with_backend)).
///
/// `PartialEq` compares the **configuration** only — backends are opaque and have no equality.
#[derive(Debug, Clone)]
pub struct JxlEncoder {
    /// Lossless, or lossy at a validated distance.
    mode: Mode,
    /// The alpha channel's own distance, or `None` to code it as libjxl does by default.
    alpha_distance: Option<AlphaDistance>,
    /// The speed/density effort level.
    effort: Effort,
    /// Which coding tool (VarDCT or Modular) the encoder is told to use, if either.
    modular: ModularMode,
    /// The per-frame libjxl setting overrides; see [`JxlEncoder::with_frame_settings`].
    frame_settings: FrameSettings,
    /// Bare codestream, ISO BMFF container, or whichever the image needs.
    container: Container,
    /// The structured colour encoding, signalled while no ICC profile is set.
    color: ColorSpec,
    /// The embedded ICC profile, which is the colour encoding while set.
    icc_profile: Option<Vec<u8>>,
    /// Whether the colour encoding is the caller's explicit choice through
    /// [`JxlEncoder::with_color`] or [`JxlEncoder::with_icc_profile`], as against the default or a
    /// profile routed in from metadata. A metadata ICC profile that differs from an explicit choice
    /// is refused rather than allowed to replace it (issue #626). Provenance, not configuration: it
    /// does not take part in `PartialEq`.
    color_explicit: bool,
    /// The display orientation signalled for the coded samples.
    orientation: Orientation,
    /// Raw EXIF payload for an `Exif` container box, if any.
    exif: Option<Vec<u8>>,
    /// XMP (XML) payload for an `xml ` container box, if any.
    xmp: Option<Vec<u8>>,
    /// The declared coded bit depth override, if any (see [`JxlEncoder::with_bit_depth`]).
    bit_depth: Option<BitDepth>,
    /// Added codestream backends, tried in push order ahead of the built-in libjxl tail.
    backends: EncoderRegistry,
}

impl PartialEq for JxlEncoder {
    /// Compares the encoder **configuration**; the backend registries are ignored, since a
    /// [`JxlCodestreamEncoder`] is an opaque trait object with no notion of equality.
    fn eq(&self, other: &Self) -> bool {
        self.mode == other.mode
            && self.alpha_distance == other.alpha_distance
            && self.effort == other.effort
            && self.modular == other.modular
            && self.frame_settings == other.frame_settings
            && self.container == other.container
            && self.color == other.color
            && self.icc_profile == other.icc_profile
            && self.orientation == other.orientation
            && self.exif == other.exif
            && self.xmp == other.xmp
            && self.bit_depth == other.bit_depth
    }
}

impl Default for JxlEncoder {
    /// The default encoder is **lossless** — identical to [`JxlEncoder::lossless`], which (with
    /// [`JxlEncoder::new`]) is an intent-revealing alias for this canonical construction.
    fn default() -> Self {
        Self {
            mode: Mode::Lossless,
            alpha_distance: None,
            effort: Effort::default(),
            modular: ModularMode::default(),
            frame_settings: FrameSettings::default(),
            container: Container::default(),
            color: ColorSpec::default(),
            icc_profile: None,
            color_explicit: false,
            orientation: Orientation::default(),
            exif: None,
            xmp: None,
            bit_depth: None,
            backends: EncoderRegistry::new(),
        }
    }
}

impl JxlEncoder {
    /// Creates an encoder with the default configuration; equivalent to [`JxlEncoder::lossless`].
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Creates an encoder that produces a **lossless** stream — the decoded image is bit-exact to the
    /// input. This is the default mode, so [`JxlEncoder::new`] and [`JxlEncoder::default`] return the
    /// same encoder; it exists to pair with [`JxlEncoder::lossy`] and make intent explicit.
    #[must_use]
    pub fn lossless() -> Self {
        Self::default()
    }

    /// Creates an encoder that produces a **lossy** stream at the given Butteraugli [`Distance`]
    /// (`1.0` = visually lossless; larger = smaller file, lower quality).
    #[must_use]
    pub fn lossy(distance: Distance) -> Self {
        Self {
            mode: Mode::Lossy(distance),
            ..Self::default()
        }
    }

    /// Codes the alpha channel at its own [`AlphaDistance`] instead of libjxl's default, as
    /// `cjxl -a` does (`JxlEncoderSetExtraChannelDistance`). Returns the updated encoder for
    /// chaining.
    ///
    /// The point is the split a single [`Distance`] cannot express: [`AlphaDistance::LOSSLESS`]
    /// keeps alpha bit-exact under a lossy colour image, and a positive distance trades alpha
    /// precision for size independently of colour. Layouts without alpha have no channel to apply
    /// it to, so there it changes nothing.
    ///
    /// libjxl downsamples alpha along with the colour, by default at a [`Distance`] of `10` or more,
    /// which cannot keep it bit-exact. An image with lossless alpha is therefore encoded without that
    /// default downsampling, and one with a downsampling factor set through
    /// [`FrameSettings::with_resampling`] is rejected when encoding.
    ///
    /// On a **lossless** encoder only [`AlphaDistance::LOSSLESS`] agrees with the mode: libjxl codes
    /// every channel of a lossless frame losslessly whatever this says, so a positive alpha
    /// distance there is a contradiction, rejected when encoding rather than silently ignored (as
    /// [`ModularMode::VarDct`] is).
    #[must_use]
    pub fn with_alpha_distance(mut self, alpha_distance: AlphaDistance) -> Self {
        self.alpha_distance = Some(alpha_distance);
        self
    }

    /// The alpha channel's own [`AlphaDistance`], or `None` when alpha is left to libjxl's default
    /// (see [`JxlEncoder::with_alpha_distance`]).
    #[must_use]
    pub fn alpha_distance(&self) -> Option<AlphaDistance> {
        self.alpha_distance
    }

    /// Sets the [`Effort`] (speed/density trade-off). Returns the updated encoder for chaining.
    #[must_use]
    pub fn with_effort(mut self, effort: Effort) -> Self {
        self.effort = effort;
        self
    }

    /// Sets the [`ModularMode`] (which coding tool libjxl uses, or [`ModularMode::Auto`] to let it
    /// choose). Returns the updated encoder for chaining.
    ///
    /// [`ModularMode::VarDct`] on a **lossless** encoder is a contradiction — libjxl always codes a
    /// lossless frame with Modular — and is rejected when encoding rather than silently ignored.
    #[must_use]
    pub fn with_modular(mut self, modular: ModularMode) -> Self {
        self.modular = modular;
        self
    }

    /// Sets libjxl's per-frame [`FrameSettings`] (progression, decoding speed, group order,
    /// resampling, coding tools, Modular tuning and the rest). Returns the updated encoder for
    /// chaining.
    ///
    /// Each field left at its encoder-default value stays **unsent**, with one exception for
    /// lossless alpha that [`FrameSettings::with_resampling`] states, so
    /// `FrameSettings::default()` encodes exactly as an encoder that never called this. The built-in
    /// libjxl encoder forwards a set field to libjxl's matching frame setting unchanged — the same
    /// stream a libjxl C-API client gets by setting that option (pinned byte for byte by the crate's
    /// tests for 8-bit RGB, lossless and lossy). A value libjxl would fail on, or one that breaks
    /// the lossless promise, is a typed error instead; each builder states its own. Pushed backends
    /// see the settings through [`JxlEncodeRequest::frame_settings`]; the codec-abi adapter declines
    /// any set field.
    #[must_use]
    pub fn with_frame_settings(mut self, frame_settings: FrameSettings) -> Self {
        self.frame_settings = frame_settings;
        self
    }

    /// Sets the output [`Container`] framing: [`Container::Auto`] (the default) picks the bare
    /// codestream unless the image or its metadata needs the ISO BMFF container, and the other two
    /// fix it. Returns the updated encoder for chaining.
    ///
    /// [`Container::Codestream`] is a promise, not a preference: an image that
    /// [needs the container](Container#which-images-need-the-container), such as a lossless one
    /// above 12 bits, or one with [`with_exif`](Self::with_exif) / [`with_xmp`](Self::with_xmp)
    /// metadata, is rejected when encoding with an
    /// [`ErrorKind::InvalidInput`](gamut_core::ErrorKind::InvalidInput) error.
    #[must_use]
    pub fn with_container(mut self, container: Container) -> Self {
        self.container = container;
        self
    }

    /// Sets the structured [`ColorSpec`] signalled for the pixel samples (sRGB by default), and
    /// clears any ICC profile set earlier. Returns the updated encoder for chaining.
    ///
    /// The encoder never converts pixels between colour spaces — this only declares how the
    /// caller's samples are to be interpreted.
    ///
    /// The choice is **explicit**: with the `metadata` feature, a later `with_metadata` whose model
    /// carries an ICC profile is refused rather than allowed to replace it (see the encoder's
    /// `MetadataSink` impl). Calling this *after* `with_metadata` is the deliberate override — like
    /// every other builder, the later call wins.
    #[must_use]
    pub fn with_color(mut self, color: ColorSpec) -> Self {
        self.color = color;
        self.icc_profile = None;
        self.color_explicit = true;
        self
    }

    /// Embeds an ICC profile, carried verbatim in the codestream as the stream's colour encoding
    /// in place of the [`ColorSpec`]. Returns the updated encoder for chaining.
    ///
    /// In JPEG XL the profile *is* the codestream's colour encoding, not a container box, so it
    /// needs no container (unless it is [above 4 MiB](Container#which-images-need-the-container)).
    /// Its data colour space must match the image (`RGB ` for a 3-channel, `GRAY` for a 1-channel
    /// layout), which encoding validates with a typed error. A **lossy** stream may state the same
    /// colour space as a structured encoding instead of holding the profile; see
    /// [`Container`]. Like [`with_color`](Self::with_color)
    /// the choice is explicit, and a later [`with_color`](Self::with_color) replaces it.
    ///
    /// If this crate has another major version, this method will be renamed `with_icc`.
    #[must_use]
    pub fn with_icc_profile(mut self, icc: &[u8]) -> Self {
        self.icc_profile = Some(icc.to_vec());
        self.color_explicit = true;
        self
    }

    /// Sets the display [`Orientation`] signalled for the coded samples ([`Orientation::Identity`]
    /// by default). Returns the updated encoder for chaining.
    ///
    /// Orientation is metadata: the samples are stored exactly as given, and decoders apply the
    /// transform on output (the transposing variants swap the displayed width and height).
    #[must_use]
    pub fn with_orientation(mut self, orientation: Orientation) -> Self {
        self.orientation = orientation;
        self
    }

    /// Attaches a raw EXIF payload, stored as an `Exif` box in the ISO BMFF container. Returns the
    /// updated encoder for chaining.
    ///
    /// `exif` is the TIFF-structured EXIF data itself (starting with the `II`/`MM` byte-order
    /// mark); the 4-byte tiff-header offset the `Exif` box format requires is prepended
    /// automatically. Because metadata lives in container boxes, [`Container::Auto`] then produces
    /// the container, and an explicit [`Container::Codestream`] is a typed error.
    #[must_use]
    pub fn with_exif(mut self, exif: &[u8]) -> Self {
        self.exif = Some(exif.to_vec());
        self
    }

    /// Attaches an XMP packet, stored verbatim as an `xml ` box in the ISO BMFF container. Returns
    /// the updated encoder for chaining.
    ///
    /// As with [`JxlEncoder::with_exif`], the output is then the container, and an explicit
    /// [`Container::Codestream`] is a typed error.
    #[must_use]
    pub fn with_xmp(mut self, xmp: &[u8]) -> Self {
        self.xmp = Some(xmp.to_vec());
        self
    }

    /// Declares the samples' **coded bit depth** N, making a 16-bit pixel buffer carry N-bit code
    /// values (`0 ..= 2^N - 1`) instead of full-range 16-bit. Returns the updated encoder for
    /// chaining.
    ///
    /// The stream's header then declares N bits per sample and libjxl reads the buffer at that
    /// depth (`JxlEncoderSetFrameBitDepth`, from-codestream semantics) — the framing an N-bit raw
    /// consumer round-trips exactly with
    /// [`JxlDecoder::with_codestream_bit_depth`](crate::JxlDecoder::with_codestream_bit_depth).
    /// The depth must be no wider than the pixel layout's sample width; encoding validates this
    /// with a typed error.
    #[must_use]
    pub fn with_bit_depth(mut self, bit_depth: BitDepth) -> Self {
        self.bit_depth = Some(bit_depth);
        self
    }

    /// The declared coded bit depth override, if any (see [`JxlEncoder::with_bit_depth`]).
    #[must_use]
    pub fn bit_depth(&self) -> Option<BitDepth> {
        self.bit_depth
    }

    /// Whether this encoder is in lossless mode.
    #[must_use]
    pub fn is_lossless(&self) -> bool {
        matches!(self.mode, Mode::Lossless)
    }

    /// The configured lossy [`Distance`], or `None` in lossless mode.
    #[must_use]
    pub fn distance(&self) -> Option<Distance> {
        match self.mode {
            Mode::Lossless => None,
            Mode::Lossy(d) => Some(d),
        }
    }

    /// The configured [`Effort`].
    #[must_use]
    pub fn effort(&self) -> Effort {
        self.effort
    }

    /// The configured [`ModularMode`].
    #[must_use]
    pub fn modular(&self) -> ModularMode {
        self.modular
    }

    /// The configured [`FrameSettings`].
    #[must_use]
    pub fn frame_settings(&self) -> FrameSettings {
        self.frame_settings
    }

    /// The configured output [`Container`].
    #[must_use]
    pub fn container(&self) -> Container {
        self.container
    }

    /// The configured structured [`ColorSpec`], signalled while no ICC profile is set.
    #[must_use]
    pub fn color(&self) -> ColorSpec {
        self.color
    }

    /// The embedded ICC profile, if one is set (see [`JxlEncoder::with_icc_profile`]).
    #[must_use]
    pub fn icc_profile(&self) -> Option<&[u8]> {
        self.icc_profile.as_deref()
    }

    /// The configured [`Orientation`].
    #[must_use]
    pub fn orientation(&self) -> Orientation {
        self.orientation
    }

    /// The attached raw EXIF payload, if any.
    #[must_use]
    pub fn exif(&self) -> Option<&[u8]> {
        self.exif.as_deref()
    }

    /// The attached XMP packet bytes, if any.
    #[must_use]
    pub fn xmp(&self) -> Option<&[u8]> {
        self.xmp.as_deref()
    }

    /// The internal lossless/lossy mode, for the FFI driver.
    #[cfg(all(
        feature = "encode",
        any(not(target_arch = "wasm32"), target_os = "emscripten")
    ))]
    pub(crate) fn mode(&self) -> Mode {
        self.mode
    }

    /// Adds a [`JxlCodestreamEncoder`] to the end of this encoder's backend list, ahead of the
    /// built-in libjxl tail. Returns the updated encoder for chaining.
    ///
    /// Backends are tried in push order; the first whose
    /// [`supports`](JxlCodestreamEncoder::supports) returns `true` produces the codestream, and the
    /// built-in wrapper (when compiled in) is tried last. `supports` is the only fall-through: a
    /// backend that accepts a job and then fails propagates its error — see
    /// [the crate docs](crate#backends) for the full contract. `Send` is bound here, where the
    /// backend is inserted, rather than on the trait, so the encoder stays `Send + Sync`.
    ///
    /// A backend returns the bare codestream, and this encoder writes the container around it where
    /// [`Container::IsoBmff`], [`with_exif`](JxlEncoder::with_exif), [`with_xmp`](JxlEncoder::with_xmp)
    /// or, under [`Container::Auto`], the image's
    /// [codestream level](Container#which-images-need-the-container) asks for one. Output that does
    /// not start with the codestream signature is refused with an
    /// [`ErrorKind::InvalidInput`](gamut_core::ErrorKind::InvalidInput) error. An explicit
    /// [`Container::Codestream`] refuses an image that needs the container before any backend is
    /// asked.
    ///
    /// Only [`recompress_jpeg`](JxlEncoder::recompress_jpeg) never reaches a backend: it re-packs a
    /// JPEG's coefficients, which a raster does not have.
    ///
    /// On `wasm32` targets without emscripten there is no built-in tail, so an added backend is the
    /// **only** way to encode; with neither, encoding reports
    /// an [`ErrorKind::Unsupported`](gamut_core::ErrorKind::Unsupported) error.
    ///
    /// # Cloning shares backends
    ///
    /// Backends are stored behind `Arc<Mutex<..>>`, so **cloning a `JxlEncoder` shares them with
    /// the clone** rather than duplicating them: a stateful backend sees the encodes of every clone,
    /// and its lock serializes concurrent ones. A backend added to one encoder after the clone is
    /// not seen by the other.
    #[must_use]
    pub fn with_backend(mut self, backend: impl JxlCodestreamEncoder + Send + 'static) -> Self {
        self.backends.push(Arc::new(Mutex::new(backend)));
        self
    }

    /// Builds the plain-data [`JxlEncodeRequest`] a backend sees for `image`.
    fn encode_request(&self, image: &JxlImageRef<'_>) -> Result<JxlEncodeRequest<'_>> {
        Ok(JxlEncodeRequest::new(
            image.format(),
            image.dimensions(),
            self.distance(),
            self.alpha_distance,
            self.effort,
            self.modular,
            self.frame_settings,
            resolve_coded_bits(self, image.bits_per_sample())?,
            self.color,
            self.icc_profile(),
            self.orientation,
        ))
    }

    /// Rejects a configuration whose coding-tool request cannot be honoured.
    ///
    /// Only one combination is contradictory: a **lossless** encoder with
    /// [`ModularMode::VarDct`]. libjxl codes every lossless frame with Modular regardless of the
    /// frame setting, so honouring the request is impossible — and quietly emitting a Modular stream
    /// for a caller who asked for VarDCT is exactly the silent-drop this crate refuses elsewhere.
    ///
    /// [`ModularMode::Modular`] with lossless is *not* rejected: it agrees with what libjxl does.
    fn validate_modular(&self) -> Result<()> {
        if self.is_lossless() && self.modular == ModularMode::VarDct {
            return Err(Error::invalid_input(
                env!("CARGO_PKG_NAME"),
                "JXL: lossless encoding cannot force VarDCT mode",
            ));
        }
        Ok(())
    }

    /// Rejects a lossy [`AlphaDistance`] on a lossless encoder.
    ///
    /// libjxl's lossless frame codes every extra channel losslessly, overriding any extra-channel
    /// distance, so a positive alpha distance there could not be honoured; only
    /// [`AlphaDistance::LOSSLESS`] agrees with the mode and passes.
    fn validate_alpha_distance(&self) -> Result<()> {
        if self.is_lossless() && self.alpha_distance.is_some_and(|d| !d.is_lossless()) {
            return Err(Error::invalid_input(
                env!("CARGO_PKG_NAME"),
                "JXL: lossless encoding cannot code alpha at a lossy distance",
            ));
        }
        Ok(())
    }

    /// Rejects photon noise on a lossless encoder.
    ///
    /// libjxl signals the noise in the frame header even of a lossless frame, and every decoder
    /// then adds it, so the decoded image would not be the bit-exact copy lossless promises. An ISO
    /// of `0` adds no noise and passes.
    fn validate_photon_noise(&self) -> Result<()> {
        if self.is_lossless()
            && self
                .frame_settings
                .photon_noise_iso()
                .is_some_and(|iso| iso > 0)
        {
            return Err(Error::invalid_input(
                env!("CARGO_PKG_NAME"),
                "JXL: lossless encoding cannot add photon noise",
            ));
        }
        Ok(())
    }

    /// The codestream level `image` needs in this configuration, as [`needs_level_10`] has it.
    fn required_level(&self, image: &JxlImageRef<'_>) -> Result<CodestreamLevel> {
        let past_level_5 = needs_level_10(
            self.is_lossless(),
            resolve_coded_bits(self, image.bits_per_sample())?,
            image.has_alpha(),
            image.dimensions(),
            self.icc_profile().map_or(0, <[u8]>::len),
        );
        Ok(if past_level_5 {
            CodestreamLevel::Ten
        } else {
            CodestreamLevel::Five
        })
    }

    /// Rejects an explicit [`Container::Codestream`] that a bare codestream cannot honour.
    ///
    /// Two things need the container: Exif/XMP metadata, which are container boxes, and an image
    /// past codestream level 5 ([`needs_level_10`]), whose level is one.
    fn validate_container(&self, image: &JxlImageRef<'_>) -> Result<()> {
        if self.container != Container::Codestream {
            return Ok(());
        }
        if self.exif.is_some() || self.xmp.is_some() {
            return Err(Error::invalid_input(
                env!("CARGO_PKG_NAME"),
                "JXL: Exif/XMP metadata requires the ISO BMFF container",
            ));
        }
        if self.required_level(image)? != CodestreamLevel::Five {
            return Err(Error::invalid_input(
                env!("CARGO_PKG_NAME"),
                "JXL: the image needs codestream level 10, which requires the ISO BMFF container",
            ));
        }
        Ok(())
    }

    /// Encodes `image` through the backend registry, falling back to the built-in tail, and frames the
    /// codestream either returns.
    ///
    /// An empty registry declines every job, so a default encoder reaches the built-in tail.
    fn dispatch_encode(&self, image: &JxlImageRef<'_>, out: &mut Vec<u8>) -> Result<usize> {
        // Ahead of the registry *and* the tail, so every target and every backend sees one refusal.
        self.validate_modular()?;
        self.validate_alpha_distance()?;
        self.validate_photon_noise()?;
        self.validate_container(image)?;
        if let Some(icc) = self.icc_profile() {
            validate_icc(icc, image.color_channels() == 1)?;
        }
        let mut container = JxlContainer {
            level: CodestreamLevel::Five,
            exif: self.exif(),
            xmp: self.xmp(),
        };
        container.validate()?;
        self.frame_settings.validate()?;
        self.frame_settings.validate_for(
            self.distance(),
            image.has_alpha() && self.alpha_distance.is_some_and(AlphaDistance::is_lossless),
            image.dimensions(),
        )?;
        let request = self.encode_request(image)?;
        let codestream;
        (codestream, container.level) =
            match backend::encode_with_backends(&self.backends, &request, image)? {
                Some(codestream) => (codestream, self.required_level(image)?),
                None => self.builtin_encode(image)?,
            };
        let bare = match self.container {
            Container::Codestream => true,
            Container::IsoBmff => false,
            Container::Auto => container == JxlContainer::new(),
        };
        if bare {
            out.extend_from_slice(&codestream);
            return Ok(codestream.len());
        }
        container.write(&codestream, out)
    }

    /// The codestream of the built-in libjxl tail and the level libjxl gave it, or a typed refusal
    /// where the tail is not compiled in.
    fn builtin_encode(&self, image: &JxlImageRef<'_>) -> Result<(Vec<u8>, CodestreamLevel)> {
        #[cfg(all(
            feature = "encode",
            any(not(target_arch = "wasm32"), target_os = "emscripten")
        ))]
        {
            let mut file = Vec::new();
            crate::ffi::encode(self, image, &mut file)?;
            crate::container::into_codestream(file)
        }
        #[cfg(not(all(
            feature = "encode",
            any(not(target_arch = "wasm32"), target_os = "emscripten")
        )))]
        {
            let _ = image;
            Err(no_encode_backend())
        }
    }

    /// Losslessly transcodes an existing JPEG bitstream into JPEG XL (the "jbrd" recompression
    /// path), appending to `out` and returning the number of bytes written.
    ///
    /// libjxl reversibly re-packs the JPEG's DCT coefficients and stores reconstruction metadata
    /// (the `jbrd` box), so the original `.jpg` can later be reconstructed bit-for-bit while the
    /// stream also decodes as ordinary JPEG XL pixels. Because that metadata lives in a container
    /// box, the output is **always ISO BMFF container framing** — the configured [`Container`] does
    /// not apply here. The transcode is inherently lossless, so the lossless/lossy mode,
    /// [`Distance`] and [`AlphaDistance`] do not apply either; only the configured [`Effort`] and
    /// the two settings below are honoured. [`ModularMode`] does not apply: the path re-packs the
    /// JPEG's own DCT coefficients, so there is no coding-tool choice to make, and a non-default
    /// setting is ignored rather than rejected. Of the [`FrameSettings`] only
    /// [`brotli_effort`](FrameSettings::brotli_effort), which compresses the reconstruction data and
    /// the metadata boxes, and [`jpeg_compress_boxes`](FrameSettings::jpeg_compress_boxes), which can
    /// leave those boxes plain, are forwarded. They are validated as on a pixel encode; every other
    /// set field is ignored, as the other pixel-encode knobs are. Metadata attached with
    /// [`JxlEncoder::with_exif`]/[`JxlEncoder::with_xmp`] is
    /// **not** applied on this path: libjxl already carries the JPEG's own EXIF/XMP into the
    /// container automatically, and duplicating those boxes would corrupt the reconstruction
    /// metadata's byte accounting.
    ///
    /// # Errors
    ///
    /// Returns an [`ErrorKind::InvalidInput`](gamut_core::ErrorKind::InvalidInput) error on an
    /// empty or malformed JPEG codestream or a [`FrameSettings`] number outside libjxl's range (a
    /// Brotli effort above `11`, say), and an
    /// [`ErrorKind::Unsupported`](gamut_core::ErrorKind::Unsupported) error if the JPEG uses features whose reconstruction metadata
    /// libjxl cannot represent — or if the built-in encoder is not compiled into this build, since
    /// jbrd recompression is **never** delegated to a pushed backend: libjxl re-packs the JPEG and
    /// writes this container itself.
    pub fn recompress_jpeg(&self, jpeg: &[u8], out: &mut Vec<u8>) -> Result<usize> {
        self.frame_settings.validate()?;
        #[cfg(all(
            feature = "encode",
            any(not(target_arch = "wasm32"), target_os = "emscripten")
        ))]
        {
            crate::ffi::recompress(self, jpeg, out)
        }
        #[cfg(not(all(
            feature = "encode",
            any(not(target_arch = "wasm32"), target_os = "emscripten")
        )))]
        {
            let _ = (jpeg, out);
            Err(no_encode_backend())
        }
    }
}

/// The most coded bits per sample that level 5 allows a lossless image or an alpha channel.
const LEVEL_5_MAX_BITS: u32 = 12;
/// The largest width or height level 5 allows.
const LEVEL_5_MAX_SIDE: u64 = 1 << 18;
/// The most pixels level 5 allows.
const LEVEL_5_MAX_PIXELS: u64 = 1 << 28;
/// The largest ICC profile level 5 allows, in uncompressed bytes.
const LEVEL_5_MAX_ICC_BYTES: usize = 1 << 22;

/// Whether an image is past codestream level 5, so that it needs level 10 and with it the container.
///
/// Mirrors `VerifyLevelSettings` of the pinned libjxl (0.13.0, `lib/jxl/encode.cc`) for what this
/// crate can ask of it. Its other triggers are out of reach: more than four extra channels, and a
/// CMYK black channel. This crate declares alpha at the same coded depth as colour, and libjxl limits
/// the colour depth only when the original profile is kept, which here means lossless.
///
/// The profile is counted at the size given. For a lossy image libjxl drops a profile that a
/// structured encoding can state, whatever its size, which only its colour management can tell; so
/// this may ask for level 10 where libjxl ends up not needing it, never the reverse.
fn needs_level_10(
    lossless: bool,
    coded_bits: u32,
    has_alpha: bool,
    dims: Dimensions,
    icc_bytes: usize,
) -> bool {
    let (width, height) = (u64::from(dims.width()), u64::from(dims.height()));
    (coded_bits > LEVEL_5_MAX_BITS && (lossless || has_alpha))
        || width.max(height) > LEVEL_5_MAX_SIDE
        || width * height > LEVEL_5_MAX_PIXELS
        || icc_bytes > LEVEL_5_MAX_ICC_BYTES
}

/// The `metadata` feature: writes the three carriers JPEG XL holds — EXIF to
/// [`with_exif`](JxlEncoder::with_exif) (`Exif` box), XMP to [`with_xmp`](JxlEncoder::with_xmp)
/// (`xml ` box) and ICC as the codestream's colour encoding — so `with_metadata` /
/// `with_encoded_metadata` and their precedence are the facade's. An EXIF or XMP carrier makes the
/// output the container, and an explicit [`Container::Codestream`] an error, exactly as for the raw
/// setters. A legacy IPTC-IIM stream (no JPEG XL carrier) and a C2PA manifest store (the `jumb`
/// box is not written by this crate) are refused.
///
/// Two refusals are this encoder's own:
///
/// - an XMP packet that is not UTF-8 — the `xml ` box holds text;
/// - an ICC profile that differs from a colour encoding the caller chose **explicitly** through
///   [`with_color`](JxlEncoder::with_color) or [`with_icc_profile`](JxlEncoder::with_icc_profile):
///   in JPEG XL the profile *is* the codestream's colour encoding, so routing it would discard
///   that choice. Absent an explicit choice (the sRGB default, or a profile an earlier metadata
///   call routed in) the profile is applied, and a later explicit call still wins.
#[cfg(feature = "metadata")]
impl gamut_metadata::MetadataSink for JxlEncoder {
    const CARRIERS: &'static [gamut_metadata::Carrier] = &[
        gamut_metadata::Carrier::Exif,
        gamut_metadata::Carrier::Xmp,
        gamut_metadata::Carrier::Icc,
    ];

    fn write_exif(self, tiff: &[u8]) -> Result<Self> {
        Ok(self.with_exif(tiff))
    }

    fn write_xmp(self, packet: &[u8]) -> Result<Self> {
        if std::str::from_utf8(packet).is_err() {
            return Err(Error::invalid_input(
                env!("CARGO_PKG_NAME"),
                "JXL: XMP packet is not UTF-8",
            ));
        }
        Ok(self.with_xmp(packet))
    }

    fn write_icc(mut self, profile: &[u8]) -> Result<Self> {
        if self.color_explicit && self.icc_profile.as_deref() != Some(profile) {
            return Err(Error::invalid_input(
                env!("CARGO_PKG_NAME"),
                "JXL: metadata ICC profile conflicts with the explicit colour encoding",
            ));
        }
        // Assigned directly, not through `with_icc_profile`: a routed profile is not an explicit
        // choice, so a later metadata call may replace it (last write wins).
        self.icc_profile = Some(profile.to_vec());
        Ok(self)
    }
}

/// Implements [`EncodeImage`] for each supported pixel layout by describing the raster as a
/// [`JxlImageRef`] and handing it to the backend dispatcher. The channel layout is derived from the
/// layout brand's [`Pixel::FORMAT`], so there is exactly one table of layout facts in the crate; the
/// macro only names the sample-storage variant.
macro_rules! impl_encode_image {
    ($($pixel:ty => $variant:ident;)*) => {$(
        impl EncodeImage<$pixel> for JxlEncoder {
            fn encode_image(&self, image: ImageRef<'_, $pixel>, out: &mut Vec<u8>) -> Result<usize> {
                let described = JxlImageRef::new(
                    <$pixel as Pixel>::FORMAT,
                    image.dimensions(),
                    JxlSamples::$variant(image.as_samples()),
                )?;
                self.dispatch_encode(&described, out)
            }
        }
    )*};
}

impl_encode_image! {
    Gray8       => U8;
    GrayAlpha8  => U8;
    Rgb8        => U8;
    Rgba8       => U8;
    Gray16      => U16;
    GrayAlpha16 => U16;
    Rgb16       => U16;
    Rgba16      => U16;
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;
    use crate::config::{DecodingSpeed, ProgressiveDc, Toggle};

    #[cfg(feature = "metadata")]
    #[test]
    fn the_carriers_jpeg_xl_cannot_hold_are_refused() {
        use gamut_metadata::MetadataSink;
        for (iptc_iim, c2pa) in [(true, false), (false, true)] {
            let mut blocks = gamut_metadata::EncodedMetadata::default();
            blocks.iptc_iim = iptc_iim.then(|| vec![0x1c, 0x02, 0x05]);
            blocks.c2pa = c2pa.then(|| vec![0u8; 4]);
            let err = JxlEncoder::new()
                .with_encoded_metadata(&blocks)
                .unwrap_err();
            assert_eq!(err.kind(), gamut_core::ErrorKind::Unsupported);
        }
    }

    #[cfg(feature = "metadata")]
    #[test]
    fn a_bare_exif_stream_is_routed_unchanged() {
        use gamut_metadata::MetadataSink;
        // The marker strip must not eat a stream that never carried the `Exif\0\0` signature.
        let mut bare = gamut_metadata::EncodedMetadata::default();
        bare.exif = Some(b"MM\0*\0\0\0\x08".to_vec());
        let enc = JxlEncoder::new().with_encoded_metadata(&bare).unwrap();
        assert_eq!(enc.exif(), bare.exif.as_deref());
    }

    #[cfg(feature = "metadata")]
    #[test]
    fn an_xmp_packet_that_is_not_utf8_is_refused() {
        use gamut_metadata::MetadataSink;
        let err = JxlEncoder::new().write_xmp(&[0xFF, 0xFE]).unwrap_err();
        assert_eq!(err.kind(), gamut_core::ErrorKind::InvalidInput);
        assert_eq!(err.static_message(), Some("JXL: XMP packet is not UTF-8"));
        let enc = JxlEncoder::new().write_xmp(b"<x/>").unwrap();
        assert_eq!(enc.xmp(), Some(&b"<x/>"[..]));
    }

    /// Routes the ICC profile `icc` into `encoder` as the metadata facade would.
    #[cfg(feature = "metadata")]
    fn route_icc(encoder: JxlEncoder, icc: &[u8]) -> Result<JxlEncoder> {
        gamut_metadata::MetadataSink::write_icc(encoder, icc)
    }

    #[cfg(feature = "metadata")]
    #[test]
    fn a_metadata_profile_refuses_to_replace_an_explicit_colour_encoding() {
        // Issue #626: an explicit choice — even the default's own value — is not overwritten.
        for chosen in [
            JxlEncoder::new().with_color(ColorSpec::Srgb),
            JxlEncoder::new().with_icc_profile(b"other"),
        ] {
            let err = route_icc(chosen, b"profile").unwrap_err();
            assert_eq!(err.kind(), gamut_core::ErrorKind::InvalidInput);
            assert_eq!(
                err.static_message(),
                Some("JXL: metadata ICC profile conflicts with the explicit colour encoding")
            );
        }
    }

    #[cfg(feature = "metadata")]
    #[test]
    fn a_metadata_profile_applies_when_no_colour_encoding_was_chosen() {
        let enc = route_icc(JxlEncoder::new(), b"profile").unwrap();
        assert_eq!(enc.icc_profile(), Some(&b"profile"[..]));
    }

    #[cfg(feature = "metadata")]
    #[test]
    fn a_metadata_profile_equal_to_the_explicit_one_is_no_conflict() {
        let enc = route_icc(JxlEncoder::new().with_icc_profile(b"profile"), b"profile").unwrap();
        assert_eq!(enc.icc_profile(), Some(&b"profile"[..]));
    }

    #[cfg(feature = "metadata")]
    #[test]
    fn a_second_metadata_profile_replaces_one_routed_in_by_metadata() {
        let first = route_icc(JxlEncoder::new(), b"first").unwrap();
        let enc = route_icc(first, b"second").unwrap();
        assert_eq!(enc.icc_profile(), Some(&b"second"[..]));
    }

    #[cfg(feature = "metadata")]
    #[test]
    fn an_explicit_color_spec_after_the_metadata_overrides_its_profile() {
        let enc = route_icc(JxlEncoder::new(), b"profile")
            .unwrap()
            .with_color(ColorSpec::Pq);
        assert_eq!(enc.color(), ColorSpec::Pq);
        assert_eq!(enc.icc_profile(), None);
    }

    #[test]
    fn with_color_and_with_icc_profile_replace_each_other() {
        let icc = JxlEncoder::new()
            .with_color(ColorSpec::Hlg)
            .with_icc_profile(b"profile");
        assert_eq!(icc.icc_profile(), Some(&b"profile"[..]));
        assert_ne!(icc, JxlEncoder::new().with_color(ColorSpec::Hlg));
        let spec = icc.with_color(ColorSpec::Pq);
        assert_eq!(spec.color(), ColorSpec::Pq);
        assert_eq!(spec.icc_profile(), None);
    }

    #[test]
    fn default_and_new_are_lossless() {
        assert!(JxlEncoder::default().is_lossless());
        assert!(JxlEncoder::new().is_lossless());
        assert_eq!(JxlEncoder::new(), JxlEncoder::lossless());
        assert_eq!(JxlEncoder::default(), JxlEncoder::lossless());
        // A lossless encoder exposes no distance.
        assert_eq!(JxlEncoder::lossless().distance(), None);
    }

    #[test]
    fn defaults_are_squirrel_effort_auto_modular_and_auto_container() {
        let enc = JxlEncoder::new();
        assert_eq!(enc.effort(), Effort::Squirrel);
        assert_eq!(enc.modular(), ModularMode::Auto);
        assert_eq!(enc.frame_settings(), FrameSettings::default());
        assert_eq!(enc.container(), Container::Auto);
    }

    #[test]
    fn lossy_carries_its_distance_and_is_not_lossless() {
        let d = Distance::new(2.5).unwrap();
        let enc = JxlEncoder::lossy(d);
        assert!(!enc.is_lossless());
        assert_eq!(enc.distance(), Some(d));
    }

    #[test]
    fn builders_are_chainable_and_preserve_mode() {
        let enc = JxlEncoder::lossy(Distance::new(3.0).unwrap())
            .with_effort(Effort::Glacier)
            .with_container(Container::IsoBmff);
        assert_eq!(enc.effort(), Effort::Glacier);
        assert_eq!(enc.container(), Container::IsoBmff);
        // The builders touch only their own field, not the mode.
        assert!(!enc.is_lossless());
        assert_eq!(enc.distance(), Some(Distance::new(3.0).unwrap()));

        // with_effort on a lossless encoder keeps it lossless.
        let l = JxlEncoder::lossless().with_effort(Effort::Lightning);
        assert!(l.is_lossless());
        assert_eq!(l.effort(), Effort::Lightning);
    }

    #[test]
    fn with_modular_is_chainable_and_touches_only_its_own_field() {
        let enc = JxlEncoder::lossy(Distance::new(3.0).unwrap())
            .with_modular(ModularMode::Modular)
            .with_effort(Effort::Kitten);
        assert_eq!(enc.modular(), ModularMode::Modular);
        assert_eq!(enc.effort(), Effort::Kitten);
        assert!(!enc.is_lossless());
        assert_eq!(enc.distance(), Some(Distance::new(3.0).unwrap()));

        // Each variant survives the round trip through the builder, mode untouched.
        for modular in [ModularMode::Auto, ModularMode::VarDct, ModularMode::Modular] {
            let l = JxlEncoder::lossless().with_modular(modular);
            assert_eq!(l.modular(), modular);
            assert!(l.is_lossless());
        }

        // The knob participates in configuration equality.
        assert_ne!(
            JxlEncoder::new().with_modular(ModularMode::Modular),
            JxlEncoder::new()
        );
        assert_eq!(
            JxlEncoder::new().with_modular(ModularMode::Auto),
            JxlEncoder::new()
        );
    }

    #[test]
    fn with_frame_settings_is_chainable_and_touches_only_its_own_field() {
        let settings = FrameSettings::default()
            .with_progressive_ac(Toggle::On)
            .with_decoding_speed(DecodingSpeed::Tier2);
        let enc = JxlEncoder::lossy(Distance::new(3.0).unwrap())
            .with_frame_settings(settings)
            .with_effort(Effort::Kitten);
        assert_eq!(enc.frame_settings(), settings);
        assert_eq!(enc.effort(), Effort::Kitten);
        assert_eq!(enc.modular(), ModularMode::Auto);
        assert_eq!(enc.distance(), Some(Distance::new(3.0).unwrap()));

        // The settings participate in configuration equality; the default is no change at all.
        assert_ne!(
            JxlEncoder::new().with_frame_settings(settings),
            JxlEncoder::new()
        );
        assert_eq!(
            JxlEncoder::new().with_frame_settings(FrameSettings::default()),
            JxlEncoder::new()
        );
    }

    #[test]
    fn with_alpha_distance_is_chainable_and_touches_only_its_own_field() {
        let alpha = AlphaDistance::new(2.0).unwrap();
        let enc = JxlEncoder::lossy(Distance::new(3.0).unwrap())
            .with_alpha_distance(alpha)
            .with_effort(Effort::Kitten);
        assert_eq!(enc.alpha_distance(), Some(alpha));
        assert_eq!(enc.distance(), Some(Distance::new(3.0).unwrap()));
        assert_eq!(enc.effort(), Effort::Kitten);
        assert_eq!(JxlEncoder::new().alpha_distance(), None);

        // The alpha distance participates in configuration equality.
        assert_ne!(
            JxlEncoder::new().with_alpha_distance(AlphaDistance::LOSSLESS),
            JxlEncoder::new()
        );
    }

    #[test]
    fn lossless_rejects_a_lossy_alpha_distance_but_accepts_lossless_alpha() {
        let error = JxlEncoder::lossless()
            .with_alpha_distance(AlphaDistance::new(1.0).unwrap())
            .validate_alpha_distance()
            .unwrap_err();
        assert_eq!(error.kind(), gamut_core::ErrorKind::InvalidInput);
        assert_eq!(
            error.static_message(),
            Some("JXL: lossless encoding cannot code alpha at a lossy distance")
        );
        assert!(
            JxlEncoder::lossless()
                .with_alpha_distance(AlphaDistance::LOSSLESS)
                .validate_alpha_distance()
                .is_ok()
        );
        assert!(JxlEncoder::lossless().validate_alpha_distance().is_ok());
        // Lossy colour takes any alpha distance.
        assert!(
            JxlEncoder::lossy(Distance::new(1.0).unwrap())
                .with_alpha_distance(AlphaDistance::new(25.0).unwrap())
                .validate_alpha_distance()
                .is_ok()
        );
    }

    #[test]
    fn lossless_rejects_photon_noise_but_accepts_iso_zero() {
        let noisy = FrameSettings::default().with_photon_noise_iso(1);
        let error = JxlEncoder::lossless()
            .with_frame_settings(noisy)
            .validate_photon_noise()
            .unwrap_err();
        assert_eq!(
            error.static_message(),
            Some("JXL: lossless encoding cannot add photon noise")
        );
        let silent = FrameSettings::default().with_photon_noise_iso(0);
        assert!(
            JxlEncoder::lossless()
                .with_frame_settings(silent)
                .validate_photon_noise()
                .is_ok()
        );
        assert!(JxlEncoder::lossless().validate_photon_noise().is_ok());
        assert!(
            JxlEncoder::lossy(Distance::new(1.0).unwrap())
                .with_frame_settings(noisy)
                .validate_photon_noise()
                .is_ok()
        );
    }

    #[test]
    fn dispatch_refuses_invalid_settings_before_consulting_any_backend() {
        for enc in [
            JxlEncoder::lossless().with_alpha_distance(AlphaDistance::new(1.0).unwrap()),
            JxlEncoder::lossless()
                .with_frame_settings(FrameSettings::default().with_photon_noise_iso(100)),
            JxlEncoder::new().with_frame_settings(FrameSettings::default().with_brotli_effort(12)),
            JxlEncoder::lossless()
                .with_frame_settings(FrameSettings::default().with_gaborish(Toggle::On)),
        ] {
            let backend = FixedBackend::new(vec![0xFF, 0x0A, 0x55]);
            let (supports, _) = backend.counters();
            let enc = enc.with_backend(backend);
            let mut out = Vec::new();
            let error = enc.dispatch_encode(&gray_image(), &mut out).unwrap_err();
            assert_eq!(error.kind(), gamut_core::ErrorKind::InvalidInput);
            assert_eq!(supports.load(Ordering::SeqCst), 0);
            assert!(out.is_empty());
        }
    }

    #[test]
    fn recompress_jpeg_refuses_a_brotli_effort_above_eleven() {
        let error = JxlEncoder::new()
            .with_frame_settings(FrameSettings::default().with_brotli_effort(12))
            .recompress_jpeg(&[0xFF, 0xD8], &mut Vec::new())
            .unwrap_err();
        assert_eq!(
            error.static_message(),
            Some("JXL: Brotli effort must be in 0..=11")
        );
    }

    #[test]
    fn lossless_rejects_forced_vardct_but_accepts_the_others() {
        let error = JxlEncoder::lossless()
            .with_modular(ModularMode::VarDct)
            .validate_modular()
            .unwrap_err();
        assert_eq!(error.kind(), gamut_core::ErrorKind::InvalidInput);
        assert_eq!(
            error.static_message(),
            Some("JXL: lossless encoding cannot force VarDCT mode")
        );

        // Modular agrees with what libjxl already does for lossless, and Auto is the default.
        assert!(
            JxlEncoder::lossless()
                .with_modular(ModularMode::Modular)
                .validate_modular()
                .is_ok()
        );
        assert!(JxlEncoder::lossless().validate_modular().is_ok());

        // Lossy accepts every coding tool, VarDCT included.
        for modular in [ModularMode::Auto, ModularMode::VarDct, ModularMode::Modular] {
            assert!(
                JxlEncoder::lossy(Distance::new(1.0).unwrap())
                    .with_modular(modular)
                    .validate_modular()
                    .is_ok(),
                "lossy + {modular:?} should be accepted"
            );
        }
    }

    #[cfg(all(
        feature = "encode",
        any(not(target_arch = "wasm32"), target_os = "emscripten")
    ))]
    #[test]
    fn recompress_jpeg_rejects_empty_input() {
        let mut out = Vec::new();
        let err = JxlEncoder::new()
            .recompress_jpeg(&[], &mut out)
            .unwrap_err();
        assert_eq!(err.kind(), gamut_core::ErrorKind::InvalidInput);
        assert_eq!(err.static_message(), Some("JXL: empty JPEG input"));
        // No output was produced on the rejected path.
        assert!(out.is_empty());
    }

    #[cfg(not(all(
        feature = "encode",
        any(not(target_arch = "wasm32"), target_os = "emscripten")
    )))]
    #[test]
    fn recompress_jpeg_without_the_builtin_is_unsupported() {
        // jbrd recompression is never delegated to a pushed backend, so with no built-in tail it is
        // unsupported regardless of the registry.
        let mut out = Vec::new();
        let enc = JxlEncoder::new().with_backend(FixedBackend::new(vec![0xFF, 0x0A, 0x01]));
        assert!(matches!(
            enc.recompress_jpeg(&[0xFF, 0xD8], &mut out),
            Err(error) if error.kind() == gamut_core::ErrorKind::Unsupported
        ));
        assert!(out.is_empty());
    }

    #[test]
    fn no_encode_backend_is_the_pinned_refusal() {
        let error = no_encode_backend();
        assert_eq!(error.kind(), gamut_core::ErrorKind::Unsupported);
        assert_eq!(
            error.static_message(),
            Some(
                "JXL: no encode backend (enable the `encode` feature or push a codestream backend)"
            )
        );
    }

    #[test]
    fn resolve_coded_bits_defaults_to_the_sample_width() {
        let enc = JxlEncoder::new();
        assert_eq!(resolve_coded_bits(&enc, 8).unwrap(), 8);
        assert_eq!(resolve_coded_bits(&enc, 16).unwrap(), 16);
    }

    #[test]
    fn resolve_coded_bits_honours_and_bounds_the_override() {
        assert_eq!(
            resolve_coded_bits(&JxlEncoder::new().with_bit_depth(BitDepth::Ten), 16).unwrap(),
            10
        );
        // The storage width itself is the inclusive upper bound.
        assert_eq!(
            resolve_coded_bits(&JxlEncoder::new().with_bit_depth(BitDepth::Sixteen), 16).unwrap(),
            16
        );
        assert_eq!(
            resolve_coded_bits(&JxlEncoder::new().with_bit_depth(BitDepth::Eight), 8).unwrap(),
            8
        );
        // Anything wider than the buffer is rejected.
        let error =
            resolve_coded_bits(&JxlEncoder::new().with_bit_depth(BitDepth::Ten), 8).unwrap_err();
        assert_eq!(error.kind(), gamut_core::ErrorKind::InvalidInput);
        assert_eq!(
            error.static_message(),
            Some("JXL: coded bit depth must not exceed the sample width")
        );
    }

    /// [`needs_level_10`] for a lossy opaque 1×1 image with no profile, varied by the caller.
    fn level_10_of_size(width: u32, height: u32) -> bool {
        let dims = Dimensions::new(width, height).unwrap();
        needs_level_10(false, 8, false, dims, 0)
    }

    #[test]
    fn level_10_starts_above_12_bits_where_the_depth_counts() {
        let dims = Dimensions::new(1, 1).unwrap();
        for (lossless, has_alpha, limited) in [
            (true, false, true),
            (true, true, true),
            (false, true, true),
            // Lossy colour is coded in XYB, whatever depth is declared.
            (false, false, false),
        ] {
            let at = |bits| needs_level_10(lossless, bits, has_alpha, dims, 0);
            assert!(!at(12), "lossless {lossless}, alpha {has_alpha}");
            assert_eq!(at(13), limited, "lossless {lossless}, alpha {has_alpha}");
        }
    }

    #[test]
    fn level_10_starts_above_a_side_of_2_pow_18() {
        assert!(!level_10_of_size(1 << 18, 1));
        assert!(level_10_of_size((1 << 18) + 1, 1));
        assert!(!level_10_of_size(1, 1 << 18));
        assert!(level_10_of_size(1, (1 << 18) + 1));
    }

    #[test]
    fn level_10_starts_above_2_pow_28_pixels() {
        assert!(!level_10_of_size(1 << 14, 1 << 14));
        assert!(level_10_of_size((1 << 14) + 1, 1 << 14));
        // The product is past `u32`, and must not wrap back under the limit.
        assert!(level_10_of_size(1 << 16, 1 << 16));
    }

    #[test]
    fn level_10_starts_above_a_4_mib_icc_profile() {
        let dims = Dimensions::new(1, 1).unwrap();
        assert!(!needs_level_10(true, 8, false, dims, 1 << 22));
        assert!(needs_level_10(true, 8, false, dims, (1 << 22) + 1));
    }

    /// A 1×1 16-bit gray image, which a lossless encode codes at level 10.
    fn gray16_image() -> JxlImageRef<'static> {
        JxlImageRef::new(
            gamut_core::PixelFormat::Gray16,
            Dimensions::new(1, 1).unwrap(),
            JxlSamples::U16(&[0x1234]),
        )
        .unwrap()
    }

    #[test]
    fn an_explicit_codestream_refuses_what_needs_the_container_ahead_of_any_backend() {
        let level =
            "JXL: the image needs codestream level 10, which requires the ISO BMFF container";
        let boxes = "JXL: Exif/XMP metadata requires the ISO BMFF container";
        for (enc, image, message) in [
            (JxlEncoder::lossless(), gray16_image(), level),
            (
                JxlEncoder::lossless().with_icc_profile(&vec![0; (1 << 22) + 1]),
                gray_image(),
                level,
            ),
            (JxlEncoder::new().with_exif(&[1]), gray_image(), boxes),
            (JxlEncoder::new().with_xmp(b"<x/>"), gray_image(), boxes),
        ] {
            let backend = FixedBackend::new(vec![0xFF, 0x0A, 0x55]);
            let (supports, _) = backend.counters();
            let enc = enc
                .with_container(Container::Codestream)
                .with_backend(backend);
            let mut out = Vec::new();
            let error = enc.dispatch_encode(&image, &mut out).unwrap_err();
            assert_eq!(error.kind(), gamut_core::ErrorKind::InvalidInput);
            assert_eq!(error.static_message(), Some(message));
            assert_eq!(supports.load(Ordering::SeqCst), 0);
            assert!(out.is_empty());
        }
    }

    /// The container a backend's `FF 0A 55` is written in, configured by `configure`.
    fn wrapped(configure: impl FnOnce(JxlContainer<'_>) -> JxlContainer<'_>) -> Vec<u8> {
        let mut out = Vec::new();
        configure(JxlContainer::new())
            .write(&[0xFF, 0x0A, 0x55], &mut out)
            .unwrap();
        out
    }

    #[test]
    fn a_backends_codestream_is_framed_as_the_configuration_asks() {
        // Whatever the build: without the libjxl tail, the backend is the only encoder there is.
        let bare = vec![0xFF, 0x0A, 0x55];
        let new = JxlEncoder::new;
        for (enc, image, expected) in [
            (new(), gray_image(), bare.clone()),
            (
                new().with_container(Container::Codestream),
                gray_image(),
                bare,
            ),
            (
                new().with_container(Container::IsoBmff),
                gray_image(),
                wrapped(|c| c),
            ),
            // Metadata alone selects the container under the default `Auto`.
            (
                new().with_exif(&[1]),
                gray_image(),
                wrapped(|c| c.with_exif(&[1])),
            ),
            (
                new().with_xmp(b"<x/>"),
                gray_image(),
                wrapped(|c| c.with_xmp(b"<x/>")),
            ),
            // So does the level, which either container states.
            (
                new(),
                gray16_image(),
                wrapped(|c| c.with_level(CodestreamLevel::Ten)),
            ),
            (
                new().with_container(Container::IsoBmff),
                gray16_image(),
                wrapped(|c| c.with_level(CodestreamLevel::Ten)),
            ),
        ] {
            let enc = enc.with_backend(FixedBackend::new(vec![0xFF, 0x0A, 0x55]));
            let mut out = vec![0xEE];
            let written = enc.dispatch_encode(&image, &mut out).unwrap();
            assert_eq!(out[1..], expected);
            assert_eq!((out[0], written), (0xEE, expected.len()));
        }
    }

    #[test]
    fn backend_output_that_is_not_a_bare_codestream_is_refused() {
        for output in [Vec::new(), vec![0xFF], wrapped(|c| c)] {
            for container in [Container::Auto, Container::IsoBmff] {
                let enc = JxlEncoder::new()
                    .with_container(container)
                    .with_backend(FixedBackend::new(output.clone()));
                let mut out = Vec::new();
                let error = enc.dispatch_encode(&gray_image(), &mut out).unwrap_err();
                assert_eq!(error.kind(), gamut_core::ErrorKind::InvalidInput);
                assert_eq!(
                    error.static_message(),
                    Some(
                        "JXL: the encode backend did not return a bare codestream (signature FF 0A)"
                    )
                );
                assert!(out.is_empty());
            }
        }
    }

    #[test]
    fn an_empty_metadata_payload_is_refused_ahead_of_any_backend() {
        for enc in [
            JxlEncoder::new().with_exif(&[]),
            JxlEncoder::new().with_xmp(&[]),
        ] {
            let backend = FixedBackend::new(vec![0xFF, 0x0A, 0x55]);
            let (supports, _) = backend.counters();
            let error = enc
                .with_backend(backend)
                .dispatch_encode(&gray_image(), &mut Vec::new())
                .unwrap_err();
            assert_eq!(error.static_message(), Some("JXL: empty metadata payload"));
            assert_eq!(supports.load(Ordering::SeqCst), 0);
        }
    }

    #[test]
    fn encode_request_mirrors_the_configuration() {
        let enc = JxlEncoder::lossy(Distance::new(4.0).unwrap())
            .with_alpha_distance(AlphaDistance::LOSSLESS)
            .with_effort(Effort::Tortoise)
            .with_modular(ModularMode::Modular)
            .with_frame_settings(
                FrameSettings::default()
                    .with_responsive(Toggle::Off)
                    .with_progressive_dc(ProgressiveDc::TwoLevels),
            )
            .with_color(ColorSpec::Hlg)
            .with_orientation(Orientation::FlipVertical)
            .with_bit_depth(BitDepth::Twelve);
        let pixels = [0u16; 4];
        let image = JxlImageRef::new(
            gamut_core::PixelFormat::Gray16,
            gamut_core::Dimensions::new(2, 2).unwrap(),
            JxlSamples::U16(&pixels),
        )
        .unwrap();
        let req = enc.encode_request(&image).unwrap();
        assert_eq!(req.pixel_format(), image.format());
        assert_eq!(req.dimensions(), image.dimensions());
        assert_eq!(req.distance(), Some(Distance::new(4.0).unwrap()));
        assert_eq!(req.alpha_distance(), Some(AlphaDistance::LOSSLESS));
        assert!(!req.is_lossless());
        assert_eq!(req.effort(), Effort::Tortoise);
        assert_eq!(req.modular(), ModularMode::Modular);
        assert_eq!(
            req.frame_settings(),
            FrameSettings::default()
                .with_responsive(Toggle::Off)
                .with_progressive_dc(ProgressiveDc::TwoLevels)
        );
        assert_eq!(req.coded_bit_depth(), 12);
        assert_eq!(req.color(), ColorSpec::Hlg);
        assert_eq!(req.orientation(), Orientation::FlipVertical);

        // A lossless encoder without an override reports no distance and the storage width.
        let lossless = JxlEncoder::lossless();
        let req = lossless.encode_request(&image).unwrap();
        assert!(req.is_lossless());
        assert_eq!(req.distance(), None);
        assert_eq!(req.alpha_distance(), None);
        assert_eq!(req.coded_bit_depth(), 16);
        assert_eq!(req.modular(), ModularMode::Auto);
        assert_eq!(req.frame_settings(), FrameSettings::default());
    }

    #[test]
    fn encode_request_propagates_a_bad_bit_depth_override() {
        let pixels = [0u8; 4];
        let image = JxlImageRef::new(
            gamut_core::PixelFormat::Gray8,
            gamut_core::Dimensions::new(2, 2).unwrap(),
            JxlSamples::U8(&pixels),
        )
        .unwrap();
        assert!(
            JxlEncoder::new()
                .with_bit_depth(BitDepth::Ten)
                .encode_request(&image)
                .is_err()
        );
    }

    /// A backend that answers `supports` from a flag and `encode` with a canned outcome, recording
    /// how often each was called.
    struct FixedBackend {
        supported: bool,
        outcome: Result<Vec<u8>>,
        supports_calls: Arc<AtomicUsize>,
        encode_calls: Arc<AtomicUsize>,
    }

    impl FixedBackend {
        /// A backend that accepts everything and returns `bytes`.
        fn new(bytes: Vec<u8>) -> Self {
            Self {
                supported: true,
                outcome: Ok(bytes),
                supports_calls: Arc::new(AtomicUsize::new(0)),
                encode_calls: Arc::new(AtomicUsize::new(0)),
            }
        }

        /// A backend that declines at `supports` time.
        fn declining() -> Self {
            Self {
                supported: false,
                outcome: Ok(Vec::new()),
                supports_calls: Arc::new(AtomicUsize::new(0)),
                encode_calls: Arc::new(AtomicUsize::new(0)),
            }
        }

        /// A backend that accepts and then returns `error`.
        fn failing(error: Error) -> Self {
            Self {
                supported: true,
                outcome: Err(error),
                supports_calls: Arc::new(AtomicUsize::new(0)),
                encode_calls: Arc::new(AtomicUsize::new(0)),
            }
        }

        /// A shared handle to this backend's call counters, readable after it is pushed.
        fn counters(&self) -> (Arc<AtomicUsize>, Arc<AtomicUsize>) {
            (
                Arc::clone(&self.supports_calls),
                Arc::clone(&self.encode_calls),
            )
        }
    }

    impl JxlCodestreamEncoder for FixedBackend {
        fn supports(&mut self, _req: &JxlEncodeRequest<'_>) -> bool {
            self.supports_calls.fetch_add(1, Ordering::SeqCst);
            self.supported
        }

        fn encode(
            &mut self,
            _req: &JxlEncodeRequest<'_>,
            _image: &JxlImageRef<'_>,
        ) -> Result<Vec<u8>> {
            self.encode_calls.fetch_add(1, Ordering::SeqCst);
            match &self.outcome {
                Ok(bytes) => Ok(bytes.clone()),
                Err(error) if error.kind() == gamut_core::ErrorKind::Unsupported => {
                    Err(Error::unsupported(
                        env!("CARGO_PKG_NAME"),
                        error
                            .static_message()
                            .unwrap_or("JXL: test backend refusal"),
                    ))
                }
                Err(error) if error.kind() == gamut_core::ErrorKind::InvalidInput => {
                    Err(Error::invalid_input(
                        env!("CARGO_PKG_NAME"),
                        error
                            .static_message()
                            .unwrap_or("JXL: test backend failure"),
                    ))
                }
                Err(_) => Err(Error::invalid_input(
                    env!("CARGO_PKG_NAME"),
                    "JXL: test backend failure",
                )),
            }
        }
    }

    /// A 2×2 Gray8 raster, and its `JxlImageRef`.
    const GRAY_2X2: [u8; 4] = [1, 2, 3, 4];

    /// Describes [`GRAY_2X2`] for the dispatcher.
    fn gray_image() -> JxlImageRef<'static> {
        JxlImageRef::new(
            gamut_core::PixelFormat::Gray8,
            gamut_core::Dimensions::new(2, 2).unwrap(),
            JxlSamples::U8(&GRAY_2X2),
        )
        .expect("valid raster")
    }

    #[test]
    fn first_supporting_backend_wins_and_later_ones_are_untouched() {
        let first = FixedBackend::new(vec![0xFF, 0x0A, 0x11]);
        let second = FixedBackend::new(vec![0xFF, 0x0A, 0x22]);
        let (_, first_encodes) = first.counters();
        let (second_supports, second_encodes) = second.counters();

        let enc = JxlEncoder::new().with_backend(first).with_backend(second);

        let mut out = vec![0xEE];
        let written = enc.dispatch_encode(&gray_image(), &mut out).unwrap();
        assert_eq!(written, 3);
        // The output is appended after the caller's existing bytes.
        assert_eq!(out, vec![0xEE, 0xFF, 0x0A, 0x11]);
        assert_eq!(first_encodes.load(Ordering::SeqCst), 1);
        // The second backend was never consulted at all.
        assert_eq!(second_supports.load(Ordering::SeqCst), 0);
        assert_eq!(second_encodes.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn a_declining_backend_is_skipped_in_favour_of_the_next() {
        let first = FixedBackend::declining();
        let second = FixedBackend::new(vec![0xFF, 0x0A, 0x22]);
        let (first_supports, first_encodes) = first.counters();
        let (second_supports, second_encodes) = second.counters();

        let enc = JxlEncoder::new().with_backend(first).with_backend(second);

        let mut out = Vec::new();
        assert_eq!(enc.dispatch_encode(&gray_image(), &mut out).unwrap(), 3);
        assert_eq!(out, vec![0xFF, 0x0A, 0x22]);
        assert_eq!(first_supports.load(Ordering::SeqCst), 1);
        // Declining at `supports` means `encode` is never called on it.
        assert_eq!(first_encodes.load(Ordering::SeqCst), 0);
        assert_eq!(second_supports.load(Ordering::SeqCst), 1);
        assert_eq!(second_encodes.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn a_late_unsupported_is_terminal() {
        // `supports` is the only fall-through: an accepting backend's `Unsupported` is the
        // caller's error, and neither a later backend nor the tail is tried.
        let first = FixedBackend::failing(Error::unsupported(
            env!("CARGO_PKG_NAME"),
            "backend changed its mind",
        ));
        let second = FixedBackend::new(vec![0xFF, 0x0A, 0x33]);
        let (_, first_encodes) = first.counters();
        let (second_supports, second_encodes) = second.counters();

        let enc = JxlEncoder::new().with_backend(first).with_backend(second);

        let mut out = Vec::new();
        let error = enc.dispatch_encode(&gray_image(), &mut out).unwrap_err();
        assert_eq!(error.kind(), gamut_core::ErrorKind::Unsupported);
        assert_eq!(error.static_message(), Some("backend changed its mind"));
        assert!(out.is_empty());
        assert_eq!(first_encodes.load(Ordering::SeqCst), 1);
        assert_eq!(second_supports.load(Ordering::SeqCst), 0);
        assert_eq!(second_encodes.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn an_accepted_then_failed_backend_propagates_and_stops_the_chain() {
        let first = FixedBackend::failing(Error::invalid_input(
            env!("CARGO_PKG_NAME"),
            "JXL: test backend failure",
        ));
        let second = FixedBackend::new(vec![0xFF, 0x0A, 0x44]);
        let (_, first_encodes) = first.counters();
        let (second_supports, second_encodes) = second.counters();

        let enc = JxlEncoder::new().with_backend(first).with_backend(second);

        let mut out = Vec::new();
        let error = enc.dispatch_encode(&gray_image(), &mut out).unwrap_err();
        assert_eq!(error.kind(), gamut_core::ErrorKind::InvalidInput);
        assert_eq!(error.static_message(), Some("JXL: test backend failure"));
        assert_eq!(first_encodes.load(Ordering::SeqCst), 1);
        // No later backend — and no built-in tail — was reached.
        assert_eq!(second_supports.load(Ordering::SeqCst), 0);
        assert_eq!(second_encodes.load(Ordering::SeqCst), 0);
        assert!(out.is_empty());
    }

    #[test]
    fn all_backends_declining_falls_through_to_the_builtin_tail() {
        let first = FixedBackend::declining();
        let second = FixedBackend::declining();
        let (first_supports, _) = first.counters();
        let (second_supports, second_encodes) = second.counters();
        let enc = JxlEncoder::new().with_backend(first).with_backend(second);

        let mut out = Vec::new();
        let result = enc.dispatch_encode(&gray_image(), &mut out);
        assert_eq!(first_supports.load(Ordering::SeqCst), 1);
        assert_eq!(second_supports.load(Ordering::SeqCst), 1);
        assert_eq!(second_encodes.load(Ordering::SeqCst), 0);

        if cfg!(all(
            feature = "encode",
            any(not(target_arch = "wasm32"), target_os = "emscripten")
        )) {
            // The libjxl tail encoded it: a real bare codestream, not the backends' bytes.
            let written = result.expect("the built-in tail encodes");
            assert_eq!(written, out.len());
            assert_eq!(&out[..2], &[0xFF, 0x0A]);
        } else {
            // No tail compiled in: the direction is unsupported.
            assert!(matches!(
                result,
                Err(error) if error.kind() == gamut_core::ErrorKind::Unsupported
            ));
            assert!(out.is_empty());
        }
    }

    #[test]
    fn with_no_backend_and_no_builtin_encoding_is_unsupported() {
        // The wasm32 story, asserted directly on the dispatcher so it holds on every host: an empty
        // registry falls to the tail, and the tail's absence is a typed refusal.
        let enc = JxlEncoder::new();
        assert!(enc.backends.is_empty());
        let mut out = Vec::new();
        let result = enc.dispatch_encode(&gray_image(), &mut out);
        assert_eq!(
            result.is_ok(),
            cfg!(all(
                feature = "encode",
                any(not(target_arch = "wasm32"), target_os = "emscripten")
            ))
        );
        if let Err(error) = result {
            assert_eq!(error.kind(), gamut_core::ErrorKind::Unsupported);
        }
    }

    #[test]
    fn a_pushed_backend_supplies_encode_without_any_builtin() {
        // The other half of the wasm32 story: whatever the build, a pushed backend serves the
        // encode, so a target with no libjxl tail still encodes.
        let enc = JxlEncoder::new().with_backend(FixedBackend::new(vec![0xFF, 0x0A, 0x66]));
        let mut out = Vec::new();
        assert_eq!(enc.dispatch_encode(&gray_image(), &mut out).unwrap(), 3);
        assert_eq!(out, vec![0xFF, 0x0A, 0x66]);
    }

    #[test]
    fn a_clone_keeps_its_own_backend_list() {
        // Cloning copies the list (the instances are shared): a backend added after cloning is
        // not seen by the clone.
        let enc = JxlEncoder::new();
        let clone = enc.clone();
        let enc = enc.with_backend(FixedBackend::new(vec![0xFF, 0x0A, 0x77]));

        assert!(clone.backends.is_empty());
        assert_eq!(enc.backends.len(), 1);
    }

    #[test]
    fn equality_compares_configuration_and_ignores_backends() {
        // An encoder with a backend added must still equal a fresh one, because only
        // configuration is compared.
        let enc = JxlEncoder::new().with_backend(FixedBackend::new(vec![0xFF, 0x0A, 0x77]));

        assert_eq!(enc, JxlEncoder::new());
        // ...but a configuration difference is still a difference, or the comparison would be
        // vacuous.
        assert_ne!(enc, JxlEncoder::new().with_effort(Effort::Glacier));
    }

    #[test]
    fn debug_includes_the_backend_count() {
        let enc = JxlEncoder::new();
        assert!(format!("{enc:?}").contains("backends: 0"));
        let enc = enc.with_backend(FixedBackend::new(Vec::new()));
        assert!(format!("{enc:?}").contains("backends: 1"));
    }
}
