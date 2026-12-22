//! Reads the one file inside a zip archive (KIS-SYMBOL-6).
//!
//! Only what the symbol files need is handled: an archive with a single entry, stored or
//! deflated, not encrypted, not in the zip64 format. Everything else is refused. The input
//! comes from the network, so every offset is checked before it is used.

const END_OF_DIRECTORY: [u8; 4] = [0x50, 0x4b, 0x05, 0x06];
const DIRECTORY_ENTRY: [u8; 4] = [0x50, 0x4b, 0x01, 0x02];
const LOCAL_HEADER: [u8; 4] = [0x50, 0x4b, 0x03, 0x04];

/// The fixed part of the record that ends the archive.
const END_LEN: usize = 22;
/// The longest comment that can follow it.
const MAX_COMMENT: usize = u16::MAX as usize;
const LOCAL_HEADER_LEN: usize = 30;

const ENCRYPTED: u16 = 1;
const STORED: u16 = 0;
const DEFLATED: u16 = 8;

/// Marks a value that lives in a zip64 record instead.
const IN_ZIP64: u32 = u32::MAX;

/// Returns the contents of the archive's only file, or the reason it cannot be read.
pub(super) fn unpack(archive: &[u8], limit: usize) -> Result<Vec<u8>, &'static str> {
    const DAMAGED: &str = "the archive is damaged";

    let end = find_end(archive).ok_or("it is not a zip archive")?;
    if u16_at(archive, end + 10) != Some(1) {
        return Err("the archive does not hold exactly one file");
    }
    let entry = usize_at(archive, end + 16).ok_or(DAMAGED)?;
    if archive.get(entry..entry.saturating_add(4)) != Some(&DIRECTORY_ENTRY[..]) {
        return Err(DAMAGED);
    }
    let flags = u16_at(archive, entry + 8).ok_or(DAMAGED)?;
    let method = u16_at(archive, entry + 10).ok_or(DAMAGED)?;
    let checksum = u32_at(archive, entry + 16).ok_or(DAMAGED)?;
    let packed = u32_at(archive, entry + 20).ok_or(DAMAGED)?;
    let size = u32_at(archive, entry + 24).ok_or(DAMAGED)?;
    let header = u32_at(archive, entry + 42).ok_or(DAMAGED)?;
    if flags & ENCRYPTED != 0 {
        return Err("the file in the archive is encrypted");
    }
    if packed == IN_ZIP64 || size == IN_ZIP64 || header == IN_ZIP64 {
        return Err("the archive uses the zip64 format");
    }
    let size = usize::try_from(size).map_err(|_| DAMAGED)?;
    if size > limit {
        return Err("the file in the archive is too large");
    }

    let header = usize::try_from(header).map_err(|_| DAMAGED)?;
    if archive.get(header..header.saturating_add(4)) != Some(&LOCAL_HEADER[..]) {
        return Err(DAMAGED);
    }
    let name_len = u16_at(archive, header + 26).ok_or(DAMAGED)?;
    let extra_len = u16_at(archive, header + 28).ok_or(DAMAGED)?;
    let start = header
        .checked_add(LOCAL_HEADER_LEN)
        .and_then(|at| at.checked_add(usize::from(name_len)))
        .and_then(|at| at.checked_add(usize::from(extra_len)))
        .ok_or(DAMAGED)?;
    let packed = usize::try_from(packed).map_err(|_| DAMAGED)?;
    let data = start
        .checked_add(packed)
        .and_then(|end| archive.get(start..end))
        .ok_or(DAMAGED)?;

    let contents = match method {
        STORED => data.to_vec(),
        // The limit keeps a small archive from unpacking into a huge file.
        DEFLATED => {
            miniz_oxide::inflate::decompress_to_vec_with_limit(data, size).map_err(|_| DAMAGED)?
        }
        _ => return Err("the file in the archive uses an unsupported compression method"),
    };
    if contents.len() != size || crc32(&contents) != checksum {
        return Err(DAMAGED);
    }
    Ok(contents)
}

/// Finds the record that ends the archive. It sits at the very end, before an optional
/// comment.
fn find_end(archive: &[u8]) -> Option<usize> {
    let last = archive.len().checked_sub(END_LEN)?;
    let first = last.saturating_sub(MAX_COMMENT);
    (first..=last)
        .rev()
        .find(|at| archive.get(*at..at.saturating_add(4)) == Some(&END_OF_DIRECTORY[..]))
}

fn u16_at(bytes: &[u8], at: usize) -> Option<u16> {
    let field = bytes.get(at..at.checked_add(2)?)?;
    Some(u16::from_le_bytes(field.try_into().ok()?))
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    let field = bytes.get(at..at.checked_add(4)?)?;
    Some(u32::from_le_bytes(field.try_into().ok()?))
}

fn usize_at(bytes: &[u8], at: usize) -> Option<usize> {
    u32_at(bytes, at)
        .filter(|value| *value != IN_ZIP64)
        .and_then(|value| usize::try_from(value).ok())
}

/// The CRC-32 checksum zip uses. The files are under a megabyte, so the plain bit-by-bit form
/// is fast enough and needs no table.
pub(super) fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = u32::MAX;
    for byte in bytes {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            let carry = crc & 1;
            crc >>= 1;
            if carry != 0 {
                crc ^= 0xEDB8_8320;
            }
        }
    }
    !crc
}
