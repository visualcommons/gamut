//! Serialises an [`IsoBmffImage`] into a single-still-image ISOBMFF file.
//!
//! The layout is `ftyp` + `meta` + `mdat`, with the model's [`TopLevelBox`]es interleaved at their
//! [`TopLevelPosition`]: [`AfterFtyp`](TopLevelPosition::AfterFtyp) boxes between `ftyp` and `meta`
//! (so before the first `mdat`, where C2PA 2.4 §A.5.3 wants a `ContentProvenanceBox`), and
//! [`Trailing`](TopLevelPosition::Trailing) boxes after `mdat`. The one keystone is the back-patch: each item's `iloc`
//! `extent_offset` can only be filled once the `mdat` payload positions are known, so the writer
//! reserves those 4-byte slots while emitting `meta` and patches them after `mdat` is placed (the
//! analogue of `gamut-ifd`'s two-pass offset layout). Box byte layouts follow ISO/IEC 14496-12
//! (ISOBMFF) and ISO/IEC 23008-12 (HEIF); see `references/isobmff`.
//!
//! The writer *normalises*: it always emits the smallest still-image box versions (`pitm` v0,
//! `iloc` v0 single-extent into `mdat`, `infe` v2, `iref` v0), which is why [`write`] validates up
//! front that the model fits them — see [`validate`].

use std::collections::HashMap;
use std::sync::Arc;

use gamut_core::{Error, Result};

use crate::boxes::BoxBuilder;
use crate::model::{
    ColourInformation, EntityGroup, IsoBmffImage, Item, PropertyKind, TopLevelBox, TopLevelPosition,
};

impl IsoBmffImage {
    /// Serialises this image into a complete ISOBMFF file (`ftyp` + `meta` + `mdat`, with the
    /// model's [`TopLevelBox`]es placed after `ftyp` or after `mdat` per their
    /// [`TopLevelPosition`]).
    ///
    /// [`IsoBmffImage::parse`]`(&image.to_bytes()?)` reproduces `image` for any value this
    /// method accepts. Items sharing one [`payload`](Item::payload) allocation share one copy of
    /// its bytes in the file; equal payloads in separate allocations are written separately.
    ///
    /// # Errors
    ///
    /// Returns an [`ErrorKind::InvalidInput`](gamut_core::ErrorKind::InvalidInput) error for a
    /// model that cannot round-trip: a `primary_item_id` naming no item, duplicate item ids, an
    /// interior NUL in a name/content-type/encoding/URI-type/aux-type string, an empty `content_encoding`,
    /// a `content_type` on a non-`mime` item (or a `mime` item without one), a `uri_type` on a
    /// non-`uri ` item (or a `uri ` item without one), an out-of-range
    /// `Rotation`/`Mirror` value, a top-level box whose type the writer emits from the model
    /// itself (`ftyp`/`meta`/`mdat`) or whose `user_type` does not pair with a `uuid` type, or a
    /// `top_level_boxes` list that interleaves positions (an `AfterFtyp` box after a `Trailing`
    /// one — the file cannot record that order, so `parse` could not reproduce it; use
    /// [`IsoBmffImage::push_top_level_box`] to append). Returns an
    /// [`ErrorKind::Unsupported`](gamut_core::ErrorKind::Unsupported) error for a model that does
    /// not fit the still-image box versions this crate writes: item ids above `u16::MAX`,
    /// more than 255 properties or 65 535 reference targets per item, more than 32 767
    /// distinct properties, more than 65 535 items, a `moov`/`trak` top-level box (an image
    /// sequence: its chunk offsets address the source file's `mdat`, which this method lays out
    /// afresh, so a verbatim copy would point at the wrong bytes — [`IsoBmffImage::parse`] skips
    /// one for the same reason), or a payload/box/file at 4 GiB or beyond.
    #[must_use = "the serialised file is returned, not written anywhere"]
    pub fn to_bytes(&self) -> Result<Vec<u8>> {
        write(self)
    }
}

