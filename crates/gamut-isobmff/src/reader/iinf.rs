//! The item information box: `iinf` and its `infe` children.

use gamut_core::{Error, Result};

use super::full_box_header;
use crate::boxes::BoxReader;

/// One `infe` entry: the item identity fields (see [`Item`]).
pub(super) struct InfeEntry {
    pub(super) id: u32,
    pub(super) item_type: [u8; 4],
    pub(super) name: String,
    pub(super) content_type: Option<String>,
    pub(super) content_encoding: Option<String>,
    pub(super) uri_type: Option<String>,
    pub(super) hidden: bool,
}

/// `iinf` v0 (16-bit count) / v1 (32-bit count) + `infe` children.
pub(super) fn parse_iinf(body: &[u8]) -> Result<Vec<InfeEntry>> {
    let mut r = BoxReader::new(body);
    let entry_count = match full_box_header(&mut r)?.0 {
        0 => u32::from(r.u16()?),
        1 => r.u32()?,
        _ => {
            return Err(Error::unsupported(
                env!("CARGO_PKG_NAME"),
                "ISOBMFF: iinf version above 1",
            ));
        }
    };
    let mut entries = Vec::new();
    for _ in 0..entry_count {
        let b = r.next().transpose()?.ok_or_else(|| {
            Error::invalid_input(env!("CARGO_PKG_NAME"), "ISOBMFF: iinf truncated")
        })?;
        if &b.ty != b"infe" {
            return Err(Error::invalid_input(
                env!("CARGO_PKG_NAME"),
                "ISOBMFF: iinf child is not infe",
            ));
        }
        entries.push(parse_infe(b.body)?);
    }
    Ok(entries)
}

/// `infe` v2 (16-bit id) / v3 (32-bit id): item identity. Protected items are out of
/// scope.
fn parse_infe(body: &[u8]) -> Result<InfeEntry> {
    let mut r = BoxReader::new(body);
    let (version, flags) = full_box_header(&mut r)?;
    let id = match version {
        2 => u32::from(r.u16()?),
        3 => r.u32()?,
        _ => {
            return Err(Error::unsupported(
                env!("CARGO_PKG_NAME"),
                "ISOBMFF: infe version (only v2/v3)",
            ));
        }
    };
    if r.u16()? != 0 {
        return Err(Error::unsupported(
            env!("CARGO_PKG_NAME"),
            "ISOBMFF: protected item",
        ));
    }
    let item_type = r.fourcc()?;
    let name = read_c_string(&mut r)?;
    let mut content_type = None;
    let mut content_encoding = None;
    let mut uri_type = None;
    if &item_type == b"mime" {
        if r.remaining() == 0 {
            return Err(Error::invalid_input(
                env!("CARGO_PKG_NAME"),
                "ISOBMFF: mime infe missing content_type",
            ));
        }
        content_type = Some(read_c_string(&mut r)?);
        if r.remaining() != 0 {
            // Optional; an explicit empty string is normalised to absent.
            content_encoding = Some(read_c_string(&mut r)?).filter(|s| !s.is_empty());
        }
    } else if &item_type == b"uri " {
        if r.remaining() == 0 {
            return Err(Error::invalid_input(
                env!("CARGO_PKG_NAME"),
                "ISOBMFF: uri infe missing item_uri_type",
            ));
        }
        uri_type = Some(read_c_string(&mut r)?);
    }
    Ok(InfeEntry {
        id,
        item_type,
        name,
        content_type,
        content_encoding,
        uri_type,
        hidden: flags & 1 == 1,
    })
}

/// Reads a NUL-terminated UTF-8 string (without the terminator), tolerating a missing terminator
/// at end of box.
pub(super) fn read_c_string(r: &mut BoxReader) -> Result<String> {
    let mut bytes = Vec::new();
    while r.remaining() != 0 {
        let b = r.u8()?;
        if b == 0 {
            break;
        }
        bytes.push(b);
    }
    String::from_utf8(bytes)
        .map_err(|_| Error::invalid_input(env!("CARGO_PKG_NAME"), "ISOBMFF: string not UTF-8"))
}
