//! KXSI — the born-indexed random-access sidecar (`xl/_kxs/index.bin`).
//!
//! The binary format is specified language-independently in `SPEC.md`
//! (document 1.8.1, format version 2). This module implements the header,
//! the core body, and the `STAT` and `SCRC` sections; every other TLV
//! section is skipped by tag, as the spec requires, and reported in
//! [`Index::unknown_sections`].

use crate::error::{Error, Result};

/// ZIP entry path of the sidecar.
pub const ENTRY_PATH: &str = "xl/_kxs/index.bin";
/// The `version` header byte this implementation reads and writes.
pub const FORMAT_VERSION: u8 = 2;
const MAGIC: &[u8; 4] = b"KXSI";
const HEADER_LEN: usize = 16;
/// Decoder sanity bound on `sheet_count` (SPEC §7).
pub const MAX_SHEETS: usize = 1024;
/// Decoder sanity bound on `entry_path_len` (SPEC §7).
pub const MAX_PATH_LEN: usize = 256;
const SORTED_ASC: u8 = 0x01;
const SORTED_DESC: u8 = 0x02;

/// A resume marker inside a sheet's deflate stream (SPEC §3.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SyncPoint {
    /// First row (1-based, header included) a fresh inflate at `comp_offset` yields.
    pub row: u64,
    /// Offset into the entry's compressed data stream.
    pub comp_offset: u64,
    /// Offset into the entry's uncompressed bytes.
    pub uncomp_offset: u64,
}

/// One `STAT` block (SPEC §4.1).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BlockStats {
    pub min: f64,
    pub max: f64,
    pub sum: f64,
    /// Numeric values folded into min/max/sum.
    pub count: u32,
    /// Empty + non-numeric values.
    pub other: u32,
}

impl BlockStats {
    pub(crate) const EMPTY: BlockStats = BlockStats {
        min: 0.0,
        max: 0.0,
        sum: 0.0,
        count: 0,
        other: 0,
    };
}

/// Per-column `STAT` record of one sheet.
#[derive(Debug, Clone, PartialEq)]
pub struct ColumnStats {
    /// 1-based column index.
    pub column: u16,
    pub sorted_asc: bool,
    pub sorted_desc: bool,
    /// `sync_points.len() + 1` blocks.
    pub blocks: Vec<BlockStats>,
}

/// Index record for one worksheet.
#[derive(Debug, Clone, PartialEq)]
pub struct SheetIndex {
    /// ZIP entry name, e.g. `xl/worksheets/sheet1.xml`.
    pub entry: String,
    /// Rows including the header row.
    pub total_rows: u32,
    /// CRC-32 of the sheet entry's uncompressed bytes.
    pub sheet_crc32: u32,
    pub sync_points: Vec<SyncPoint>,
    /// `SCRC`: running CRC-32 of the uncompressed prefix before each sync point.
    pub sync_point_crcs: Option<Vec<u32>>,
    /// `STAT` columns (empty when the section is absent or tracks nothing here).
    pub column_stats: Vec<ColumnStats>,
}

impl SheetIndex {
    /// The sync point to resume from to reach `row` (1-based): the last one
    /// whose `row` is ≤ the target, or `None` to start from the top.
    pub fn seek_point(&self, row: u64) -> Option<SyncPoint> {
        let i = self.sync_points.partition_point(|p| p.row <= row);
        i.checked_sub(1).map(|i| self.sync_points[i])
    }
}

/// A decoded (or to-be-encoded) KXSI payload.
#[derive(Debug, Clone, PartialEq)]
pub struct Index {
    pub sync_period: u32,
    /// In workbook order.
    pub sheets: Vec<SheetIndex>,
    /// Whether a `STAT` section is present / should be written.
    pub has_stats: bool,
    /// Tags of sections this implementation skipped (`TDIG`, `CHLL`, …).
    pub unknown_sections: Vec<[u8; 4]>,
}

impl Index {
    /// The record for a sheet entry.
    pub fn sheet(&self, entry: &str) -> Option<&SheetIndex> {
        self.sheets.iter().find(|s| s.entry == entry)
    }

