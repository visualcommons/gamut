//! [`FrameSettings`]: libjxl's per-frame encoder settings, each unsent until the caller sets it,
//! except as [`FrameSettings::with_resampling`] states.

use gamut_core::{Dimensions, Error, Result};

use super::{
    DecodingSpeed, Distance, EdgePreservingFilter, GroupOrder, ModularGroupSize, ModularPredictor,
    ProgressiveDc, Resampling, Toggle,
};

/// libjxl's per-frame encoder settings beyond the mode, effort and coding tool, each left to libjxl
/// unless set.
///
/// Plain `Copy` data, built from [`FrameSettings::default`] with the chainable `with_*` methods and
/// handed to [`JxlEncoder::with_frame_settings`](crate::JxlEncoder::with_frame_settings):
///
/// | Setting | libjxl frame setting | Mainly shapes |
/// | --- | --- | --- |
/// | [`progressive_ac`](Self::progressive_ac) | `PROGRESSIVE_AC` (spectral AC progression) | VarDCT |
/// | [`qprogressive_ac`](Self::qprogressive_ac) | `QPROGRESSIVE_AC` (quantized AC progression) | VarDCT |
/// | [`progressive_dc`](Self::progressive_dc) | `PROGRESSIVE_DC` (lower-resolution DC passes) | VarDCT |
/// | [`responsive`](Self::responsive) | `RESPONSIVE` (progressive Modular) | Modular parts |
/// | [`decoding_speed`](Self::decoding_speed) | `DECODING_SPEED` (tier `0..=4`) | both |
/// | [`keep_invisible`](Self::keep_invisible) | `KEEP_INVISIBLE` (colour under alpha `0`) | images with alpha |
/// | [`brotli_effort`](Self::brotli_effort) | `BROTLI_EFFORT` (`0..=11`) | JPEG recompression data |
/// | [`jpeg_compress_boxes`](Self::jpeg_compress_boxes) | `JPEG_COMPRESS_BOXES` (compressed metadata boxes) | JPEG recompression |
/// | [`photon_noise_iso`](Self::photon_noise_iso) | `PHOTON_NOISE` (film-grain synthesis) | VarDCT |
/// | [`group_order`](Self::group_order) | `GROUP_ORDER` (scanline or centre first) | both |
/// | [`group_order_center_x`](Self::group_order_center_x), [`_y`](Self::group_order_center_y) | `GROUP_ORDER_CENTER_X`, `_Y` | centre-first frames |
/// | [`resampling`](Self::resampling) | `RESAMPLING` (factor `1`, `2`, `4`, `8`) | both, lossy |
/// | [`adaptive_noise`](Self::adaptive_noise) | `NOISE` | VarDCT |
/// | [`dots`](Self::dots) | `DOTS` | both |
/// | [`patches`](Self::patches) | `PATCHES` | both |
/// | [`edge_preserving_filter`](Self::edge_preserving_filter) | `EPF` (level `0..=3`) | both, lossy |
/// | [`gaborish`](Self::gaborish) | `GABORISH` | both, lossy |
/// | [`modular_color_space`](Self::modular_color_space) | `MODULAR_COLOR_SPACE` (RCT `0..=41`) | lossless colour |
/// | [`modular_group_size`](Self::modular_group_size) | `MODULAR_GROUP_SIZE` | Modular |
/// | [`modular_predictor`](Self::modular_predictor) | `MODULAR_PREDICTOR` | Modular parts |
/// | [`modular_nb_prev_channels`](Self::modular_nb_prev_channels) | `MODULAR_NB_PREV_CHANNELS` (`0..=11`) | Modular parts |
/// | [`modular_ma_tree_learning_percent`](Self::modular_ma_tree_learning_percent) | `MODULAR_MA_TREE_LEARNING_PERCENT` (`0..=100`) | Modular parts |
///
/// Every field defaults to its encoder-default value, which leaves that setting **unsent**, so
/// the default value encodes exactly as an encoder that never named it. The one exception is an
/// unset [`resampling`](Self::resampling) where libjxl's own choice would damage lossless alpha (see
/// [`with_resampling`](Self::with_resampling)). A set field is forwarded
/// to libjxl as-is, and how the settings combine is libjxl's behaviour, reproduced rather than
/// second-guessed: an AC progression also turns responsive mode on, and on a lossless (Modular)
/// frame additionally forces the quantized progression; responsive mode also governs the
/// Modular-coded parts of a lossy VarDCT frame; a lossless frame keeps invisible pixels unless
/// [`keep_invisible`](Self::keep_invisible) is `Off`, a lossy one drops them unless it is `On`. A
/// lossless frame at [`Effort::Lightning`](super::Effort::Lightning) takes libjxl's separate fast
/// path, which reads none of these settings.
///
/// What is **not** forwarded is a setting libjxl would fail on, or one that would break a promise
/// the encoder makes. Each is a typed
/// [`ErrorKind::InvalidInput`](gamut_core::ErrorKind::InvalidInput) error when encoding, stated on
/// the builder concerned.
///
/// [`Effort`](super::Effort) and [`ModularMode`](super::ModularMode) are libjxl frame settings too, but predate this struct and stay
/// separate builders on the encoder.
///
/// Compares with [`PartialEq`] alone, not `Eq` or `Hash`, because
/// [`modular_ma_tree_learning_percent`](Self::modular_ma_tree_learning_percent) is a float.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct FrameSettings {
    /// Spectral progression of the VarDCT AC coefficients.
    progressive_ac: Toggle,
    /// Quantization (least-significant-bit) progression of the VarDCT AC coefficients.
    qprogressive_ac: Toggle,
    /// Lower-resolution DC passes.
    progressive_dc: ProgressiveDc,
    /// Progressive (responsive) Modular encoding.
    responsive: Toggle,
    /// The decoding-speed tier.
    decoding_speed: DecodingSpeed,
    /// Whether the colour of fully transparent pixels is preserved.
    keep_invisible: Toggle,
    /// The Brotli effort (`0..=11`), or `None` to leave it to libjxl.
    brotli_effort: Option<u8>,
    /// Whether a recompressed JPEG's metadata boxes are Brotli-compressed.
    jpeg_compress_boxes: Toggle,
    /// The photon-noise ISO, or `None` to leave it to libjxl (which adds none).
    photon_noise_iso: Option<u32>,
    /// The order groups are stored in.
    group_order: GroupOrder,
    /// The centre column of a centre-first order, or `None` for the middle.
    group_order_center_x: Option<u32>,
    /// The centre row of a centre-first order, or `None` for the middle.
    group_order_center_y: Option<u32>,
    /// The downsampling factor.
    resampling: Resampling,
    /// Adaptive noise generation.
    adaptive_noise: Toggle,
    /// Dots generation.
    dots: Toggle,
    /// Patches generation.
    patches: Toggle,
    /// The edge-preserving filter strength.
    edge_preserving_filter: EdgePreservingFilter,
    /// The gaborish filter.
    gaborish: Toggle,
    /// The reversible colour transform index (`0..=41`), or `None` to leave it to libjxl.
    modular_color_space: Option<u8>,
    /// The Modular group size.
    modular_group_size: ModularGroupSize,
    /// The Modular predictor.
    modular_predictor: ModularPredictor,
    /// The previous-channel MA-tree properties (`0..=11`), or `None` to leave them to libjxl.
    modular_nb_prev_channels: Option<u8>,
    /// The MA-tree learning percentage (`0..=100`), or `None` to leave it to libjxl.
    modular_ma_tree_learning_percent: Option<f32>,
}

