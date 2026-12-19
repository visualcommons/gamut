//! Profile-sequence and response-curve elements: `profileSequenceDescType` (ICC.1:2022 §10.19),
//! `profileSequenceIdentifierType` (§10.20), and `responseCurveSet16Type` (§10.21).
//!
//! These are the structurally richest §10 types: `pseq` embeds two self-delimiting description
//! elements per entry (walked with [`crate::mluc::mluc_len`]), while `psid` and `rcs2` index their
//! variable-length sub-structures through explicit offset tables relative to the element start.

use crate::budget::{Allowance, DecodeBudget};
use crate::bytes::{ByteReader, pad_to_4, push_s15fixed16, push_xyz_number};
use crate::error::{IccError, Result};
use crate::header::ProfileId;
use crate::mluc::{
    Mluc, TextDescription, decode_mluc, decode_text_description, encode_mluc,
    encode_text_description, mluc_len, text_description_len,
};
use crate::primitives::{S15Fixed16, Signature, XyzNumber};

// ---- profileSequenceDescType (§10.19) --------------------------------------------------------

/// A profile description embedded in `pseq`/`psid`: `multiLocalizedUnicodeType` in v4 profiles or
/// the legacy `textDescriptionType` in v2 profiles. The form is preserved so the element
/// round-trips.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EmbeddedDescription {
    /// A v4 `multiLocalizedUnicodeType` description.
    Mluc(Mluc),
    /// A v2 `textDescriptionType` description.
    TextDescription(TextDescription),
}

/// One entry of a [`ProfileSequenceDesc`] (§10.19 Table 70): the header fields and the manufacturer
/// and model descriptions of one component profile in the sequence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfileDescription {
    /// The component profile's device manufacturer signature.
    pub device_manufacturer: Signature,
    /// The component profile's device model signature.
    pub device_model: Signature,
    /// The component profile's device attributes (header bytes 56–63).
    pub attributes: u64,
    /// The component profile's device technology signature (`0` if it had no `technologyTag`).
    pub technology: Signature,
    /// The component profile's `deviceMfgDescTag` (a placeholder empty description if it was absent).
    pub manufacturer_desc: EmbeddedDescription,
    /// The component profile's `deviceModelDescTag`.
    pub model_desc: EmbeddedDescription,
}

/// A `profileSequenceDescType` element (§10.19): the ordered sequence of component-profile
/// descriptions that were combined to build the profile (typically a DeviceLink).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfileSequenceDesc {
    /// The description structures, in combination order (source to destination).
    pub entries: Vec<ProfileDescription>,
}

/// Decodes a `profileSequenceDescType` element. Its descriptions follow one another, so the element
/// names nothing twice; `budget` reaches the `mluc` records inside them.
pub(crate) fn decode_profile_sequence_desc(
    element: &[u8],
    budget: &mut DecodeBudget,
) -> Result<ProfileSequenceDesc> {
    let mut r = ByteReader::at(element, 8)?;
    let count = r.u32()? as usize;
    let mut entries = Vec::new();
    for _ in 0..count {
        let device_manufacturer = r.signature()?;
        let device_model = r.signature()?;
        let attributes = r.u64()?;
        let technology = r.signature()?;
        let manufacturer_desc = decode_next_description(element, &mut r, budget)?;
        let model_desc = decode_next_description(element, &mut r, budget)?;
        entries.push(ProfileDescription {
            device_manufacturer,
            device_model,
            attributes,
            technology,
            manufacturer_desc,
            model_desc,
        });
    }
    Ok(ProfileSequenceDesc { entries })
}

/// Decodes the embedded description at the reader's current position and advances past it, including
/// the 4-byte alignment padding writers place between descriptions.
fn decode_next_description(
    element: &[u8],
    r: &mut ByteReader,
    budget: &mut DecodeBudget,
) -> Result<EmbeddedDescription> {
    let rest = element
        .get(r.pos()..)
        .ok_or(IccError::Malformed("icc: pseq truncated"))?;
    let len = description_len(rest)?;
    let slice = rest
        .get(..len)
        .ok_or(IccError::Malformed("icc: pseq description out of bounds"))?;
    let desc = decode_embedded_description(slice, budget)?;
    // Descriptions are padded to a 4-byte boundary; advance past the padding, but never beyond the
    // element (a writer may leave the final description unpadded).
    r.skip(len.next_multiple_of(4).min(rest.len()))?;
    Ok(desc)
}

