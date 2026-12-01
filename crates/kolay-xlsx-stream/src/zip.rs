//! Streaming ZIP primitives: local headers with data descriptors, the
//! central directory, and a raw-deflate wrapper with exact offset tracking.

use flate2::{Compress, Compression, FlushCompress, Status};

pub(crate) const LOCAL_FILE_HEADER_SIG: u32 = 0x0403_4b50;
pub(crate) const CENTRAL_FILE_HEADER_SIG: u32 = 0x0201_4b50;
pub(crate) const END_OF_CENTRAL_DIR_SIG: u32 = 0x0605_4b50;
pub(crate) const DATA_DESCRIPTOR_SIG: u32 = 0x0807_4b50;
pub(crate) const VERSION_MADE_BY: u16 = 0x001E; // 3.0, UNIX
pub(crate) const VERSION_NEEDED: u16 = 0x0014; // 2.0
pub(crate) const METHOD_DEFLATED: u16 = 8;
pub(crate) const FLAG_DATA_DESCRIPTOR: u16 = 0x0008;
pub(crate) const ZIP32_MAX: u64 = 0xFFFF_FFFF;
pub(crate) const ZIP32_MAX_ENTRIES: usize = 0xFFFF;

#[derive(Debug, Clone)]
pub(crate) struct CentralEntry {
    pub name: String,
    pub crc32: u32,
    pub compressed_size: u64,
    pub uncompressed_size: u64,
    pub offset: u64,
    pub flags: u16,
    pub dos_time: (u16, u16),
}

/// (time, date) in MS-DOS format for a Unix timestamp, in UTC.
pub(crate) fn dos_time(unix: i64) -> (u16, u16) {
    let days = unix.div_euclid(86_400);
    let secs = unix.rem_euclid(86_400);
    let (y, m, d) = civil_from_days(days);
    let (h, mi, s) = (secs / 3600, (secs % 3600) / 60, secs % 60);
    let time = (((h & 0x1F) << 11) | ((mi & 0x3F) << 5) | ((s >> 1) & 0x1F)) as u16;
    let date = ((((y - 1980) & 0x7F) << 9) | ((m & 0x0F) << 5) | (d & 0x1F)) as u16;
    (time, date)
}

fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (if m <= 2 { y + 1 } else { y }, m, d)
}

pub(crate) fn local_header(
    name: &str,
    flags: u16,
    dos: (u16, u16),
    crc: u32,
    csize: u32,
    usize_: u32,
) -> Vec<u8> {
    let mut h = Vec::with_capacity(30 + name.len());
    h.extend_from_slice(&LOCAL_FILE_HEADER_SIG.to_le_bytes());
    h.extend_from_slice(&VERSION_NEEDED.to_le_bytes());
    h.extend_from_slice(&flags.to_le_bytes());
    h.extend_from_slice(&METHOD_DEFLATED.to_le_bytes());
    h.extend_from_slice(&dos.0.to_le_bytes());
    h.extend_from_slice(&dos.1.to_le_bytes());
    h.extend_from_slice(&crc.to_le_bytes());
    h.extend_from_slice(&csize.to_le_bytes());
    h.extend_from_slice(&usize_.to_le_bytes());
    h.extend_from_slice(&(name.len() as u16).to_le_bytes());
    h.extend_from_slice(&0u16.to_le_bytes());
    h.extend_from_slice(name.as_bytes());
    h
}

pub(crate) fn data_descriptor(crc: u32, csize: u32, usize_: u32) -> [u8; 16] {
    let mut d = [0u8; 16];
    d[0..4].copy_from_slice(&DATA_DESCRIPTOR_SIG.to_le_bytes());
    d[4..8].copy_from_slice(&crc.to_le_bytes());
    d[8..12].copy_from_slice(&csize.to_le_bytes());
    d[12..16].copy_from_slice(&usize_.to_le_bytes());
    d
}