// Not `const fn`: cargo-mutants' `Default::default()` body replacement is unviable in a const fn,
// which would leave every builder and getter here outside the mutation gate.
impl FrameSettings {
    /// Sets the spectral AC progression (`PROGRESSIVE_AC`). Returns the updated settings.
    #[must_use]
    pub fn with_progressive_ac(mut self, progressive_ac: Toggle) -> Self {
        self.progressive_ac = progressive_ac;
        self
    }

    /// Sets the quantization AC progression (`QPROGRESSIVE_AC`). Returns the updated settings.
    #[must_use]
    pub fn with_qprogressive_ac(mut self, qprogressive_ac: Toggle) -> Self {
        self.qprogressive_ac = qprogressive_ac;
        self
    }

    /// Sets the lower-resolution DC passes (`PROGRESSIVE_DC`). Returns the updated settings.
    #[must_use]
    pub fn with_progressive_dc(mut self, progressive_dc: ProgressiveDc) -> Self {
        self.progressive_dc = progressive_dc;
        self
    }

    /// Sets progressive (responsive) Modular encoding (`RESPONSIVE`). Returns the updated settings.
    #[must_use]
    pub fn with_responsive(mut self, responsive: Toggle) -> Self {
        self.responsive = responsive;
        self
    }

    /// Sets the decoding-speed tier (`DECODING_SPEED`). Returns the updated settings.
    #[must_use]
    pub fn with_decoding_speed(mut self, decoding_speed: DecodingSpeed) -> Self {
        self.decoding_speed = decoding_speed;
        self
    }

    /// Sets whether the colour of fully transparent (alpha `0`) pixels is preserved
    /// (`KEEP_INVISIBLE`). Returns the updated settings.
    ///
    /// libjxl's own choice, [`Toggle::EncoderDefault`], keeps them in a lossless frame and lets a
    /// lossy one replace them with whatever codes cheapest; `On` keeps them in a lossy frame too
    /// (e.g. for an image whose alpha is later edited), and `Off` lets even a lossless frame
    /// discard them — the decoded image is then bit-exact only where alpha is non-zero. An image
    /// without alpha has no invisible pixels, so the setting changes nothing there.
    #[must_use]
    pub fn with_keep_invisible(mut self, keep_invisible: Toggle) -> Self {
        self.keep_invisible = keep_invisible;
        self
    }

    /// Sets the Brotli effort, `0` (fastest) to `11` (densest) (`BROTLI_EFFORT`). Returns the
    /// updated settings.
    ///
    /// libjxl uses Brotli for the JPEG reconstruction data of
    /// [`JxlEncoder::recompress_jpeg`](crate::JxlEncoder::recompress_jpeg) and for the metadata boxes
    /// it writes there unless [`with_jpeg_compress_boxes`](Self::with_jpeg_compress_boxes) is `Off`.
    /// That is the one path where this setting is forwarded and observable: unset, libjxl derives it
    /// from the [`Effort`](super::Effort). A pixel encode compresses no box, so its bytes do not
    /// depend on it. An effort above `11` is refused with a typed error when encoding.
    #[must_use]
    pub fn with_brotli_effort(mut self, brotli_effort: u8) -> Self {
        self.brotli_effort = Some(brotli_effort);
        self
    }