/// The body of [`IsoBmffImage::to_bytes`].
fn write(image: &IsoBmffImage) -> Result<Vec<u8>> {
    validate(image)?;
    let mut bb = BoxBuilder::new();
    write_ftyp(&mut bb, image);
    write_top_level(&mut bb, &image.top_level_boxes, TopLevelPosition::AfterFtyp);
    let extent_slots = write_meta(&mut bb, image)?;

    let mdat_start = bb.begin_box(b"mdat");
    let mut payload_positions = Vec::with_capacity(image.items.len());
    // Items holding one allocation get one extent, so a file that shares a payload between many
    // items (#1431) is not multiplied by being written back. Identity, not content, decides: hashing
    // a shared payload once per item would cost the multiplication this avoids.
    let mut written = HashMap::new();
    for item in &image.items {
        // `None` marks an empty payload, whose zero-length extent goes at the end of the file.
        payload_positions.push((!item.payload.is_empty()).then(|| {
            *written
                .entry(Arc::as_ptr(&item.payload))
                .or_insert_with(|| {
                    let position = bb.len();
                    bb.bytes(&item.payload);
                    position
                })
        }));
    }
    bb.end_box(mdat_start);
    write_top_level(&mut bb, &image.top_level_boxes, TopLevelPosition::Trailing);

    // ISO/IEC 14496-12 §8.11.3.3 reads an `extent_length` of 0 as running to the end of the file,
    // so an empty payload's extent starts there and resolves to nothing (see `write_iloc`).
    let file_end = bb.len();
    for (slot, pos) in extent_slots.into_iter().zip(payload_positions) {
        let pos = u32::try_from(pos.unwrap_or(file_end)).map_err(|_| {
            Error::unsupported(env!("CARGO_PKG_NAME"), "ISOBMFF: file at or beyond 4 GiB")
        })?;
        bb.patch_u32(slot, pos);
    }
    Ok(bb.into_vec())
}

/// Rejects models that cannot round-trip or that do not fit the normalised still-image box
/// versions [`write`] emits (see the [`IsoBmffImage::to_bytes`] error docs for the full list).
fn validate(image: &IsoBmffImage) -> Result<()> {
    if !image.items.iter().any(|i| i.id == image.primary_item_id) {
        return Err(Error::invalid_input(
            env!("CARGO_PKG_NAME"),
            "ISOBMFF: primary_item_id names no item",
        ));
    }
    if u16::try_from(image.items.len()).is_err() {
        return Err(Error::unsupported(
            env!("CARGO_PKG_NAME"),
            "ISOBMFF: more than 65535 items",
        ));
    }
    for (n, item) in image.items.iter().enumerate() {
        if image.items[..n].iter().any(|prev| prev.id == item.id) {
            return Err(Error::invalid_input(
                env!("CARGO_PKG_NAME"),
                "ISOBMFF: duplicate item id",
            ));
        }
        validate_item(item)?;
    }
    // The file holds every AfterFtyp box before every Trailing one, so a model whose list
    // interleaves the two would come back re-grouped from `read`: refuse it rather than silently
    // reorder.
    let mut seen_trailing = false;
    for top in &image.top_level_boxes {
        validate_top_level(top)?;
        match top.position {
            TopLevelPosition::Trailing => seen_trailing = true,
            TopLevelPosition::AfterFtyp if seen_trailing => {
                return Err(Error::invalid_input(
                    env!("CARGO_PKG_NAME"),
                    "ISOBMFF: top_level_boxes interleave positions (an AfterFtyp box follows a \
                     Trailing one); order them AfterFtyp then Trailing, or append with \
                     IsoBmffImage::push_top_level_box",
                ));
            }
            TopLevelPosition::AfterFtyp => {}
        }
    }
    Ok(())
}