    /// Serialize to the binary payload (header + core + `STAT` + `SCRC`).
    pub fn encode(&self) -> Vec<u8> {
        let mut body = Vec::new();
        for s in &self.sheets {
            body.extend_from_slice(&(s.entry.len() as u16).to_le_bytes());
            body.extend_from_slice(s.entry.as_bytes());
            body.extend_from_slice(&s.total_rows.to_le_bytes());
            body.extend_from_slice(&s.sheet_crc32.to_le_bytes());
            body.extend_from_slice(&(s.sync_points.len() as u32).to_le_bytes());
            for p in &s.sync_points {
                body.extend_from_slice(&p.row.to_le_bytes());
                body.extend_from_slice(&p.comp_offset.to_le_bytes());
                body.extend_from_slice(&p.uncomp_offset.to_le_bytes());
            }
        }
        if self.has_stats {
            let mut stat = Vec::new();
            for s in &self.sheets {
                stat.extend_from_slice(&(s.column_stats.len() as u16).to_le_bytes());
                for c in &s.column_stats {
                    let flags = if c.sorted_asc { SORTED_ASC } else { 0 }
                        | if c.sorted_desc { SORTED_DESC } else { 0 };
                    stat.extend_from_slice(&c.column.to_le_bytes());
                    stat.push(flags);
                    stat.extend_from_slice(&(c.blocks.len() as u32).to_le_bytes());
                    for b in &c.blocks {
                        stat.extend_from_slice(&b.min.to_le_bytes());
                        stat.extend_from_slice(&b.max.to_le_bytes());
                        stat.extend_from_slice(&b.sum.to_le_bytes());
                        stat.extend_from_slice(&b.count.to_le_bytes());
                        stat.extend_from_slice(&b.other.to_le_bytes());
                    }
                }
            }
            push_section(&mut body, b"STAT", &stat);
        }
        if self.sheets.iter().any(|s| s.sync_point_crcs.is_some()) {
            let mut scrc = Vec::new();
            for s in &self.sheets {
                let crcs = s.sync_point_crcs.as_deref().unwrap_or(&[]);
                scrc.extend_from_slice(&(crcs.len() as u32).to_le_bytes());
                for c in crcs {
                    scrc.extend_from_slice(&c.to_le_bytes());
                }
            }
            push_section(&mut body, b"SCRC", &scrc);
        }
        let mut out = Vec::with_capacity(HEADER_LEN + body.len());
        out.extend_from_slice(MAGIC);
        out.push(FORMAT_VERSION);
        out.push(0);
        out.extend_from_slice(&(self.sheets.len() as u16).to_le_bytes());
        out.extend_from_slice(&self.sync_period.to_le_bytes());
        out.extend_from_slice(&crc32fast::hash(&body).to_le_bytes());
        out.extend_from_slice(&body);
        out
    }

    /// Parse and validate a payload against the structural invariants of
    /// SPEC §6 (checks 1–13). Unknown TLV sections are skipped.
    pub fn decode(payload: &[u8]) -> Result<Index> {
        let bad = |m: &str| Error::InvalidIndex(m.to_owned());
        if payload.len() < HEADER_LEN || &payload[0..4] != MAGIC {
            return Err(bad("missing KXSI magic"));
        }
        if payload[4] != FORMAT_VERSION {
            return Err(Error::InvalidIndex(format!(
                "unsupported version {}",
                payload[4]
            )));
        }
        if payload[5] != 0 {
            return Err(Error::InvalidIndex(format!(
                "unknown must-understand flags 0x{:02x}",
                payload[5]
            )));
        }
        let sheet_count = u16::from_le_bytes([payload[6], payload[7]]) as usize;
        let sync_period = u32::from_le_bytes(payload[8..12].try_into().unwrap());
        let crc = u32::from_le_bytes(payload[12..16].try_into().unwrap());
        let body = &payload[HEADER_LEN..];
        if crc32fast::hash(body) != crc {
            return Err(bad("payload CRC-32 mismatch"));
        }
        if sync_period == 0 {
            return Err(bad("sync_period must be > 0"));
        }
        if sheet_count > MAX_SHEETS {
            return Err(Error::InvalidIndex(format!(
                "sheet_count {sheet_count} exceeds {MAX_SHEETS}"
            )));
        }

        let mut r = Cursor { buf: body, pos: 0 };
        let mut sheets = Vec::with_capacity(sheet_count);
        for _ in 0..sheet_count {
            let path_len = r.u16()? as usize;
            if path_len == 0 || path_len > MAX_PATH_LEN {
                return Err(Error::InvalidIndex(format!(
                    "entry_path_len {path_len} out of range"
                )));
            }
            let entry = std::str::from_utf8(r.take(path_len)?)
                .map_err(|_| bad("entry path is not UTF-8"))?
                .to_owned();
            if sheets.iter().any(|s: &SheetIndex| s.entry == entry) {
                return Err(Error::InvalidIndex(format!("duplicate entry path {entry}")));
            }
            let total_rows = r.u32()?;
            let sheet_crc32 = r.u32()?;
            let sync_count = r.u32()? as usize;
            if sync_count.checked_mul(24).is_none_or(|n| n > r.remaining()) {
                return Err(bad("sync point array overruns the payload"));
            }
            let mut sync_points = Vec::with_capacity(sync_count);
            for _ in 0..sync_count {
                let p = SyncPoint {
                    row: r.u64()?,
                    comp_offset: r.u64()?,
                    uncomp_offset: r.u64()?,
                };
                if let Some(prev) = sync_points.last() {
                    let prev: &SyncPoint = prev;
                    if p.row <= prev.row
                        || p.comp_offset <= prev.comp_offset
                        || p.uncomp_offset <= prev.uncomp_offset
                    {
                        return Err(Error::InvalidIndex(format!(
                            "sync points of {entry} are not strictly increasing"
                        )));
                    }
                }
                if p.row > total_rows as u64 + 1 {
                    return Err(Error::InvalidIndex(format!(
                        "sync point row {} beyond total_rows + 1 in {entry}",
                        p.row
                    )));
                }
                sync_points.push(p);
            }
            sheets.push(SheetIndex {
                entry,
                total_rows,
                sheet_crc32,
                sync_points,
                sync_point_crcs: None,
                column_stats: Vec::new(),
            });
        }

        let mut index = Index {
            sync_period,
            sheets,
            has_stats: false,
            unknown_sections: Vec::new(),
        };
        while r.remaining() >= 8 {
            let tag: [u8; 4] = r.take(4)?.try_into().unwrap();
            let len = r.u32()? as usize;
            if len > r.remaining() {
                return Err(Error::InvalidIndex(format!(
                    "section {} overruns the payload",
                    String::from_utf8_lossy(&tag)
                )));
            }
            let section = r.take(len)?;
            match &tag {
                b"STAT" => index.decode_stat(section)?,
                b"SCRC" => index.decode_scrc(section)?,
                _ => index.unknown_sections.push(tag),
            }
        }
        Ok(index)
    }