/// Decodes an embedded description in either the v4 `multiLocalizedUnicodeType` or the v2
/// `textDescriptionType` form (both appear in `pseq`/`psid` depending on the source profile version;
/// trailing bytes beyond the description are ignored).
fn decode_embedded_description(
    bytes: &[u8],
    budget: &mut DecodeBudget,
) -> Result<EmbeddedDescription> {
    match &first_four(bytes)? {
        b"mluc" => Ok(EmbeddedDescription::Mluc(decode_mluc(bytes, budget)?)),
        b"desc" => Ok(EmbeddedDescription::TextDescription(
            decode_text_description(bytes)?,
        )),
        _ => Err(IccError::Malformed(
            "icc: embedded description is not mluc/desc",
        )),
    }
}

/// The serialized length of the embedded description (mluc or textDescription) at `bytes`.
fn description_len(bytes: &[u8]) -> Result<usize> {
    match &first_four(bytes)? {
        b"mluc" => mluc_len(bytes),
        b"desc" => text_description_len(bytes),
        _ => Err(IccError::Malformed(
            "icc: embedded description is not mluc/desc",
        )),
    }
}

/// The first four bytes of `bytes` as a fixed array (a type signature), erroring if too short.
fn first_four(bytes: &[u8]) -> Result<[u8; 4]> {
    let s = bytes
        .get(..4)
        .ok_or(IccError::Malformed("icc: element too short for signature"))?;
    Ok([s[0], s[1], s[2], s[3]])
}

/// Serializes a `profileSequenceDescType` element (the inverse of [`decode_profile_sequence_desc`]).
pub(crate) fn encode_profile_sequence_desc(
    pseq: &ProfileSequenceDesc,
    out: &mut Vec<u8>,
) -> Result<()> {
    out.extend_from_slice(b"pseq");
    out.extend_from_slice(&[0; 4]);
    out.extend_from_slice(&(pseq.entries.len() as u32).to_be_bytes());
    for entry in &pseq.entries {
        out.extend_from_slice(&entry.device_manufacturer.0);
        out.extend_from_slice(&entry.device_model.0);
        out.extend_from_slice(&entry.attributes.to_be_bytes());
        out.extend_from_slice(&entry.technology.0);
        encode_description(&entry.manufacturer_desc, out)?;
        encode_description(&entry.model_desc, out)?;
    }
    Ok(())
}

/// Serializes an embedded description in its original mluc/textDescription form, padded to a 4-byte
/// boundary (as reference writers align the descriptions embedded in `pseq`).
fn encode_description(desc: &EmbeddedDescription, out: &mut Vec<u8>) -> Result<()> {
    match desc {
        EmbeddedDescription::Mluc(mluc) => encode_mluc(mluc, out),
        EmbeddedDescription::TextDescription(text) => encode_text_description(text, out)?,
    }
    pad_to_4(out);
    Ok(())
}

// ---- profileSequenceIdentifierType (§10.20) --------------------------------------------------

/// One entry of a [`ProfileSequenceIdentifier`] (§10.20 Table 72): a component profile's ID and its
/// description. §10.20.3 specifies a `multiLocalizedUnicodeType`, but v2-era writers embed a
/// `textDescriptionType`, so both forms are accepted (as in `pseq`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfileIdentifier {
    /// The component profile's ID (its header profile ID, or a computed/zero ID).
    pub profile_id: ProfileId,
    /// The component profile's description.
    pub description: EmbeddedDescription,
}

/// A `profileSequenceIdentifierType` element (§10.20): identifiers for the profiles used in a
/// sequence, indexed through a positions table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfileSequenceIdentifier {
    /// The profile identifier structures, in sequence order.
    pub entries: Vec<ProfileIdentifier>,
}

/// The 16-byte profile-ID prefix of each profile-identifier structure.
const PROFILE_ID_LEN: usize = 16;