pub(crate) fn central_directory(entries: &[CentralEntry], start: u64) -> Vec<u8> {
    let mut out = Vec::with_capacity(entries.len() * 80 + 22);
    for e in entries {
        out.extend_from_slice(&CENTRAL_FILE_HEADER_SIG.to_le_bytes());
        out.extend_from_slice(&VERSION_MADE_BY.to_le_bytes());
        out.extend_from_slice(&VERSION_NEEDED.to_le_bytes());
        out.extend_from_slice(&e.flags.to_le_bytes());
        out.extend_from_slice(&METHOD_DEFLATED.to_le_bytes());
        out.extend_from_slice(&e.dos_time.0.to_le_bytes());
        out.extend_from_slice(&e.dos_time.1.to_le_bytes());
        out.extend_from_slice(&e.crc32.to_le_bytes());
        out.extend_from_slice(&(e.compressed_size as u32).to_le_bytes());
        out.extend_from_slice(&(e.uncompressed_size as u32).to_le_bytes());
        out.extend_from_slice(&(e.name.len() as u16).to_le_bytes());
        out.extend_from_slice(&[0u8; 8]); // extra len, comment len, disk start, internal attrs
        out.extend_from_slice(&0x81A4_0000u32.to_le_bytes()); // -rw-r--r--
        out.extend_from_slice(&(e.offset as u32).to_le_bytes());
        out.extend_from_slice(e.name.as_bytes());
    }
    let size = out.len() as u32;
    out.extend_from_slice(&END_OF_CENTRAL_DIR_SIG.to_le_bytes());
    out.extend_from_slice(&[0u8; 4]);
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    out.extend_from_slice(&size.to_le_bytes());
    out.extend_from_slice(&(start as u32).to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Flush {
    /// Buffer freely.
    None,
    /// zlib `Z_FULL_FLUSH`: byte-align and reset the window (a KXSI sync point).
    Full,
    /// End the stream.
    Finish,
}

/// Raw-deflate encoder. Output goes to a caller-supplied closure so the
/// writer can count compressed bytes exactly.
pub(crate) struct Deflater {
    inner: Compress,
    scratch: Vec<u8>,
}

impl Deflater {
    pub(crate) fn new(level: u32) -> Self {
        Self {
            inner: Compress::new(Compression::new(level), false),
            scratch: Vec::with_capacity(64 * 1024),
        }
    }

    pub(crate) fn feed(
        &mut self,
        mut input: &[u8],
        flush: Flush,
        mut emit: impl FnMut(&[u8]) -> std::io::Result<()>,
    ) -> std::io::Result<()> {
        let mode = match flush {
            Flush::None => FlushCompress::None,
            Flush::Full => FlushCompress::Full,
            Flush::Finish => FlushCompress::Finish,
        };
        loop {
            self.scratch.clear();
            let before = self.inner.total_in();
            let status = self
                .inner
                .compress_vec(input, &mut self.scratch, mode)
                .map_err(|e| std::io::Error::other(e.to_string()))?;
            let used = (self.inner.total_in() - before) as usize;
            input = &input[used..];
            if !self.scratch.is_empty() {
                emit(&self.scratch)?;
            }
            let room_left = self.scratch.len() < self.scratch.capacity();
            let done = match flush {
                Flush::None => input.is_empty() || (used == 0 && self.scratch.is_empty()),
                Flush::Full => input.is_empty() && room_left,
                Flush::Finish => status == Status::StreamEnd,
            };
            if done {
                return Ok(());
            }
        }
    }
}

/// One-shot raw deflate (PHP `gzdeflate`).
pub(crate) fn deflate_all(data: &[u8], level: u32) -> Vec<u8> {
    let mut d = Deflater::new(level);
    let mut out = Vec::with_capacity(data.len() / 2 + 64);
    d.feed(data, Flush::Finish, |b| {
        out.extend_from_slice(b);
        Ok(())
    })
    .expect("deflating into memory cannot fail");
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dos_time_utc() {
        // 2026-07-04 12:49:20 UTC
        let (t, d) = dos_time(1_783_169_360);
        assert_eq!(d >> 9, 2026 - 1980);
        assert_eq!((d >> 5) & 0x0F, 7);
        assert_eq!(d & 0x1F, 4);
        assert_eq!(t >> 11, 12);
        assert_eq!((t >> 5) & 0x3F, 49);
    }
}