/// The largest header a top-level box carries: the 8-byte size/type plus a `uuid` box's 16-byte
/// user type. The 4 GiB bound below applies it to every box type, so a non-`uuid` box is refused
/// 16 bytes early — a deliberate simplification at an edge no still image approaches.
/// [`crate::content_provenance_reserved`] refuses by the same bound before it allocates.
pub(crate) const TOP_LEVEL_HEADER_MAX: usize = 24;

/// A top-level box must be one the model does not already emit, must pair its `user_type` with the
/// `uuid` type exactly as [`crate::RawBox`] does, and its complete box (header included) must fit
/// the 32-bit size field.
fn validate_top_level(top: &TopLevelBox) -> Result<()> {
    match &top.ty {
        b"ftyp" | b"meta" | b"mdat" => {
            return Err(Error::invalid_input(
                env!("CARGO_PKG_NAME"),
                "ISOBMFF: top-level box type is owned by the model (ftyp/meta/mdat)",
            ));
        }
        b"moov" | b"trak" => {
            return Err(Error::unsupported(
                env!("CARGO_PKG_NAME"),
                "ISOBMFF: image sequences (tracks) not supported: a moov/trak's chunk offsets \
                 address the source file's mdat, which write lays out afresh",
            ));
        }
        _ => {}
    }
    if top.user_type.is_some() != (top.ty == *b"uuid") {
        return Err(Error::invalid_input(
            env!("CARGO_PKG_NAME"),
            "ISOBMFF: user_type is required for uuid boxes and forbidden otherwise",
        ));
    }
    if u32::try_from(top.payload.len().saturating_add(TOP_LEVEL_HEADER_MAX)).is_err() {
        return Err(Error::unsupported(
            env!("CARGO_PKG_NAME"),
            "ISOBMFF: top-level box at or beyond 4 GiB",
        ));
    }
    Ok(())
}

fn validate_item(item: &Item) -> Result<()> {
    if u16::try_from(item.id).is_err() {
        return Err(Error::unsupported(
            env!("CARGO_PKG_NAME"),
            "ISOBMFF: item id above u16::MAX (still-image writer emits 16-bit boxes)",
        ));
    }
    if (item.item_type == *b"mime") != item.content_type.is_some() {
        return Err(Error::invalid_input(
            env!("CARGO_PKG_NAME"),
            "ISOBMFF: content_type is required for mime items and forbidden otherwise",
        ));
    }
    if item.content_encoding.is_some() && item.content_type.is_none() {
        return Err(Error::invalid_input(
            env!("CARGO_PKG_NAME"),
            "ISOBMFF: content_encoding requires a content_type",
        ));
    }
    if item.content_encoding.as_deref() == Some("") {
        return Err(Error::invalid_input(
            env!("CARGO_PKG_NAME"),
            "ISOBMFF: empty content_encoding does not round-trip (use None)",
        ));
    }
    if (item.item_type == *b"uri ") != item.uri_type.is_some() {
        return Err(Error::invalid_input(
            env!("CARGO_PKG_NAME"),
            "ISOBMFF: uri_type is required for uri items and forbidden otherwise",
        ));
    }
    for s in [
        Some(item.name.as_str()),
        item.content_type.as_deref(),
        item.content_encoding.as_deref(),
        item.uri_type.as_deref(),
    ]
    .into_iter()
    .flatten()
    {
        if s.as_bytes().contains(&0) {
            return Err(Error::invalid_input(
                env!("CARGO_PKG_NAME"),
                "ISOBMFF: interior NUL in item string",
            ));
        }
    }
    if u32::try_from(item.payload.len()).is_err() {
        return Err(Error::unsupported(
            env!("CARGO_PKG_NAME"),
            "ISOBMFF: payload at or beyond 4 GiB",
        ));
    }
    if u8::try_from(item.properties.len()).is_err() {
        return Err(Error::unsupported(
            env!("CARGO_PKG_NAME"),
            "ISOBMFF: more than 255 properties on one item",
        ));
    }
    for property in &item.properties {
        match &*property.kind {
            PropertyKind::Rotation(angle) if *angle > 3 => {
                return Err(Error::invalid_input(
                    env!("CARGO_PKG_NAME"),
                    "ISOBMFF: irot angle above 3",
                ));
            }
            PropertyKind::Mirror(axis) if *axis > 1 => {
                return Err(Error::invalid_input(
                    env!("CARGO_PKG_NAME"),
                    "ISOBMFF: imir axis above 1",
                ));
            }
            PropertyKind::AuxiliaryType { aux_type, .. } if aux_type.as_bytes().contains(&0) => {
                return Err(Error::invalid_input(
                    env!("CARGO_PKG_NAME"),
                    "ISOBMFF: interior NUL in auxC type",
                ));
            }
            _ => {}
        }
    }
    for reference in &item.references {
        if u16::try_from(reference.to_item_ids.len()).is_err() {
            return Err(Error::unsupported(
                env!("CARGO_PKG_NAME"),
                "ISOBMFF: more than 65535 targets in one reference",
            ));
        }
        if reference
            .to_item_ids
            .iter()
            .any(|&id| u16::try_from(id).is_err())
        {
            return Err(Error::unsupported(
                env!("CARGO_PKG_NAME"),
                "ISOBMFF: referenced item id above u16::MAX",
            ));
        }
    }
    Ok(())
}