/// Decodes a `profileSequenceIdentifierType` element. Positions naming more structure bytes than
/// the element holds — one structure named by many positions (§10.20.1) — charge the excess to
/// `budget`.
pub(crate) fn decode_profile_sequence_identifier(
    element: &[u8],
    budget: &mut DecodeBudget,
) -> Result<ProfileSequenceIdentifier> {
    let mut r = ByteReader::at(element, 8)?;
    let count = r.u32()? as usize;
    // Positions table: count × (offset, size), each a uInt32; bound it before allocating.
    if count
        .checked_mul(8)
        .and_then(|n| n.checked_add(12))
        .is_none_or(|end| end > element.len())
    {
        return Err(IccError::Malformed(
            "icc: psid positions table exceeds element",
        ));
    }
    let mut positions = Vec::with_capacity(count);
    for _ in 0..count {
        let offset = r.u32()? as usize;
        let size = r.u32()? as usize;
        positions.push((offset, size));
    }
    let mut entries = Vec::with_capacity(count);
    let mut allowance = Allowance::of(element);
    for (offset, size) in positions {
        if size < PROFILE_ID_LEN {
            return Err(IccError::Malformed(
                "icc: psid structure smaller than a profile ID",
            ));
        }
        let end = offset
            .checked_add(size)
            .ok_or(IccError::Malformed("icc: psid structure overflow"))?;
        let structure = element
            .get(offset..end)
            .ok_or(IccError::Malformed("icc: psid structure out of bounds"))?;
        allowance.take(size, budget)?;
        let mut id = [0u8; PROFILE_ID_LEN];
        id.copy_from_slice(&structure[..PROFILE_ID_LEN]);
        let description = decode_embedded_description(&structure[PROFILE_ID_LEN..], budget)?;
        entries.push(ProfileIdentifier {
            profile_id: ProfileId(id),
            description,
        });
    }
    Ok(ProfileSequenceIdentifier { entries })
}

/// Serializes a `profileSequenceIdentifierType` element (the inverse of
/// [`decode_profile_sequence_identifier`]). Each structure is laid out on a 4-byte boundary.
pub(crate) fn encode_profile_sequence_identifier(
    psid: &ProfileSequenceIdentifier,
    out: &mut Vec<u8>,
) -> Result<()> {
    out.extend_from_slice(b"psid");
    out.extend_from_slice(&[0; 4]);
    out.extend_from_slice(&(psid.entries.len() as u32).to_be_bytes());

    // The positions table (8 bytes/entry) precedes the structures; structures start 4-byte aligned.
    let structures_start = 12 + psid.entries.len() * 8;
    let mut structures = Vec::new();
    let mut table = Vec::new();
    for entry in &psid.entries {
        pad_to_4(&mut structures);
        let offset = (structures_start + structures.len()) as u32;
        let start = structures.len();
        structures.extend_from_slice(&entry.profile_id.0);
        encode_description(&entry.description, &mut structures)?;
        let size = (structures.len() - start) as u32;
        table.push((offset, size));
    }
    for (offset, size) in table {
        out.extend_from_slice(&offset.to_be_bytes());
        out.extend_from_slice(&size.to_be_bytes());
    }
    out.extend_from_slice(&structures);
    Ok(())
}

// ---- responseCurveSet16Type (§10.21) ---------------------------------------------------------

/// One `response16Number` measurement (§10.21 Table 74): a normalized device code paired with a
/// measured colorant amount. The intervening reserved `u16` is not modelled and re-emitted as zero.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Response16 {
    /// The normalized device code (`0`–`65535`).
    pub device_code: u16,
    /// The measured value for that device code, as an `s15Fixed16`.
    pub measurement: S15Fixed16,
}

/// One response curve of a [`ResponseCurveSet16`] (§10.21 Table 74): the reference response of a
/// device in one measurement unit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResponseCurve {
    /// The measurement-unit signature (§10.21 Table 75, e.g. `StaA`, `StaT`, `DN  `).
    pub measurement_unit: Signature,
    /// The maximum-colorant PCSXYZ measurement of each channel (one per channel).
    pub pcs_values: Vec<XyzNumber>,
    /// The response array of each channel, ordered by channel.
    pub responses: Vec<Vec<Response16>>,
}

/// A `responseCurveSet16Type` element (§10.21): per-channel reference responses in one or more
/// measurement units, used to compensate for device drift without re-profiling.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResponseCurveSet16 {
    /// The number of device channels shared by every curve.
    pub channels: u16,
    /// The response curves, one per measurement type.
    pub curves: Vec<ResponseCurve>,
}

