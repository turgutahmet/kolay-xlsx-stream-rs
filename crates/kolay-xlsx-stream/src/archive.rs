//! Minimal XLSX/ZIP archive access over `Read + Seek`: the central
//! directory, entry extraction, and the KXSI sidecar with the container
//! cross-checks of SPEC §6 (checks 15–16).
//!
//! This is the foundation of the upcoming streaming reader; today it is
//! enough to inspect a workbook's index (`row_count` in O(1)), extract
//! parts, and resume inflation at a sync point.

use std::io::{Read, Seek, SeekFrom};

use flate2::read::DeflateDecoder;

use crate::error::{Error, Result};
use crate::index::{ENTRY_PATH, Index};

/// One central-directory record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ZipEntry {
    pub name: String,
    pub method: u16,
    pub crc32: u32,
    pub compressed_size: u64,
    pub uncompressed_size: u64,
    pub local_header_offset: u64,
}

/// A ZIP32 archive opened for random access.
pub struct XlsxArchive<R> {
    inner: R,
    entries: Vec<ZipEntry>,
    len: u64,
}

fn bad(m: impl Into<String>) -> Error {
    Error::InvalidArchive(m.into())
}

impl<R: Read + Seek> XlsxArchive<R> {
    /// Read the end-of-central-directory record and the central directory.
    pub fn open(mut inner: R) -> Result<Self> {
        let len = inner.seek(SeekFrom::End(0))?;
        if len < 22 {
            return Err(bad("file too small to be a ZIP archive"));
        }
        let tail_len = len.min(22 + 0xFFFF);
        inner.seek(SeekFrom::Start(len - tail_len))?;
        let mut tail = vec![0u8; tail_len as usize];
        inner.read_exact(&mut tail)?;
        let eocd = (0..=tail.len().saturating_sub(22))
            .rev()
            .find(|&i| tail[i..i + 4] == [0x50, 0x4b, 0x05, 0x06])
            .ok_or_else(|| bad("no end-of-central-directory record"))?;
        let e = &tail[eocd..];
        let count = u16::from_le_bytes([e[10], e[11]]) as usize;
        let cd_size = u32::from_le_bytes(e[12..16].try_into().unwrap()) as u64;
        let cd_start = u32::from_le_bytes(e[16..20].try_into().unwrap()) as u64;
        if cd_start + cd_size > len || count.saturating_mul(46) as u64 > cd_size {
            return Err(bad("central directory lies outside the file"));
        }
        inner.seek(SeekFrom::Start(cd_start))?;
        let mut cd = vec![0u8; cd_size as usize];
        inner.read_exact(&mut cd)?;
        let mut entries = Vec::with_capacity(count);
        let mut p = 0usize;
        for _ in 0..count {
            if p + 46 > cd.len() || cd[p..p + 4] != [0x50, 0x4b, 0x01, 0x02] {
                return Err(bad("corrupt central directory"));
            }
            let h = &cd[p..];
            let u16_at = |o: usize| u16::from_le_bytes([h[o], h[o + 1]]);
            let u32_at = |o: usize| u32::from_le_bytes(h[o..o + 4].try_into().unwrap());
            let name_len = u16_at(28) as usize;
            let extra_len = u16_at(30) as usize;
            let comment_len = u16_at(32) as usize;
            if p + 46 + name_len > cd.len() {
                return Err(bad("corrupt central directory"));
            }
            let compressed_size = u32_at(20) as u64;
            let local_header_offset = u32_at(42) as u64;
            if local_header_offset
                .saturating_add(30)
                .saturating_add(compressed_size)
                > len
            {
                return Err(bad("central directory entry points outside the file"));
            }
            entries.push(ZipEntry {
                name: String::from_utf8_lossy(&h[46..46 + name_len]).into_owned(),
                method: u16_at(10),
                crc32: u32_at(16),
                compressed_size,
                uncompressed_size: u32_at(24) as u64,
                local_header_offset,
            });
            p += 46 + name_len + extra_len + comment_len;
        }
        Ok(Self {
            inner,
            entries,
            len,
        })
    }

    /// All entries in central-directory order.
    pub fn entries(&self) -> &[ZipEntry] {
        &self.entries
    }

    /// Look up an entry by name.
    pub fn entry(&self, name: &str) -> Option<&ZipEntry> {
        self.entries.iter().find(|e| e.name == name)
    }