    /// Sets whether [`JxlEncoder::recompress_jpeg`](crate::JxlEncoder::recompress_jpeg) stores the
    /// JPEG's own EXIF, XMP and JUMBF in Brotli-compressed (`brob`) boxes (`JPEG_COMPRESS_BOXES`,
    /// `cjxl --compress_boxes`). Returns the updated settings.
    ///
    /// libjxl compresses them unless told not to. `Off` writes plain `Exif`, `xml ` and `jumb` boxes,
    /// a little larger, for readers that do not decompress `brob`. The JPEG reconstructs bit for bit
    /// either way. A pixel encode ignores the setting: the boxes of
    /// [`with_exif`](crate::JxlEncoder::with_exif) and [`with_xmp`](crate::JxlEncoder::with_xmp) are
    /// always plain.
    #[must_use]
    pub fn with_jpeg_compress_boxes(mut self, jpeg_compress_boxes: Toggle) -> Self {
        self.jpeg_compress_boxes = jpeg_compress_boxes;
        self
    }

    /// Sets photon-noise synthesis at the given ISO-like strength (`PHOTON_NOISE`, `cjxl
    /// --photon_noise_iso`). Returns the updated settings.
    ///
    /// The encoder signals film-grain noise for the decoder to add, the grainier the higher the ISO
    /// — `100` is subtle, `3200` heavy; `0` adds none, as unset does. Decoders add the noise to a
    /// lossless frame too, which would break its bit-exactness, so a non-zero ISO on a
    /// [lossless](crate::JxlEncoder::lossless) encoder is refused with a typed error when encoding.
    /// Forwarded to libjxl's float setting as an `f32`, exact for every ISO up to `2^24`.
    #[must_use]
    pub fn with_photon_noise_iso(mut self, iso: u32) -> Self {
        self.photon_noise_iso = Some(iso);
        self
    }

    /// Sets the order groups are stored in (`GROUP_ORDER`, `cjxl --group_order`). Returns the
    /// updated settings.
    ///
    /// A frame that fits in one group has no order to choose, so the setting changes nothing there.
    #[must_use]
    pub fn with_group_order(mut self, group_order: GroupOrder) -> Self {
        self.group_order = group_order;
        self
    }

    /// Sets the pixel column a [`GroupOrder::CenterFirst`] order starts from
    /// (`GROUP_ORDER_CENTER_X`), in place of the middle of the image. Returns the updated settings.
    ///
    /// The other group orders do not read it. libjxl counts the column in the frame it codes, which
    /// is the downsampled one when [resampling](Self::with_resampling) is on, as it is by default at
    /// a [`Distance`](super::Distance) of `10` or more unless the image has lossless alpha. A column
    /// outside that frame is refused with a typed error when encoding.
    ///
    /// A column inside it can still fail, with libjxl's own error rather than that refusal.
    /// [`with_patches`](Self::with_patches) and [`with_dots`](Self::with_dots) collect what they find
    /// in a smaller frame coded ahead of the image, whose size depends on the image's content. libjxl
    /// applies the same centre to that frame, and fails where the frame spans several groups and does
    /// not reach the centre. libjxl may look for patches unless told not to, so set both to
    /// [`Toggle::Off`] for an encode that must not fail.
    ///
    /// The frames [`with_progressive_dc`](Self::with_progressive_dc) adds never fail this way: libjxl
    /// scales the centre down with them.
    #[must_use]
    pub fn with_group_order_center_x(mut self, x: u32) -> Self {
        self.group_order_center_x = Some(x);
        self
    }

    /// Sets the pixel row a [`GroupOrder::CenterFirst`] order starts from (`GROUP_ORDER_CENTER_Y`),
    /// as [`with_group_order_center_x`](Self::with_group_order_center_x) sets the column, with the
    /// same refusal and the same ways to fail in libjxl. Returns the updated settings.
    #[must_use]
    pub fn with_group_order_center_y(mut self, y: u32) -> Self {
        self.group_order_center_y = Some(y);
        self
    }

    /// Sets how far the image is downsampled before compression (`RESAMPLING`, `cjxl
    /// --resampling`). Returns the updated settings.
    ///
    /// An alpha channel is downsampled with the colour. Downsampling discards samples, so two
    /// combinations are refused with a typed error when encoding: a factor above 1 on a
    /// [lossless](crate::JxlEncoder::lossless) encoder, and one on an image whose alpha is coded at
    /// [`AlphaDistance::LOSSLESS`](super::AlphaDistance::LOSSLESS).
    ///
    /// [`Resampling::EncoderDefault`] never costs lossless alpha its exactness: at a
    /// [`Distance`](super::Distance) of `10` or more, where libjxl would downsample by 2 unasked, the
    /// built-in encoder sends [`Resampling::Off`] for an image with such an alpha channel.
    #[must_use]
    pub fn with_resampling(mut self, resampling: Resampling) -> Self {
        self.resampling = resampling;
        self
    }