/// Decodes a `responseCurveSet16Type` element. Offsets naming more curve bytes than the element
/// holds — one curve structure named by several measurement types — charge the excess to `budget`.
pub(crate) fn decode_response_curve_set16(
    element: &[u8],
    budget: &mut DecodeBudget,
) -> Result<ResponseCurveSet16> {
    let mut r = ByteReader::at(element, 8)?;
    let channels = r.u16()?;
    let measurement_count = r.u16()? as usize;
    let n = channels as usize;
    // Bound the offset table (one uInt32 per measurement type) against the element before reserving
    // it; a `u16` count times 4 cannot overflow.
    if measurement_count * 4 > r.remaining() {
        return Err(IccError::Malformed(
            "icc: rcs2 offset table exceeds element",
        ));
    }
    let mut offsets = Vec::with_capacity(measurement_count);
    for _ in 0..measurement_count {
        offsets.push(r.u32()? as usize);
    }
    let mut curves = Vec::with_capacity(measurement_count);
    let mut allowance = Allowance::of(element);
    for offset in offsets {
        curves.push(decode_response_curve(
            element,
            offset,
            n,
            &mut allowance,
            budget,
        )?);
    }
    Ok(ResponseCurveSet16 { channels, curves })
}

/// Decodes one response curve structure at `offset` for `n` channels, taking each part it reads
/// from the set's `allowance` before reserving for it.
fn decode_response_curve(
    element: &[u8],
    offset: usize,
    n: usize,
    allowance: &mut Allowance,
    budget: &mut DecodeBudget,
) -> Result<ResponseCurve> {
    let mut r = ByteReader::at(element, offset)?;
    let measurement_unit = r.signature()?;
    // Each channel carries a uInt32 response count and an XYZNumber (4 + 12 bytes); bound them
    // against the element before reserving either vector. A `u16` channel count times 16 cannot
    // overflow.
    if n * 16 > r.remaining() {
        return Err(IccError::Malformed(
            "icc: rcs2 channel data exceeds element",
        ));
    }
    // The measurement unit and the channel data, both read before any response array.
    allowance.take(4 + n * 16, budget)?;
    let mut counts = Vec::with_capacity(n);
    for _ in 0..n {
        counts.push(r.u32()? as usize);
    }
    let mut pcs_values = Vec::with_capacity(n);
    for _ in 0..n {
        pcs_values.push(r.xyz_number()?);
    }
    let mut responses = Vec::with_capacity(n);
    for &count in &counts {
        // Each response16Number is 8 bytes; bound the array against the element before allocating.
        if count
            .checked_mul(8)
            .is_none_or(|bytes| bytes > r.remaining())
        {
            return Err(IccError::Malformed(
                "icc: rcs2 response array exceeds element",
            ));
        }
        // The product was checked just above.
        allowance.take(count * 8, budget)?;
        let mut array = Vec::with_capacity(count);
        for _ in 0..count {
            let device_code = r.u16()?;
            r.skip(2)?; // the reserved u16
            let measurement = r.s15fixed16()?;
            array.push(Response16 {
                device_code,
                measurement,
            });
        }
        responses.push(array);
    }
    Ok(ResponseCurve {
        measurement_unit,
        pcs_values,
        responses,
    })
}

/// Serializes a `responseCurveSet16Type` element (the inverse of [`decode_response_curve_set16`]).
///
/// Every curve's `pcs_values` and `responses` must match the set's channel count — the decoder
/// sizes both from it, so a mismatch would re-decode shifted — and the measurement-type count must
/// fit its on-disk `uInt16`.
pub(crate) fn encode_response_curve_set16(
    rcs: &ResponseCurveSet16,
    out: &mut Vec<u8>,
) -> Result<()> {
    if u16::try_from(rcs.curves.len()).is_err() {
        return Err(IccError::Malformed(
            "icc: rcs2 has more than 65535 measurement types",
        ));
    }
    let n = rcs.channels as usize;
    for curve in &rcs.curves {
        if curve.pcs_values.len() != n || curve.responses.len() != n {
            return Err(IccError::Malformed(
                "icc: rcs2 curve shape does not match the channel count",
            ));
        }
    }
    out.extend_from_slice(b"rcs2");
    out.extend_from_slice(&[0; 4]);
    out.extend_from_slice(&rcs.channels.to_be_bytes());
    out.extend_from_slice(&(rcs.curves.len() as u16).to_be_bytes());

    let structures_start = 12 + rcs.curves.len() * 4;
    let mut structures = Vec::new();
    let mut offsets = Vec::new();
    for curve in &rcs.curves {
        offsets.push((structures_start + structures.len()) as u32);
        encode_response_curve(curve, &mut structures);
    }
    for offset in offsets {
        out.extend_from_slice(&offset.to_be_bytes());
    }
    out.extend_from_slice(&structures);
    Ok(())
}