    /// Absolute offset of an entry's data stream (first byte after its local header).
    pub fn data_offset(&mut self, name: &str) -> Result<u64> {
        let e = self
            .entry(name)
            .ok_or_else(|| bad(format!("no entry {name}")))?
            .clone();
        self.inner.seek(SeekFrom::Start(e.local_header_offset))?;
        let mut h = [0u8; 30];
        self.inner.read_exact(&mut h)?;
        if h[0..4] != [0x50, 0x4b, 0x03, 0x04] {
            return Err(bad(format!("bad local header for {name}")));
        }
        let n = u16::from_le_bytes([h[26], h[27]]) as u64;
        let x = u16::from_le_bytes([h[28], h[29]]) as u64;
        Ok(e.local_header_offset + 30 + n + x)
    }

    /// An entry's compressed bytes, exactly as stored.
    pub fn read_raw(&mut self, name: &str) -> Result<Vec<u8>> {
        let size = self
            .entry(name)
            .ok_or_else(|| bad(format!("no entry {name}")))?
            .compressed_size;
        let off = self.data_offset(name)?;
        if off.saturating_add(size) > self.len {
            return Err(bad(format!(
                "entry {name} extends past the end of the file"
            )));
        }
        self.inner.seek(SeekFrom::Start(off))?;
        let mut buf = vec![0u8; size as usize];
        self.inner.read_exact(&mut buf)?;
        Ok(buf)
    }

    /// An entry's uncompressed bytes, CRC-checked.
    pub fn read_entry(&mut self, name: &str) -> Result<Vec<u8>> {
        let e = self
            .entry(name)
            .ok_or_else(|| bad(format!("no entry {name}")))?
            .clone();
        let raw = self.read_raw(name)?;
        let data = match e.method {
            0 => raw,
            8 => {
                // Never trust the declared size beyond what it promises: inflate
                // at most one byte past it, then reject a mismatch (zip bombs,
                // lying central directories).
                let mut out = Vec::with_capacity((e.uncompressed_size as usize).min(64 << 20));
                DeflateDecoder::new(&raw[..])
                    .take(e.uncompressed_size + 1)
                    .read_to_end(&mut out)?;
                out
            }
            m => return Err(bad(format!("unsupported compression method {m}"))),
        };
        if data.len() as u64 != e.uncompressed_size {
            return Err(bad(format!("size mismatch in {name}")));
        }
        if crc32fast::hash(&data) != e.crc32 {
            return Err(bad(format!("CRC mismatch in {name}")));
        }
        Ok(data)
    }

    /// Inflate a deflated entry starting at `comp_offset` inside its data
    /// stream with a fresh decoder — valid only at a KXSI sync point.
    pub fn inflate_from(&mut self, name: &str, comp_offset: u64) -> Result<Vec<u8>> {
        let (size, limit) = self
            .entry(name)
            .map(|e| (e.compressed_size, e.uncompressed_size))
            .ok_or_else(|| bad(format!("no entry {name}")))?;
        if comp_offset >= size {
            return Err(bad("offset outside the entry"));
        }
        let off = self.data_offset(name)?;
        self.inner.seek(SeekFrom::Start(off + comp_offset))?;
        let mut out = Vec::new();
        DeflateDecoder::new((&mut self.inner).take(size - comp_offset))
            .take(limit)
            .read_to_end(&mut out)?;
        Ok(out)
    }

    /// The KXSI sidecar, decoded and validated.
    ///
    /// * `Ok(None)` — the workbook is not born-indexed, or the index is
    ///   **stale** (a sheet was rewritten by another program: its live CRC no
    ///   longer matches, or an offset points past the entry). Fall back to a
    ///   sequential scan.
    /// * `Err(_)` — the sidecar is present but corrupt or crafted.
    pub fn index(&mut self) -> Result<Option<Index>> {
        if self.entry(ENTRY_PATH).is_none() {
            return Ok(None);
        }
        let payload = self.read_entry(ENTRY_PATH)?;
        let index = Index::decode(&payload)?;
        for s in &index.sheets {
            let Some(live) = self.entry(&s.entry) else {
                return Ok(None);
            };
            if live.crc32 != s.sheet_crc32
                || s.sync_points
                    .iter()
                    .any(|p| p.comp_offset >= live.compressed_size)
            {
                return Ok(None);
            }
        }
        Ok(Some(index))
    }

    /// Give back the underlying reader.
    pub fn into_inner(self) -> R {
        self.inner
    }
}