    /// Sets adaptive noise generation (`NOISE`): libjxl estimates the image's own noise and has the
    /// decoder synthesize it. Returns the updated settings.
    ///
    /// libjxl recommends [`with_photon_noise_iso`](Self::with_photon_noise_iso) over this one. It
    /// applies to VarDCT frames only, so a lossless frame stays bit-exact with it on.
    #[must_use]
    pub fn with_adaptive_noise(mut self, adaptive_noise: Toggle) -> Self {
        self.adaptive_noise = adaptive_noise;
        self
    }

    /// Sets dots generation (`DOTS`): small bright or dark spots coded apart from the image.
    /// Returns the updated settings.
    ///
    /// libjxl looks for dots only in an image it found no [patches](Self::with_patches) in, and not
    /// at all in a VarDCT frame whose patches are `Off`.
    #[must_use]
    pub fn with_dots(mut self, dots: Toggle) -> Self {
        self.dots = dots;
        self
    }

    /// Sets patches generation (`PATCHES`): repeated shapes such as glyphs coded once and reused.
    /// Returns the updated settings.
    #[must_use]
    pub fn with_patches(mut self, patches: Toggle) -> Self {
        self.patches = patches;
        self
    }

    /// Sets the strength of the decoder's edge-preserving filter (`EPF`, `cjxl --epf`). Returns the
    /// updated settings.
    ///
    /// The filter changes decoded samples, so any level above [`EdgePreservingFilter::Off`] on a
    /// [lossless](crate::JxlEncoder::lossless) encoder is refused with a typed error when encoding.
    #[must_use]
    pub fn with_edge_preserving_filter(mut self, filter: EdgePreservingFilter) -> Self {
        self.edge_preserving_filter = filter;
        self
    }

    /// Sets the gaborish filter (`GABORISH`, `cjxl --gaborish`), a mild decoder-side blur the
    /// encoder sharpens against. Returns the updated settings.
    ///
    /// The blur changes decoded samples, so `On` for a [lossless](crate::JxlEncoder::lossless)
    /// encoder is refused with a typed error when encoding.
    #[must_use]
    pub fn with_gaborish(mut self, gaborish: Toggle) -> Self {
        self.gaborish = gaborish;
        self
    }

    /// Sets the reversible colour transform applied to the whole Modular frame, as a JPEG XL RCT
    /// index `0..=41`: `0` is none and `6` is YCoCg (`MODULAR_COLOR_SPACE`, `cjxl
    /// --modular_colorspace`). Returns the updated settings.
    ///
    /// Unset, libjxl tries several per group. It applies to lossless colour: a lossy frame is coded
    /// in XYB, and a grayscale or palette-coded one has too few channels to transform. An index
    /// above `41` is refused with a typed error when encoding.
    #[must_use]
    pub fn with_modular_color_space(mut self, rct: u8) -> Self {
        self.modular_color_space = Some(rct);
        self
    }

    /// Sets the group size of a Modular frame (`MODULAR_GROUP_SIZE`, `cjxl --modular_group_size`).
    /// Returns the updated settings.
    #[must_use]
    pub fn with_modular_group_size(mut self, group_size: ModularGroupSize) -> Self {
        self.modular_group_size = group_size;
        self
    }

    /// Sets the predictor of Modular coding (`MODULAR_PREDICTOR`, `cjxl --modular_predictor`).
    /// Returns the updated settings.
    #[must_use]
    pub fn with_modular_predictor(mut self, predictor: ModularPredictor) -> Self {
        self.modular_predictor = predictor;
        self
    }

    /// Sets how many previous channels Modular coding may use as context, `0..=11`
    /// (`MODULAR_NB_PREV_CHANNELS`, `cjxl --modular_nb_prev_channels`). Returns the updated
    /// settings.
    ///
    /// More is slower to encode and decode, and more than the image's channel count less one adds
    /// nothing. A count above `11` is refused with a typed error when encoding.
    #[must_use]
    pub fn with_modular_nb_prev_channels(mut self, channels: u8) -> Self {
        self.modular_nb_prev_channels = Some(channels);
        self
    }

    /// Sets the share of pixels Modular coding learns its MA (context) trees from, as a percentage
    /// `0.0..=100.0` (`MODULAR_MA_TREE_LEARNING_PERCENT`, `cjxl --iterations`). Returns the updated
    /// settings.
    ///
    /// A higher share is denser and slower, and uses more encoder memory. `0.0` learns no tree, for
    /// the fastest decode. Two values are refused with a typed error when encoding: one outside the
    /// range or not a number, and `0.0` on a [lossy](crate::JxlEncoder::lossy) encoder, because
    /// libjxl cannot code lossy Modular data without a tree and a lossy frame may hold some whatever
    /// its [`ModularMode`](super::ModularMode).
    #[must_use]
    pub fn with_modular_ma_tree_learning_percent(mut self, percent: f32) -> Self {
        self.modular_ma_tree_learning_percent = Some(percent);
        self
    }