/// Serializes one response curve structure.
fn encode_response_curve(curve: &ResponseCurve, out: &mut Vec<u8>) {
    out.extend_from_slice(&curve.measurement_unit.0);
    for array in &curve.responses {
        out.extend_from_slice(&(array.len() as u32).to_be_bytes());
    }
    for xyz in &curve.pcs_values {
        push_xyz_number(out, *xyz);
    }
    for array in &curve.responses {
        for response in array {
            out.extend_from_slice(&response.device_code.to_be_bytes());
            out.extend_from_slice(&[0, 0]); // reserved
            push_s15fixed16(out, response.measurement);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::budget::OVER_BUDGET;
    use crate::mluc::MlucRecord;

    /// [`super::decode_profile_sequence_desc`] under an unbounded budget.
    fn decode_profile_sequence_desc(element: &[u8]) -> Result<ProfileSequenceDesc> {
        super::decode_profile_sequence_desc(element, &mut DecodeBudget::new(u64::MAX))
    }

    /// [`super::decode_profile_sequence_identifier`] under an unbounded budget.
    fn decode_profile_sequence_identifier(element: &[u8]) -> Result<ProfileSequenceIdentifier> {
        super::decode_profile_sequence_identifier(element, &mut DecodeBudget::new(u64::MAX))
    }

    /// [`super::decode_response_curve_set16`] under an unbounded budget.
    fn decode_response_curve_set16(element: &[u8]) -> Result<ResponseCurveSet16> {
        super::decode_response_curve_set16(element, &mut DecodeBudget::new(u64::MAX))
    }

    /// Positions naming one structure past the element's own length charge the excess: 3
    /// positions of a 48-byte structure (a profile ID and a 32-byte `mluc`) in an 84-byte element
    /// name 144 bytes, 60 past it.
    #[test]
    fn psid_positions_naming_one_structure_are_charged_past_the_element() {
        let mut e = b"psid\x00\x00\x00\x00".to_vec();
        e.extend_from_slice(&3u32.to_be_bytes());
        for _ in 0..3 {
            e.extend_from_slice(&36u32.to_be_bytes()); // offset: after the positions table
            e.extend_from_slice(&48u32.to_be_bytes()); // size
        }
        e.extend_from_slice(&[7; PROFILE_ID_LEN]);
        encode_mluc(&en_us("ab"), &mut e);
        assert_eq!(e.len(), 84);
        let psid = super::decode_profile_sequence_identifier(&e, &mut DecodeBudget::new(60))
            .expect("exactly fits");
        assert_eq!(psid.entries.len(), 3);
        let err = super::decode_profile_sequence_identifier(&e, &mut DecodeBudget::new(59))
            .expect_err("one byte over");
        assert_eq!(err.message(), OVER_BUDGET);
    }

    /// Measurement types naming one curve past the element's own length charge the excess, its
    /// channel data and its response arrays alike: 3 offsets naming one 36-byte one-channel,
    /// two-response curve in a 60-byte element name 108 bytes, 48 past it.
    #[test]
    fn rcs2_offsets_naming_one_curve_are_charged_past_the_element() {
        let mut e = b"rcs2\x00\x00\x00\x00".to_vec();
        e.extend_from_slice(&1u16.to_be_bytes()); // channels
        e.extend_from_slice(&3u16.to_be_bytes()); // measurement types
        for _ in 0..3 {
            e.extend_from_slice(&24u32.to_be_bytes()); // offset: after the offset table
        }
        e.extend_from_slice(b"StaA");
        e.extend_from_slice(&2u32.to_be_bytes()); // response count
        e.extend_from_slice(&[0; 12]); // PCS XYZ
        e.extend_from_slice(&[0; 16]); // two response16Numbers
        assert_eq!(e.len(), 60);
        let rcs = super::decode_response_curve_set16(&e, &mut DecodeBudget::new(48))
            .expect("exactly fits");
        assert_eq!(rcs.curves.len(), 3);
        let err = super::decode_response_curve_set16(&e, &mut DecodeBudget::new(47))
            .expect_err("one byte over");
        assert_eq!(err.message(), OVER_BUDGET);
    }

    fn en_us(text: &str) -> Mluc {
        Mluc {
            records: vec![MlucRecord {
                language: *b"en",
                country: *b"US",
                text: text.to_owned(),
            }],
        }
    }

    fn sample_pseq() -> ProfileSequenceDesc {
        ProfileSequenceDesc {
            entries: vec![
                ProfileDescription {
                    device_manufacturer: Signature(*b"APPL"),
                    device_model: Signature(*b"mdl1"),
                    attributes: 0,
                    technology: Signature(*b"CRT "),
                    // A v4 (mluc) manufacturer description and a v2 (desc) model description, so the
                    // round-trip exercises both embedded forms and the length walker.
                    manufacturer_desc: EmbeddedDescription::Mluc(en_us("Widgets Inc")),
                    model_desc: EmbeddedDescription::TextDescription(TextDescription {
                        ascii: "Model One".to_owned(),
                        ..TextDescription::default()
                    }),
                },
                ProfileDescription {
                    device_manufacturer: Signature::ZERO,
                    device_model: Signature::ZERO,
                    attributes: 0x0000_0001_0000_0002,
                    technology: Signature::ZERO,
                    manufacturer_desc: EmbeddedDescription::Mluc(Mluc::default()), // placeholder
                    model_desc: EmbeddedDescription::Mluc(en_us("Final")),
                },
            ],
        }
    }

    #[test]
    fn profile_sequence_desc_round_trips_through_encode() {
        let pseq = sample_pseq();
        let mut out = Vec::new();
        encode_profile_sequence_desc(&pseq, &mut out).unwrap();
        assert_eq!(decode_profile_sequence_desc(&out).unwrap(), pseq);
    }

    #[test]
    fn profile_sequence_desc_count_and_fields_decode() {
        let pseq = sample_pseq();
        let mut out = Vec::new();
        encode_profile_sequence_desc(&pseq, &mut out).unwrap();
        let decoded = decode_profile_sequence_desc(&out).unwrap();
        assert_eq!(decoded.entries.len(), 2);
        assert_eq!(decoded.entries[0].device_manufacturer, Signature(*b"APPL"));
        assert_eq!(decoded.entries[1].attributes, 0x0000_0001_0000_0002);
    }

    #[test]
    fn empty_psid_decodes_at_exact_length() {
        // Zero entries: the positions table ends exactly at the element's 12 bytes — the bound
        // rejects only a table *exceeding* the element, so the exact fit is valid.
        let e = b"psid\x00\x00\x00\x00\x00\x00\x00\x00".to_vec();
        let psid = decode_profile_sequence_identifier(&e).unwrap();
        assert!(psid.entries.is_empty());
    }

    #[test]
    fn psid_structure_size_guard_pins_the_profile_id_boundary() {
        // A structure smaller than the 16-byte profile ID hits the size guard (and must not
        // panic on the ID slice)…
        let mut e = b"psid\x00\x00\x00\x00".to_vec();
        e.extend_from_slice(&1u32.to_be_bytes());
        e.extend_from_slice(&20u32.to_be_bytes()); // offset
        e.extend_from_slice(&8u32.to_be_bytes()); // size 8 < 16
        e.extend_from_slice(&[0u8; 8]);
        match decode_profile_sequence_identifier(&e) {
            Err(IccError::Malformed(msg)) => {
                assert_eq!(msg, "icc: psid structure smaller than a profile ID");
            }
            other => panic!("expected the size-guard error, got {other:?}"),
        }

        // …while exactly 16 bytes passes the guard (it holds a complete profile ID) and fails
        // later for lacking any description bytes.
        let mut e = b"psid\x00\x00\x00\x00".to_vec();
        e.extend_from_slice(&1u32.to_be_bytes());
        e.extend_from_slice(&20u32.to_be_bytes());
        e.extend_from_slice(&16u32.to_be_bytes()); // size exactly 16
        e.extend_from_slice(&[7u8; 16]);
        match decode_profile_sequence_identifier(&e) {
            Err(IccError::Malformed(msg)) => {
                assert_eq!(msg, "icc: element too short for signature");
            }
            other => panic!("expected the missing-description error, got {other:?}"),
        }
    }

    #[test]
    fn profile_sequence_identifier_round_trips_through_encode() {
        let psid = ProfileSequenceIdentifier {
            entries: vec![
                // Mix the two description forms so both round-trip through psid.
                ProfileIdentifier {
                    profile_id: ProfileId([1; 16]),
                    description: EmbeddedDescription::Mluc(en_us("First")),
                },
                ProfileIdentifier {
                    profile_id: ProfileId([2; 16]),
                    description: EmbeddedDescription::TextDescription(TextDescription {
                        ascii: "Second".to_owned(),
                        ..TextDescription::default()
                    }),
                },
            ],
        };
        let mut out = Vec::new();
        encode_profile_sequence_identifier(&psid, &mut out).unwrap();
        assert_eq!(decode_profile_sequence_identifier(&out).unwrap(), psid);
    }

    #[test]
    fn response_curve_set16_round_trips_through_encode() {
        let rcs = ResponseCurveSet16 {
            channels: 2,
            curves: vec![ResponseCurve {
                measurement_unit: Signature(*b"StaT"),
                pcs_values: vec![
                    XyzNumber::from_f64([0.9, 1.0, 0.8]),
                    XyzNumber::from_f64([0.1, 0.1, 0.1]),
                ],
                responses: vec![
                    vec![
                        Response16 {
                            device_code: 0,
                            measurement: S15Fixed16::from_f64(0.0),
                        },
                        Response16 {
                            device_code: 65535,
                            measurement: S15Fixed16::from_f64(2.5),
                        },
                    ],
                    vec![Response16 {
                        device_code: 32768,
                        measurement: S15Fixed16::from_f64(1.25),
                    }],
                ],
            }],
        };
        let mut out = Vec::new();
        encode_response_curve_set16(&rcs, &mut out).unwrap();
        assert_eq!(decode_response_curve_set16(&out).unwrap(), rcs);
    }

    #[test]
    fn encode_response_curve_set16_rejects_mismatched_curve_shapes() {
        let curve = |pcs: usize, arrays: usize| ResponseCurve {
            measurement_unit: Signature(*b"StaA"),
            pcs_values: vec![XyzNumber::from_f64([0.5, 0.5, 0.5]); pcs],
            responses: vec![Vec::new(); arrays],
        };
        let mut out = Vec::new();
        // One PCS value for two declared channels.
        let bad_pcs = ResponseCurveSet16 {
            channels: 2,
            curves: vec![curve(1, 2)],
        };
        assert!(encode_response_curve_set16(&bad_pcs, &mut out).is_err());
        // One response array for two declared channels.
        let bad_responses = ResponseCurveSet16 {
            channels: 2,
            curves: vec![curve(2, 1)],
        };
        assert!(encode_response_curve_set16(&bad_responses, &mut out).is_err());
        let ok = ResponseCurveSet16 {
            channels: 2,
            curves: vec![curve(2, 2)],
        };
        assert!(encode_response_curve_set16(&ok, &mut out).is_ok());
    }

    #[test]
    fn encode_response_curve_set16_rejects_measurement_count_overflow() {
        // The measurement-type count is an on-disk uInt16; 65536 zero-channel curves are cheap to
        // build but cannot be represented.
        let rcs = ResponseCurveSet16 {
            channels: 0,
            curves: vec![
                ResponseCurve {
                    measurement_unit: Signature::ZERO,
                    pcs_values: Vec::new(),
                    responses: Vec::new(),
                };
                65536
            ],
        };
        let mut out = Vec::new();
        assert!(encode_response_curve_set16(&rcs, &mut out).is_err());
    }

    #[test]
    fn response_curve_set16_offsets_locate_each_curve() {
        // Two measurement types over one channel: the offset table must direct each decode.
        let rcs = ResponseCurveSet16 {
            channels: 1,
            curves: vec![
                ResponseCurve {
                    measurement_unit: Signature(*b"StaA"),
                    pcs_values: vec![XyzNumber::from_f64([0.5, 0.5, 0.5])],
                    responses: vec![vec![Response16 {
                        device_code: 100,
                        measurement: S15Fixed16::from_f64(0.5),
                    }]],
                },
                ResponseCurve {
                    measurement_unit: Signature(*b"StaE"),
                    pcs_values: vec![XyzNumber::from_f64([0.6, 0.6, 0.6])],
                    responses: vec![vec![Response16 {
                        device_code: 200,
                        measurement: S15Fixed16::from_f64(0.75),
                    }]],
                },
            ],
        };
        let mut out = Vec::new();
        encode_response_curve_set16(&rcs, &mut out).unwrap();
        let decoded = decode_response_curve_set16(&out).unwrap();
        assert_eq!(decoded.curves.len(), 2);
        assert_eq!(decoded.curves[0].measurement_unit, Signature(*b"StaA"));
        assert_eq!(decoded.curves[1].measurement_unit, Signature(*b"StaE"));
    }

    /// An `rcs2` header: zero reserved bytes, the channel count and the measurement-type count.
    fn rcs2_header(channels: u16, measurements: u16) -> Vec<u8> {
        let mut e = b"rcs2\0\0\0\0".to_vec();
        e.extend_from_slice(&channels.to_be_bytes());
        e.extend_from_slice(&measurements.to_be_bytes());
        e
    }

    #[test]
    fn rcs2_offset_table_past_the_element_is_refused_before_it_is_reserved() {
        // Declared counts the bytes cannot hold are refused by the table bound, not by a read that
        // would first have reserved them (65535 offsets at most). Two measurement types with one
        // offset's bytes: 4 bytes short, so the bound is `count × 4`, not a looser function of it.
        for (count, present) in [(u16::MAX, 0), (2, 1)] {
            let mut e = rcs2_header(0, count);
            e.extend_from_slice(&vec![0; 4 * present]);
            let err = decode_response_curve_set16(&e).unwrap_err();
            assert_eq!(err.message(), "icc: rcs2 offset table exceeds element");
        }
    }

    #[test]
    fn rcs2_offset_table_that_exactly_fills_the_element_decodes() {
        // One offset, pointing at itself: a zero-channel curve is just its 4-byte unit signature,
        // so the offset field doubles as the structure and the table ends at the element's end.
        let mut e = rcs2_header(0, 1);
        e.extend_from_slice(&12u32.to_be_bytes());
        let rcs = decode_response_curve_set16(&e).unwrap();
        assert_eq!(rcs.curves.len(), 1);
        assert_eq!(
            rcs.curves[0].measurement_unit,
            Signature(12u32.to_be_bytes())
        );
    }

    #[test]
    fn rcs2_channel_data_past_the_element_is_refused_before_it_is_reserved() {
        // Declared channels the bytes cannot hold are refused by the channel bound, not by a read
        // that would first have reserved their counts and PCS values (65535 of each at most). Two
        // channels with one channel's 16 bytes: the bound is `channels × 16`, not a looser one.
        for (channels, present) in [(u16::MAX, 0), (2, 1)] {
            let mut e = rcs2_header(channels, 1);
            e.extend_from_slice(&16u32.to_be_bytes());
            e.extend_from_slice(b"StaA");
            e.extend_from_slice(&vec![0; 16 * present]);
            let err = decode_response_curve_set16(&e).unwrap_err();
            assert_eq!(err.message(), "icc: rcs2 channel data exceeds element");
        }
    }

    #[test]
    fn rcs2_channel_data_that_exactly_fills_the_element_decodes() {
        // One channel with an empty response array: the structure ends with its PCS value, at the
        // element's last byte.
        let rcs = ResponseCurveSet16 {
            channels: 1,
            curves: vec![ResponseCurve {
                measurement_unit: Signature(*b"StaA"),
                pcs_values: vec![XyzNumber::from_f64([0.5, 0.5, 0.5])],
                responses: vec![Vec::new()],
            }],
        };
        let mut out = Vec::new();
        encode_response_curve_set16(&rcs, &mut out).unwrap();
        assert_eq!(out.len(), 12 + 4 + 4 + 4 + 12);
        assert_eq!(decode_response_curve_set16(&out).unwrap(), rcs);
    }
}