/// `ftyp`: major brand, minor version, and the compatible-brand list.
fn write_ftyp(bb: &mut BoxBuilder, image: &IsoBmffImage) {
    let start = bb.begin_box(b"ftyp");
    bb.bytes(&image.major_brand);
    bb.u32(image.minor_version);
    for brand in &image.compatible_brands {
        bb.bytes(brand);
    }
    bb.end_box(start);
}

/// The model's top-level boxes at `position`, in model order: size + type header, the 16-byte user
/// type for a `uuid` box, then the payload verbatim.
fn write_top_level(bb: &mut BoxBuilder, boxes: &[TopLevelBox], position: TopLevelPosition) {
    for top in boxes.iter().filter(|b| b.position == position) {
        let start = bb.begin_box(&top.ty);
        if let Some(user_type) = &top.user_type {
            bb.bytes(user_type);
        }
        bb.bytes(&top.payload);
        bb.end_box(start);
    }
}

/// `meta` (FullBox v0) and its children; returns each item's reserved `iloc` `extent_offset` slot
/// in item order.
fn write_meta(bb: &mut BoxBuilder, image: &IsoBmffImage) -> Result<Vec<usize>> {
    let start = bb.begin_box(b"meta");
    bb.full_box(0, 0);
    write_hdlr(bb);
    write_pitm(bb, image.primary_item_id as u16);
    let extent_slots = write_iloc(bb, &image.items);
    write_iinf(bb, &image.items);
    write_iref(bb, &image.items);
    write_iprp(bb, &image.items)?;
    write_grpl(bb, &image.groups);
    bb.end_box(start);
    Ok(extent_slots)
}

/// `hdlr`: handler_type `pict` (HEIF image-item handler).
fn write_hdlr(bb: &mut BoxBuilder) {
    let start = bb.begin_box(b"hdlr");
    bb.full_box(0, 0);
    bb.u32(0); // pre_defined
    bb.bytes(b"pict"); // handler_type
    bb.u32(0); // reserved[0]
    bb.u32(0); // reserved[1]
    bb.u32(0); // reserved[2]
    bb.u8(0); // name: empty, null-terminated
    bb.end_box(start);
}

/// `pitm` v0: the primary item id.
fn write_pitm(bb: &mut BoxBuilder, primary_item_id: u16) {
    let start = bb.begin_box(b"pitm");
    bb.full_box(0, 0);
    bb.u16(primary_item_id);
    bb.end_box(start);
}