    /// Refuses a set value libjxl's setter would reject whatever the image and mode, so neither the
    /// built-in encoder nor a pushed backend ever sees it. A percentage that is not a number is
    /// refused too, though libjxl's setter lets it through.
    ///
    /// # Errors
    ///
    /// Returns an [`ErrorKind::InvalidInput`](gamut_core::ErrorKind::InvalidInput) error for a
    /// Brotli effort or previous-channel count above `11`, a colour transform above `41`, or an
    /// MA-tree learning percentage outside `0..=100`.
    pub(crate) fn validate(&self) -> Result<()> {
        if self.brotli_effort.is_some_and(|effort| effort > 11) {
            return Err(invalid("JXL: Brotli effort must be in 0..=11"));
        }
        if self.modular_color_space.is_some_and(|rct| rct > 41) {
            return Err(invalid("JXL: modular color space must be in 0..=41"));
        }
        if self.modular_nb_prev_channels.is_some_and(|n| n > 11) {
            return Err(invalid(
                "JXL: modular previous-channel count must be in 0..=11",
            ));
        }
        if self
            .modular_ma_tree_learning_percent
            .is_some_and(|percent| !(0.0..=100.0).contains(&percent))
        {
            return Err(invalid(
                "JXL: modular MA-tree learning percentage must be in 0..=100",
            ));
        }
        Ok(())
    }

    /// The resampling to encode with: the caller's, except that an unset one becomes
    /// [`Resampling::Off`] where libjxl would otherwise downsample an alpha channel that has to stay
    /// exact (`lossless_alpha`). Everywhere else an unset one stays unset, and so unsent.
    pub(crate) fn resampling_for(
        &self,
        distance: Option<Distance>,
        lossless_alpha: bool,
    ) -> Resampling {
        let unset = self.resampling == Resampling::EncoderDefault;
        if unset && lossless_alpha && self.resampling.factor_at(distance) > 1 {
            Resampling::Off
        } else {
            self.resampling
        }
    }

    /// Refuses a set value the image or the encoder's mode rules out: one libjxl would fail to
    /// encode, or one whose decode would not keep the lossless promise made for the colour (no
    /// `distance`) or for the alpha channel alone (`lossless_alpha`).
    ///
    /// Photon noise on a lossless encoder is refused by the encoder itself. A group-order centre is
    /// held to the main frame only: the size of libjxl's patch frame depends on the image's content,
    /// so [`with_group_order_center_x`](Self::with_group_order_center_x) documents what is left.
    ///
    /// # Errors
    ///
    /// Returns an [`ErrorKind::InvalidInput`](gamut_core::ErrorKind::InvalidInput) error for
    /// downsampling, an edge-preserving filter or gaborish in a lossless frame, downsampling under
    /// lossless alpha, an MA-tree learning percentage of `0` in a lossy frame, or a group-order
    /// centre outside the coded frame.
    pub(crate) fn validate_for(
        &self,
        distance: Option<Distance>,
        lossless_alpha: bool,
        dimensions: Dimensions,
    ) -> Result<()> {
        let lossless = distance.is_none();
        let factor = self
            .resampling_for(distance, lossless_alpha)
            .factor_at(distance);
        if factor > 1 && lossless {
            return Err(invalid("JXL: lossless encoding cannot downsample"));
        }
        if factor > 1 && lossless_alpha {
            return Err(invalid("JXL: lossless alpha cannot be downsampled"));
        }
        if lossless {
            if self
                .edge_preserving_filter
                .option_value()
                .is_some_and(|level| level > 0)
            {
                return Err(invalid(
                    "JXL: lossless encoding cannot use the edge-preserving filter",
                ));
            }
            if self.gaborish == Toggle::On {
                return Err(invalid("JXL: lossless encoding cannot use gaborish"));
            }
        } else if self.modular_ma_tree_learning_percent == Some(0.0) {
            return Err(invalid(
                "JXL: lossy encoding needs an MA-tree learning percentage above 0",
            ));
        }
        for (center, size) in [
            (self.group_order_center_x, dimensions.width()),
            (self.group_order_center_y, dimensions.height()),
        ] {
            if center.is_some_and(|center| center >= size.div_ceil(factor)) {
                return Err(invalid(
                    "JXL: group order center must lie inside the coded frame",
                ));
            }
        }
        Ok(())
    }

    /// The spectral AC progression setting.
    #[must_use]
    pub fn progressive_ac(&self) -> Toggle {
        self.progressive_ac
    }

    /// The quantization AC progression setting.
    #[must_use]
    pub fn qprogressive_ac(&self) -> Toggle {
        self.qprogressive_ac
    }

    /// The lower-resolution DC pass setting.
    #[must_use]
    pub fn progressive_dc(&self) -> ProgressiveDc {
        self.progressive_dc
    }

    /// The responsive (progressive Modular) setting.
    #[must_use]
    pub fn responsive(&self) -> Toggle {
        self.responsive
    }

    /// The decoding-speed tier setting.
    #[must_use]
    pub fn decoding_speed(&self) -> DecodingSpeed {
        self.decoding_speed
    }

    /// The invisible-pixel preservation setting.
    #[must_use]
    pub fn keep_invisible(&self) -> Toggle {
        self.keep_invisible
    }

    /// The Brotli effort, or `None` when left to libjxl.
    #[must_use]
    pub fn brotli_effort(&self) -> Option<u8> {
        self.brotli_effort
    }