    fn decode_stat(&mut self, section: &[u8]) -> Result<()> {
        let mut r = Cursor {
            buf: section,
            pos: 0,
        };
        for s in &mut self.sheets {
            let n = r.u16()? as usize;
            let mut cols = Vec::with_capacity(n.min(r.remaining() / 7));
            for _ in 0..n {
                let column = r.u16()?;
                let flags = r.u8()?;
                let block_count = r.u32()? as usize;
                if column == 0 {
                    return Err(Error::InvalidIndex("STAT column must be >= 1".into()));
                }
                if block_count != s.sync_points.len() + 1 {
                    return Err(Error::InvalidIndex(format!(
                        "STAT block_count {block_count} != sync_count + 1 for {}",
                        s.entry
                    )));
                }
                if block_count
                    .checked_mul(32)
                    .is_none_or(|b| b > r.remaining())
                {
                    return Err(Error::InvalidIndex(
                        "STAT blocks overrun the section".into(),
                    ));
                }
                let mut blocks = Vec::with_capacity(block_count);
                for _ in 0..block_count {
                    blocks.push(BlockStats {
                        min: r.f64()?,
                        max: r.f64()?,
                        sum: r.f64()?,
                        count: r.u32()?,
                        other: r.u32()?,
                    });
                }
                cols.push(ColumnStats {
                    column,
                    sorted_asc: flags & SORTED_ASC != 0,
                    sorted_desc: flags & SORTED_DESC != 0,
                    blocks,
                });
            }
            s.column_stats = cols;
        }
        self.has_stats = true;
        Ok(())
    }

    fn decode_scrc(&mut self, section: &[u8]) -> Result<()> {
        let mut r = Cursor {
            buf: section,
            pos: 0,
        };
        for s in &mut self.sheets {
            let count = r.u32()? as usize;
            if count != s.sync_points.len() {
                return Err(Error::InvalidIndex(format!(
                    "SCRC count {count} != sync_count for {}",
                    s.entry
                )));
            }
            let mut crcs = Vec::with_capacity(count);
            for _ in 0..count {
                crcs.push(r.u32()?);
            }
            s.sync_point_crcs = Some(crcs);
        }
        Ok(())
    }
}

fn push_section(body: &mut Vec<u8>, tag: &[u8; 4], payload: &[u8]) {
    body.extend_from_slice(tag);
    body.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    body.extend_from_slice(payload);
}

struct Cursor<'a> {
    buf: &'a [u8],
    pos: usize,
}

impl<'a> Cursor<'a> {
    fn remaining(&self) -> usize {
        self.buf.len() - self.pos
    }
    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        if n > self.remaining() {
            return Err(Error::InvalidIndex(
                "read past the end of the payload".into(),
            ));
        }
        let s = &self.buf[self.pos..self.pos + n];
        self.pos += n;
        Ok(s)
    }
    fn u8(&mut self) -> Result<u8> {
        Ok(self.take(1)?[0])
    }
    fn u16(&mut self) -> Result<u16> {
        Ok(u16::from_le_bytes(self.take(2)?.try_into().unwrap()))
    }
    fn u32(&mut self) -> Result<u32> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    fn u64(&mut self) -> Result<u64> {
        Ok(u64::from_le_bytes(self.take(8)?.try_into().unwrap()))
    }
    fn f64(&mut self) -> Result<f64> {
        Ok(f64::from_le_bytes(self.take(8)?.try_into().unwrap()))
    }
}