/// `iloc` v0: one extent per item, `construction_method` 0 (file offset). Reserves and returns the
/// per-item 4-byte `extent_offset` slots (patched once the whole file is laid out).
///
/// An empty payload's extent has `extent_length` 0, which ISO/IEC 14496-12 §8.11.3.3 reads as
/// running to the end of the referenced container; [`write`] patches its offset to the end of the
/// file, so that rest is empty. The entry is kept rather than omitted because libheif refuses an
/// item with no `iloc` entry ("Item with ID N has no compressed data",
/// `third_party/libheif/libheif/file.cc:892-899`) and skips a zero-length extent at the end of the
/// file as empty (`third_party/libheif/libheif/box.cc:1859-1867`). libavif refuses an empty item
/// however it is located (`third_party/libavif/src/read.c:1462-1463`), which is why gamut-avif
/// writes none.
fn write_iloc(bb: &mut BoxBuilder, items: &[Item]) -> Vec<usize> {
    let start = bb.begin_box(b"iloc");
    bb.full_box(0, 0);
    bb.u8(0x44); // offset_size = 4, length_size = 4
    bb.u8(0x00); // base_offset_size = 0, reserved = 0
    bb.u16(items.len() as u16); // item_count
    let mut slots = Vec::with_capacity(items.len());
    for item in items {
        bb.u16(item.id as u16); // item_ID
        bb.u16(0); // data_reference_index (0 = this file)
        // base_offset: 0 bytes (base_offset_size == 0)
        bb.u16(1); // extent_count
        slots.push(bb.reserve_u32()); // extent_offset (patched once the file is laid out)
        bb.u32(item.payload.len() as u32); // extent_length (0 for an empty payload)
    }
    bb.end_box(start);
    slots
}

/// `iinf` v0 + one `infe` v2 per item.
fn write_iinf(bb: &mut BoxBuilder, items: &[Item]) {
    let start = bb.begin_box(b"iinf");
    bb.full_box(0, 0);
    bb.u16(items.len() as u16); // entry_count
    for item in items {
        let infe = bb.begin_box(b"infe");
        bb.full_box(2, u32::from(item.hidden)); // version 2; flags & 1 = hidden
        bb.u16(item.id as u16); // item_ID
        bb.u16(0); // item_protection_index
        bb.bytes(&item.item_type); // item_type
        bb.bytes(item.name.as_bytes()); // item_name
        bb.u8(0); // item_name null terminator
        if let Some(content_type) = &item.content_type {
            bb.bytes(content_type.as_bytes());
            bb.u8(0);
            if let Some(content_encoding) = &item.content_encoding {
                bb.bytes(content_encoding.as_bytes());
                bb.u8(0);
            }
        }
        if let Some(uri_type) = &item.uri_type {
            bb.bytes(uri_type.as_bytes());
            bb.u8(0);
        }
        bb.end_box(infe);
    }
    bb.end_box(start);
}

/// `iref` v0: one `SingleItemTypeReferenceBox` per item reference, in item then reference order.
/// Omitted entirely when no item has references (an empty `iref` does not round-trip).
fn write_iref(bb: &mut BoxBuilder, items: &[Item]) {
    if items.iter().all(|i| i.references.is_empty()) {
        return;
    }
    let start = bb.begin_box(b"iref");
    bb.full_box(0, 0);
    for item in items {
        for reference in &item.references {
            let single = bb.begin_box(&reference.reference_type);
            bb.u16(item.id as u16); // from_item_ID
            bb.u16(reference.to_item_ids.len() as u16); // reference_count
            for &to in &reference.to_item_ids {
                bb.u16(to as u16);
            }
            bb.end_box(single);
        }
    }
    bb.end_box(start);
}