    /// Whether a recompressed JPEG's metadata boxes are Brotli-compressed.
    #[must_use]
    pub fn jpeg_compress_boxes(&self) -> Toggle {
        self.jpeg_compress_boxes
    }

    /// The photon-noise ISO, or `None` when left to libjxl.
    #[must_use]
    pub fn photon_noise_iso(&self) -> Option<u32> {
        self.photon_noise_iso
    }

    /// The group order setting.
    #[must_use]
    pub fn group_order(&self) -> GroupOrder {
        self.group_order
    }

    /// The centre column of a centre-first group order, or `None` for the middle of the image.
    #[must_use]
    pub fn group_order_center_x(&self) -> Option<u32> {
        self.group_order_center_x
    }

    /// The centre row of a centre-first group order, or `None` for the middle of the image.
    #[must_use]
    pub fn group_order_center_y(&self) -> Option<u32> {
        self.group_order_center_y
    }

    /// The downsampling setting.
    #[must_use]
    pub fn resampling(&self) -> Resampling {
        self.resampling
    }

    /// The adaptive noise setting.
    #[must_use]
    pub fn adaptive_noise(&self) -> Toggle {
        self.adaptive_noise
    }

    /// The dots setting.
    #[must_use]
    pub fn dots(&self) -> Toggle {
        self.dots
    }

    /// The patches setting.
    #[must_use]
    pub fn patches(&self) -> Toggle {
        self.patches
    }

    /// The edge-preserving filter setting.
    #[must_use]
    pub fn edge_preserving_filter(&self) -> EdgePreservingFilter {
        self.edge_preserving_filter
    }

    /// The gaborish setting.
    #[must_use]
    pub fn gaborish(&self) -> Toggle {
        self.gaborish
    }

    /// The Modular reversible colour transform index, or `None` when left to libjxl.
    #[must_use]
    pub fn modular_color_space(&self) -> Option<u8> {
        self.modular_color_space
    }

    /// The Modular group size setting.
    #[must_use]
    pub fn modular_group_size(&self) -> ModularGroupSize {
        self.modular_group_size
    }

    /// The Modular predictor setting.
    #[must_use]
    pub fn modular_predictor(&self) -> ModularPredictor {
        self.modular_predictor
    }

    /// The previous-channel count of Modular coding, or `None` when left to libjxl.
    #[must_use]
    pub fn modular_nb_prev_channels(&self) -> Option<u8> {
        self.modular_nb_prev_channels
    }

    /// The MA-tree learning percentage, or `None` when left to libjxl.
    #[must_use]
    pub fn modular_ma_tree_learning_percent(&self) -> Option<f32> {
        self.modular_ma_tree_learning_percent
    }
}