/// `grpl`: one `EntityToGroupBox` (FullBox v0, box type = grouping type) per group. Omitted when
/// there are no groups.
fn write_grpl(bb: &mut BoxBuilder, groups: &[EntityGroup]) {
    if groups.is_empty() {
        return;
    }
    let start = bb.begin_box(b"grpl");
    for group in groups {
        let entity = bb.begin_box(&group.group_type);
        bb.full_box(0, 0);
        bb.u32(group.group_id);
        bb.u32(group.entity_ids.len() as u32); // num_entities_in_group
        for &id in &group.entity_ids {
            bb.u32(id);
        }
        bb.end_box(entity);
    }
    bb.end_box(start);
}

/// `iprp` = a shared `ipco` (deduplicated property boxes) + `ipma` associating them with each item.
fn write_iprp(bb: &mut BoxBuilder, items: &[Item]) -> Result<()> {
    // Build the shared ipco pool, deduplicating by serialized bytes. The essential flag is an ipma
    // concern (it is not part of the property box), so two items may share a property at different
    // essentiality. `assoc[i]` is item i's associations as `(1-based pool index, essential)`.
    let mut pool: Vec<Vec<u8>> = Vec::new();
    let mut assoc: Vec<Vec<(usize, bool)>> = Vec::with_capacity(items.len());
    for item in items {
        let mut row = Vec::with_capacity(item.properties.len());
        for property in &item.properties {
            let bytes = serialize_property(&property.kind);
            let index = match pool.iter().position(|p| *p == bytes) {
                Some(i) => i + 1,
                None => {
                    pool.push(bytes);
                    pool.len()
                }
            };
            row.push((index, property.essential));
        }
        assoc.push(row);
    }
    // The widest ipma association form has a 15-bit index, i.e. i16::MAX slots.
    if i16::try_from(pool.len()).is_err() {
        return Err(Error::unsupported(
            env!("CARGO_PKG_NAME"),
            "ISOBMFF: more than 32767 distinct properties",
        ));
    }

    let start = bb.begin_box(b"iprp");
    let ipco = bb.begin_box(b"ipco");
    for property in &pool {
        bb.bytes(property);
    }
    bb.end_box(ipco);
    write_ipma(bb, items, &assoc);
    bb.end_box(start);
    Ok(())
}

/// `ipma` v0: each item id → its `(property_index, essential)` associations, in association order.
///
/// While every pool index fits 7 bits (`≤ 127`, the common case) each association is a single byte
/// `essential(1) | index(7)` with `flags = 0`; otherwise `flags = 1` selects the two-byte
/// `essential(1) | index(15)` form. The pool size is pre-validated to fit 15 bits.
fn write_ipma(bb: &mut BoxBuilder, items: &[Item], assoc: &[Vec<(usize, bool)>]) {
    let wide = assoc.iter().flatten().any(|&(index, _)| index > 0x7f);
    let start = bb.begin_box(b"ipma");
    bb.full_box(0, u32::from(wide)); // flags & 1 selects 16-bit property indices
    bb.u32(items.len() as u32); // entry_count
    for (item, row) in items.iter().zip(assoc) {
        bb.u16(item.id as u16);
        bb.u8(row.len() as u8); // association_count (≤ 255, pre-validated)
        for &(index, essential) in row {
            // The essential flag is the top bit; the index occupies the rest. Written as an
            // addition rather than `|` so the operator is mutation-observable (OR/XOR/ADD all
            // coincide for the disjoint top bit, which would otherwise leave an equivalent mutant).
            if wide {
                let word = index as u16;
                bb.u16(if essential { word + 0x8000 } else { word });
            } else {
                let byte = index as u8;
                bb.u8(if essential { byte + 0x80 } else { byte });
            }
        }
    }
    bb.end_box(start);
}

/// Serialises one property as a complete box (size + type + body). The `essential` flag is *not*
/// encoded here — it lives in `ipma`.
fn serialize_property(kind: &PropertyKind) -> Vec<u8> {
    let mut bb = BoxBuilder::new();
    match kind {
        PropertyKind::ImageSpatialExtents { width, height } => {
            let start = bb.begin_box(b"ispe");
            bb.full_box(0, 0);
            bb.u32(*width);
            bb.u32(*height);
            bb.end_box(start);
        }
        PropertyKind::PixelInformation { bits_per_channel } => {
            let start = bb.begin_box(b"pixi");
            bb.full_box(0, 0);
            bb.u8(bits_per_channel.len() as u8);
            for &bits in bits_per_channel {
                bb.u8(bits);
            }
            bb.end_box(start);
        }
        PropertyKind::Colour(ColourInformation::Nclx(c)) => {
            let start = bb.begin_box(b"colr");
            bb.bytes(b"nclx");
            bb.u16(c.color_primaries);
            bb.u16(c.transfer_characteristics);
            bb.u16(c.matrix_coefficients);
            bb.u8(u8::from(c.full_range) << 7); // full_range_flag in bit 7, reserved = 0
            bb.end_box(start);
        }
        PropertyKind::Colour(ColourInformation::RestrictedIcc(profile)) => {
            let start = bb.begin_box(b"colr");
            bb.bytes(b"rICC");
            bb.bytes(profile);
            bb.end_box(start);
        }
        PropertyKind::Colour(ColourInformation::UnrestrictedIcc(profile)) => {
            let start = bb.begin_box(b"colr");
            bb.bytes(b"prof");
            bb.bytes(profile);
            bb.end_box(start);
        }
        PropertyKind::Rotation(angle) => {
            let start = bb.begin_box(b"irot");
            bb.u8(*angle); // reserved(6) | angle(2); range pre-validated
            bb.end_box(start);
        }
        PropertyKind::Mirror(axis) => {
            let start = bb.begin_box(b"imir");
            bb.u8(*axis); // reserved(7) | axis(1); range pre-validated
            bb.end_box(start);
        }
        PropertyKind::CleanAperture(clap) => {
            let start = bb.begin_box(b"clap");
            for value in [
                clap.width_n,
                clap.width_d,
                clap.height_n,
                clap.height_d,
                clap.horiz_off_n,
                clap.horiz_off_d,
                clap.vert_off_n,
                clap.vert_off_d,
            ] {
                bb.u32(value);
            }
            bb.end_box(start);
        }
        PropertyKind::PixelAspectRatio(pasp) => {
            let start = bb.begin_box(b"pasp");
            bb.u32(pasp.h_spacing);
            bb.u32(pasp.v_spacing);
            bb.end_box(start);
        }
        PropertyKind::AuxiliaryType {
            aux_type,
            aux_subtype,
        } => {
            let start = bb.begin_box(b"auxC");
            bb.full_box(0, 0);
            bb.bytes(aux_type.as_bytes());
            bb.u8(0); // aux_type null terminator
            bb.bytes(aux_subtype);
            bb.end_box(start);
        }
        PropertyKind::ContentLightLevel(clli) => {
            let start = bb.begin_box(b"clli");
            bb.u16(clli.max_content_light_level);
            bb.u16(clli.max_pic_average_light_level);
            bb.end_box(start);
        }
        PropertyKind::MasteringDisplayColourVolume(mdcv) => {
            // Plain Box (no FullBox header): 3 × [x, y], then the white point, then the two
            // luminance bounds — 24 bytes, every field big-endian as stored.
            let start = bb.begin_box(b"mdcv");
            for value in mdcv
                .display_primaries
                .iter()
                .chain([&mdcv.white_point])
                .flatten()
            {
                bb.u16(*value);
            }
            bb.u32(mdcv.max_display_mastering_luminance);
            bb.u32(mdcv.min_display_mastering_luminance);
            bb.end_box(start);
        }
        PropertyKind::CodecConfiguration { kind, data } | PropertyKind::Other { kind, data } => {
            let start = bb.begin_box(kind);
            bb.bytes(data);
            bb.end_box(start);
        }
    }
    bb.into_vec()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn write_iloc_gives_an_empty_payload_a_zero_length_extent() {
        // #1313: the empty item 1 keeps its entry (libheif refuses an item without one), with
        // extent_length 0; `write` patches its offset slot to the end of the file.
        let items = [
            Item::new(1, *b"iden"),
            Item::new(2, *b"av01").with_payload(vec![0xAB; 3]),
        ];
        let mut bb = BoxBuilder::new();
        let slots = write_iloc(&mut bb, &items);
        assert_eq!(slots, [22, 36]);
        assert_eq!(
            bb.into_vec(),
            [
                0, 0, 0, 44, b'i', b'l', b'o', b'c', // size 44
                0, 0, 0, 0, // FullBox v0
                0x44, 0x00, // offset_size 4 | length_size 4, base_offset_size 0
                0, 2, // item_count
                0, 1, // item_ID 1
                0, 0, // data_reference_index
                0, 1, // extent_count
                0, 0, 0, 0, // extent_offset (reserved slot)
                0, 0, 0, 0, // extent_length: empty payload
                0, 2, // item_ID 2
                0, 0, // data_reference_index
                0, 1, // extent_count
                0, 0, 0, 0, // extent_offset (reserved slot)
                0, 0, 0, 3, // extent_length
            ]
        );
    }

    #[test]
    fn write_places_an_empty_payloads_extent_at_the_end_of_the_file() {
        // A trailing top-level box follows `mdat`, so the end of `mdat` (where the old writer put
        // the extent) and the end of the file differ: only the latter resolves to nothing under
        // ISO/IEC 14496-12 §8.11.3.3.
        let model = IsoBmffImage::new(
            *b"mif1",
            vec![*b"mif1"],
            1,
            vec![
                Item::new(1, *b"av01").with_payload(vec![0xAB; 3]),
                Item::new(2, *b"iden"),
            ],
        )
        .with_top_level_boxes(vec![
            TopLevelBox::new(*b"free", vec![0xCD; 5]).with_position(TopLevelPosition::Trailing),
        ]);
        let bytes = model.to_bytes().expect("writes");
        assert_eq!(IsoBmffImage::parse(&bytes).expect("parses"), model);

        let iloc = bytes
            .windows(4)
            .position(|w| w == b"iloc")
            .expect("iloc box");
        // Item 2's entry: past the FullBox header, the field sizes, item_count and item 1's
        // 14-byte entry; then item_ID, data_reference_index and extent_count.
        let entry = iloc + 4 + 4 + 2 + 2 + 14;
        assert_eq!(bytes[entry..entry + 2], [0, 2], "item_ID");
        let field = |at: usize| u32::from_be_bytes(bytes[at..at + 4].try_into().expect("4 bytes"));
        assert_eq!(field(entry + 6) as usize, bytes.len(), "extent_offset");
        assert_eq!(field(entry + 10), 0, "extent_length");
    }

    #[test]
    fn serialize_property_writes_mdcv_as_a_24_byte_plain_box() {
        let bytes = serialize_property(&PropertyKind::MasteringDisplayColourVolume(
            crate::model::MasteringDisplay::new(
                [[8500, 39850], [6550, 2300], [35400, 14600]],
                [15635, 16450],
                10_000_000,
                50,
            ),
        ));
        assert_eq!(
            bytes,
            [
                0x00, 0x00, 0x00, 0x20, b'm', b'd', b'c', b'v', // size 32, no FullBox header
                0x21, 0x34, 0x9B, 0xAA, // primary 0: x 8500, y 39850
                0x19, 0x96, 0x08, 0xFC, // primary 1: x 6550, y 2300
                0x8A, 0x48, 0x39, 0x08, // primary 2: x 35400, y 14600
                0x3D, 0x13, 0x40, 0x42, // white point: x 15635, y 16450
                0x00, 0x98, 0x96, 0x80, // max luminance 10_000_000
                0x00, 0x00, 0x00, 0x32, // min luminance 50
            ]
        );
    }
}