/// The typed refusal of a setting that cannot be encoded as asked.
fn invalid(message: &'static str) -> Error {
    Error::invalid_input(env!("CARGO_PKG_NAME"), message)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_settings_default_leaves_every_setting_to_libjxl() {
        let fs = FrameSettings::default();
        assert_eq!(fs.progressive_ac(), Toggle::EncoderDefault);
        assert_eq!(fs.qprogressive_ac(), Toggle::EncoderDefault);
        assert_eq!(fs.progressive_dc(), ProgressiveDc::EncoderDefault);
        assert_eq!(fs.responsive(), Toggle::EncoderDefault);
        assert_eq!(fs.decoding_speed(), DecodingSpeed::EncoderDefault);
        assert_eq!(fs.keep_invisible(), Toggle::EncoderDefault);
        assert_eq!(fs.brotli_effort(), None);
        assert_eq!(fs.jpeg_compress_boxes(), Toggle::EncoderDefault);
        assert_eq!(fs.photon_noise_iso(), None);
        assert_eq!(fs.group_order(), GroupOrder::EncoderDefault);
        assert_eq!(fs.group_order_center_x(), None);
        assert_eq!(fs.group_order_center_y(), None);
        assert_eq!(fs.resampling(), Resampling::EncoderDefault);
        assert_eq!(fs.adaptive_noise(), Toggle::EncoderDefault);
        assert_eq!(fs.dots(), Toggle::EncoderDefault);
        assert_eq!(fs.patches(), Toggle::EncoderDefault);
        assert_eq!(
            fs.edge_preserving_filter(),
            EdgePreservingFilter::EncoderDefault
        );
        assert_eq!(fs.gaborish(), Toggle::EncoderDefault);
        assert_eq!(fs.modular_color_space(), None);
        assert_eq!(fs.modular_group_size(), ModularGroupSize::EncoderDefault);
        assert_eq!(fs.modular_predictor(), ModularPredictor::EncoderDefault);
        assert_eq!(fs.modular_nb_prev_channels(), None);
        assert_eq!(fs.modular_ma_tree_learning_percent(), None);
    }

    #[test]
    fn frame_settings_builders_each_touch_only_their_own_field() {
        let base = FrameSettings::default();
        let fs = base.with_progressive_ac(Toggle::On);
        assert_eq!(fs.progressive_ac(), Toggle::On);
        assert_eq!(fs.with_progressive_ac(Toggle::EncoderDefault), base);

        let fs = base.with_qprogressive_ac(Toggle::Off);
        assert_eq!(fs.qprogressive_ac(), Toggle::Off);
        assert_eq!(fs.with_qprogressive_ac(Toggle::EncoderDefault), base);

        let fs = base.with_progressive_dc(ProgressiveDc::TwoLevels);
        assert_eq!(fs.progressive_dc(), ProgressiveDc::TwoLevels);
        assert_eq!(fs.with_progressive_dc(ProgressiveDc::EncoderDefault), base);

        let fs = base.with_responsive(Toggle::On);
        assert_eq!(fs.responsive(), Toggle::On);
        assert_eq!(fs.with_responsive(Toggle::EncoderDefault), base);

        let fs = base.with_decoding_speed(DecodingSpeed::Tier3);
        assert_eq!(fs.decoding_speed(), DecodingSpeed::Tier3);
        assert_eq!(fs.with_decoding_speed(DecodingSpeed::EncoderDefault), base);

        let fs = base.with_keep_invisible(Toggle::On);
        assert_eq!(fs.keep_invisible(), Toggle::On);
        assert_eq!(fs.with_keep_invisible(Toggle::EncoderDefault), base);

        // The numeric settings have no "unset" value to write back, so each is compared with
        // the default on every other field instead.
        let fs = base.with_brotli_effort(9);
        assert_eq!(fs.brotli_effort(), Some(9));
        assert_eq!(fs.photon_noise_iso(), None);
        assert_eq!(fs.keep_invisible(), Toggle::EncoderDefault);
        assert_ne!(fs, base);

        let fs = base.with_photon_noise_iso(3200);
        assert_eq!(fs.photon_noise_iso(), Some(3200));
        assert_eq!(fs.brotli_effort(), None);
        assert_eq!(fs.decoding_speed(), DecodingSpeed::EncoderDefault);
        assert_ne!(fs, base);
    }

    /// Each builder below against its field written directly, so a builder that writes another
    /// field, or none, compares unequal.
    #[test]
    fn tuning_builders_each_write_only_their_own_field() {
        let base = FrameSettings::default();
        macro_rules! assert_builds {
            ($($builder:ident($value:expr) => $field:ident = $stored:expr;)*) => {$(
                let fs = base.$builder($value);
                assert_eq!(fs, FrameSettings { $field: $stored, ..base });
                assert_eq!(fs.$field(), $stored);
            )*};
        }
        assert_builds! {
            with_jpeg_compress_boxes(Toggle::Off) => jpeg_compress_boxes = Toggle::Off;
            with_group_order(GroupOrder::CenterFirst) => group_order = GroupOrder::CenterFirst;
            with_group_order_center_x(7) => group_order_center_x = Some(7);
            with_group_order_center_y(7) => group_order_center_y = Some(7);
            with_resampling(Resampling::By4) => resampling = Resampling::By4;
            with_adaptive_noise(Toggle::On) => adaptive_noise = Toggle::On;
            with_dots(Toggle::On) => dots = Toggle::On;
            with_patches(Toggle::On) => patches = Toggle::On;
            with_edge_preserving_filter(EdgePreservingFilter::Level2)
                => edge_preserving_filter = EdgePreservingFilter::Level2;
            with_gaborish(Toggle::On) => gaborish = Toggle::On;
            with_modular_color_space(6) => modular_color_space = Some(6);
            with_modular_group_size(ModularGroupSize::Size512)
                => modular_group_size = ModularGroupSize::Size512;
            with_modular_predictor(ModularPredictor::Select)
                => modular_predictor = ModularPredictor::Select;
            with_modular_nb_prev_channels(3) => modular_nb_prev_channels = Some(3);
            with_modular_ma_tree_learning_percent(12.5)
                => modular_ma_tree_learning_percent = Some(12.5);
        }
    }

    #[test]
    fn validate_refuses_exactly_the_numbers_libjxl_s_setters_do() {
        let base = FrameSettings::default();
        assert!(base.validate().is_ok());
        for (settings, accepted) in [
            (base.with_brotli_effort(0), true),
            (base.with_brotli_effort(11), true),
            (base.with_brotli_effort(12), false),
            (base.with_brotli_effort(u8::MAX), false),
            (base.with_photon_noise_iso(u32::MAX), true),
            (base.with_modular_color_space(0), true),
            (base.with_modular_color_space(41), true),
            (base.with_modular_color_space(42), false),
            (base.with_modular_nb_prev_channels(0), true),
            (base.with_modular_nb_prev_channels(11), true),
            (base.with_modular_nb_prev_channels(12), false),
            (base.with_modular_ma_tree_learning_percent(0.0), true),
            (base.with_modular_ma_tree_learning_percent(100.0), true),
            (base.with_modular_ma_tree_learning_percent(100.5), false),
            (base.with_modular_ma_tree_learning_percent(-1.0), false),
            (base.with_modular_ma_tree_learning_percent(f32::NAN), false),
        ] {
            assert_eq!(settings.validate().is_ok(), accepted, "{settings:?}");
        }
    }

    /// [`refusal_at`], lossless or at distance 1.
    fn refusal(
        settings: FrameSettings,
        lossless: bool,
        lossless_alpha: bool,
    ) -> Option<&'static str> {
        refusal_at(settings, (!lossless).then_some(1.0), lossless_alpha)
    }

    /// `validate_for` on a 300×280 image: why the settings are refused, or `None` if they pass.
    fn refusal_at(
        settings: FrameSettings,
        distance: Option<f32>,
        lossless_alpha: bool,
    ) -> Option<&'static str> {
        let distance = distance.map(|d| Distance::new(d).unwrap());
        let error = settings
            .validate_for(distance, lossless_alpha, Dimensions::new(300, 280).unwrap())
            .err()?;
        assert_eq!(error.kind(), gamut_core::ErrorKind::InvalidInput);
        error.static_message()
    }

    #[test]
    fn validate_for_refuses_downsampling_only_where_something_is_lossless() {
        let alpha = Some("JXL: lossless alpha cannot be downsampled");
        let base = FrameSettings::default();
        for factor in [Resampling::By2, Resampling::By4, Resampling::By8] {
            let fs = base.with_resampling(factor);
            assert_eq!(
                refusal(fs, true, false),
                Some("JXL: lossless encoding cannot downsample")
            );
            assert_eq!(refusal(fs, false, true), alpha);
            assert_eq!(refusal(fs, false, false), None);
            assert_eq!(refusal_at(fs, Some(10.0), true), alpha);
        }
        for factor in [Resampling::EncoderDefault, Resampling::Off] {
            let fs = base.with_resampling(factor);
            assert_eq!(refusal(fs, true, true), None);
            assert_eq!(refusal_at(fs, Some(10.0), true), None);
        }
    }

    #[test]
    fn resampling_for_replaces_only_an_unset_value_that_would_downsample_lossless_alpha() {
        let base = FrameSettings::default();
        let resampling = |fs: FrameSettings, distance: Option<f32>, lossless_alpha| {
            let distance = distance.map(|d| Distance::new(d).unwrap());
            fs.resampling_for(distance, lossless_alpha)
        };
        for (distance, lossless_alpha, expected) in [
            (Some(10.0), true, Resampling::Off),
            (Some(25.0), true, Resampling::Off),
            (Some(9.99), true, Resampling::EncoderDefault),
            (None, true, Resampling::EncoderDefault),
            (Some(10.0), false, Resampling::EncoderDefault),
        ] {
            assert_eq!(resampling(base, distance, lossless_alpha), expected);
        }
        // A factor the caller chose is kept, for `validate_for` to refuse.
        let halved = base.with_resampling(Resampling::By2);
        assert_eq!(resampling(halved, Some(10.0), true), Resampling::By2);
    }

    #[test]
    fn validate_for_refuses_the_decoder_side_filters_only_on_a_lossless_frame() {
        let base = FrameSettings::default();
        for level in [
            EdgePreservingFilter::Level1,
            EdgePreservingFilter::Level2,
            EdgePreservingFilter::Level3,
        ] {
            let fs = base.with_edge_preserving_filter(level);
            assert_eq!(
                refusal(fs, true, false),
                Some("JXL: lossless encoding cannot use the edge-preserving filter")
            );
            assert_eq!(refusal(fs, false, true), None);
        }
        let blurred = base.with_gaborish(Toggle::On);
        assert_eq!(
            refusal(blurred, true, false),
            Some("JXL: lossless encoding cannot use gaborish")
        );
        assert_eq!(refusal(blurred, false, true), None);
        let off = base
            .with_edge_preserving_filter(EdgePreservingFilter::Off)
            .with_gaborish(Toggle::Off);
        assert_eq!(refusal(off, true, false), None);
    }

    #[test]
    fn validate_for_refuses_a_zero_learning_percentage_only_on_a_lossy_frame() {
        let zero = FrameSettings::default().with_modular_ma_tree_learning_percent(0.0);
        assert_eq!(
            refusal(zero, false, false),
            Some("JXL: lossy encoding needs an MA-tree learning percentage above 0")
        );
        assert_eq!(refusal(zero, true, false), None);
        let some = FrameSettings::default().with_modular_ma_tree_learning_percent(1.0);
        assert_eq!(refusal(some, false, false), None);
    }

    #[test]
    fn validate_for_refuses_a_group_order_centre_outside_the_coded_frame() {
        let outside = Some("JXL: group order center must lie inside the coded frame");
        let base = FrameSettings::default();
        let halved = base.with_resampling(Resampling::By2);
        // The 300×280 image codes as 150×140 when halved, which libjxl does unasked at distance 10.
        for (fs, distance, width, height) in [
            (base, 1.0, 300, 280),
            (halved, 1.0, 150, 140),
            (base, 10.0, 150, 140),
        ] {
            let refusal = |fs| refusal_at(fs, Some(distance), false);
            let corner = fs
                .with_group_order_center_x(width - 1)
                .with_group_order_center_y(height - 1);
            assert_eq!(refusal(corner), None);
            assert_eq!(refusal(fs.with_group_order_center_x(width)), outside);
            assert_eq!(refusal(fs.with_group_order_center_y(height)), outside);
        }
        // Lossless alpha keeps the frame at full size there.
        let refusal = |x| refusal_at(base.with_group_order_center_x(x), Some(10.0), true);
        assert_eq!(refusal(299), None);
        assert_eq!(refusal(300), outside);
    }
}
