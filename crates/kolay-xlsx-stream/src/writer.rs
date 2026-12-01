//! The streaming XLSX writer.

use std::collections::{BTreeMap, HashMap};
use std::io::Write;

use crate::cell::{
    Cell, PhpNumber, php_numeric, preserve_numeric_string, push_float, push_float_php14,
};
use crate::error::{Error, Result};
use crate::index::{BlockStats, ColumnStats, ENTRY_PATH, Index, SheetIndex, SyncPoint};
use crate::style::{STYLE_DATETIME, Style, StyleId, StyleRegistry, min_width_for_format};
use crate::xml::{column_letters, escape, needs_preserve, push_escaped};
use crate::zip::{self, CentralEntry, Deflater, Flush, ZIP32_MAX, ZIP32_MAX_ENTRIES};

/// Excel's hard row limit per sheet.
pub const MAX_ROWS_PER_SHEET: u32 = 1_048_576;
/// Rows per sheet before the writer rolls over to a continuation sheet
/// (header included), matching the PHP package.
pub const ROWS_PER_SHEET: u32 = 1_048_575;
/// Excel's column limit (`XFD`).
pub const MAX_COLUMNS: usize = 16_384;
/// Default cap on distinct shared strings before falling back to inline strings.
pub const DEFAULT_MAX_SHARED_STRINGS: usize = 500_000;

/// What [`XlsxWriter::finish`] reports.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Summary {
    /// Total bytes written to the sink.
    pub bytes: u64,
    /// Data rows written (headers excluded).
    pub rows: u64,
    /// Worksheets in the workbook.
    pub sheets: usize,
}

#[derive(Debug, Clone)]
struct SheetInfo {
    index: u32,
    name: String,
    filename: String,
}

struct SharedStrings {
    map: HashMap<Box<str>, u32>,
    max_unique: usize,
    references: u64,
}

#[derive(Clone, Copy)]
struct SortTrack {
    asc: bool,
    desc: bool,
    prev: Option<f64>,
}

type ProgressFn = Box<dyn FnMut(u64, u64) + Send>;

/// A constant-memory XLSX writer over any [`std::io::Write`].
///
/// Nothing is buffered beyond one batch of rows (`buffer_flush_interval`,
/// default 1000) and the deflate window; there is no temp file and the sink
/// is never seeked, so it can be a socket, an HTTP body, an S3 multipart
/// upload or a `Vec<u8>` that you drain as you go (see
/// [`stream`](crate::stream) for the async adapter).
///
/// ```
/// use kolay_xlsx_stream::{XlsxWriter, Style, row};
///
/// let mut w = XlsxWriter::new(Vec::new());
/// w.set_header_style(Style::new().bold().fill("#DDEBF7"))?;
/// w.set_column_format(3, "currency_try")?;
/// w.start(["id", "name", "salary"])?;
/// w.write_row(row![1, "Ada", 1200.5])?;
/// w.write_row(row![2, "Grace", 990])?;
/// let summary = w.finish()?;
/// assert_eq!(summary.rows, 2);
/// let bytes = w.into_inner();
/// assert_eq!(&bytes[..2], b"PK");
/// # Ok::<(), kolay_xlsx_stream::Error>(())
/// ```
pub struct XlsxWriter<W: Write> {
    sink: W,
    offset: u64,
    failed: bool,

    // settings
    level: u32,
    compact: bool,
    flush_interval: usize,
    numeric_strings: bool,
    timestamp: Option<i64>,
    index_every: Option<u32>,
    stats_columns: Vec<u16>,
    shared: Option<SharedStrings>,
    progress: Option<(ProgressFn, u64)>,

    // styles & layout
    styles: StyleRegistry,
    header_style: Option<u32>,
    column_styles: BTreeMap<u32, u32>,
    column_format_names: BTreeMap<u32, String>,
    merge_cache: HashMap<(u32, u32), u32>,
    freeze_rows: u32,
    freeze_cols: u32,
    autofilter: bool,
    column_widths: BTreeMap<u32, f64>,
    auto_width: bool,

    // workbook state
    started: bool,
    closed: bool,
    columns: Vec<String>,
    sheets: Vec<SheetInfo>,
    sheet_index: u32,
    next_sheet_name: Option<String>,
    central: Vec<CentralEntry>,
    total_rows: u64,

    // current sheet stream
    sheet_open: bool,
    deflater: Option<Deflater>,
    crc: crc32fast::Hasher,
    sheet_uncomp: u64,
    sheet_comp: u64,
    sheet_offset: u64,
    /// Taken once when the sheet opens: the local header and the central
    /// directory must carry the same time (strict readers reject a mismatch).
    sheet_dos_time: (u16, u16),
    sheet_row: u32,
    row_buf: String,
    row_buf_count: usize,
    rows_since_sync: usize,
    letters: Vec<String>,
    scratch: Vec<Cell>,

    // KXSI accumulators
    cur_sync: Vec<SyncPoint>,
    cur_crcs: Vec<u32>,
    stats_accum: Vec<BlockStats>,
    stats_sorted: Vec<SortTrack>,
    cur_blocks: Vec<Vec<BlockStats>>,
    finished_index: Vec<SheetIndex>,
}

impl<W: Write> XlsxWriter<W> {
    /// A writer with the defaults: deflate level 5, flush every 1000 rows,
    /// inline strings, classic (`r="A1"`) cell references, no index.
    pub fn new(sink: W) -> Self {
        Self {
            sink,
            offset: 0,
            failed: false,
            level: 5,
            compact: false,
            flush_interval: 1000,
            numeric_strings: false,
            timestamp: None,
            index_every: None,
            stats_columns: Vec::new(),
            shared: None,
            progress: None,
            styles: StyleRegistry::new(),
            header_style: None,
            column_styles: BTreeMap::new(),
            column_format_names: BTreeMap::new(),
            merge_cache: HashMap::new(),
            freeze_rows: 0,
            freeze_cols: 0,
            autofilter: false,
            column_widths: BTreeMap::new(),
            auto_width: false,
            started: false,
            closed: false,
            columns: Vec::new(),
            sheets: Vec::new(),
            sheet_index: 0,
            next_sheet_name: None,
            central: Vec::new(),
            total_rows: 0,
            sheet_open: false,
            deflater: None,
            crc: crc32fast::Hasher::new(),
            sheet_uncomp: 0,
            sheet_comp: 0,
            sheet_offset: 0,
            sheet_dos_time: (0, 0),
            sheet_row: 0,
            row_buf: String::with_capacity(64 * 1024),
            row_buf_count: 0,
            rows_since_sync: 0,
            letters: Vec::new(),
            scratch: Vec::new(),
            cur_sync: Vec::new(),
            cur_crcs: Vec::new(),
            stats_accum: Vec::new(),
            stats_sorted: Vec::new(),
            cur_blocks: Vec::new(),
            finished_index: Vec::new(),
        }
    }

    // ─── configuration ────────────────────────────────────────────────────

    fn ensure_open(&self) -> Result<()> {
        if self.closed || self.failed {
            Err(Error::Closed)
        } else {
            Ok(())
        }
    }

    fn ensure_not_started(&self) -> Result<()> {
        self.ensure_open()?;
        if self.started {
            Err(Error::AlreadyStarted)
        } else {
            Ok(())
        }
    }

    /// Deflate level 1–9 (default 5: within ~0.2 % of level 6's size, ~20 % faster).
    pub fn compression_level(&mut self, level: u32) -> Result<&mut Self> {
        self.ensure_open()?;
        if !(1..=9).contains(&level) {
            return Err(Error::InvalidOption(format!(
                "compression level must be 1-9, got {level}"
            )));
        }
        self.level = level;
        Ok(self)
    }

    /// Rows buffered before they are compressed and handed to the sink
    /// (default 1000). Lower = more responsive streaming, higher = slightly
    /// better compression.
    pub fn buffer_flush_interval(&mut self, rows: usize) -> Result<&mut Self> {
        self.ensure_open()?;
        if rows == 0 {
            return Err(Error::InvalidOption(
                "buffer flush interval must be at least 1".into(),
            ));
        }
        self.flush_interval = rows;
        Ok(self)
    }

    /// Compact output: omit the optional `r` attributes on rows and cells.
    /// Roughly halves the compressed sheet size; Excel, LibreOffice, Numbers,
    /// calamine, PhpSpreadsheet and OpenSpout all read it. Must be set before
    /// [`start`](Self::start).
    pub fn compact(&mut self, enabled: bool) -> Result<&mut Self> {
        self.ensure_not_started()?;
        self.compact = enabled;
        Ok(self)
    }

    /// Born-indexed output: write the KXSI sidecar (`xl/_kxs/index.bin`) with
    /// a sync point roughly every `every` rows, so an index-aware reader gets
    /// O(1) row counts and O(sync period) random row access. Other readers
    /// ignore the part. Must be set before [`start`](Self::start).
    pub fn with_random_access_index(&mut self, every: u32) -> Result<&mut Self> {
        self.ensure_not_started()?;
        if every == 0 {
            return Err(Error::InvalidOption(
                "index sync period must be at least 1".into(),
            ));
        }
        self.index_every = Some(every);
        Ok(self)
    }

    /// Track per-block min/max/sum/count zone maps (`STAT`) for these
    /// 1-based columns. Enables the index (every 10,000 rows) if it is not
    /// already on. Must be set before [`start`](Self::start).
    pub fn with_column_stats(
        &mut self,
        columns: impl IntoIterator<Item = u16>,
    ) -> Result<&mut Self> {
        self.ensure_not_started()?;
        let mut cols: Vec<u16> = Vec::new();
        for c in columns {
            if c == 0 {
                return Err(Error::InvalidOption(
                    "stats column indexes are 1-based".into(),
                ));
            }
            if !cols.contains(&c) {
                cols.push(c);
            }
        }
        self.stats_columns = cols;
        if self.index_every.is_none() {
            self.index_every = Some(10_000);
        }
        Ok(self)
    }

    /// Write repeated text once to `xl/sharedStrings.xml` and reference it by
    /// index. Memory grows with the number of *distinct* strings, capped at
    /// `max_unique`; past the cap new strings are written inline, so a column
    /// of unique free text costs file size, never unbounded memory. Must be
    /// set before [`start`](Self::start).
    pub fn shared_strings(&mut self, max_unique: usize) -> Result<&mut Self> {
        self.ensure_not_started()?;
        self.shared = Some(SharedStrings {
            map: HashMap::new(),
            max_unique,
            references: 0,
        });
        Ok(self)
    }

    /// Treat numeric-looking [`Cell::String`] values the way the PHP package
    /// does (`"42"` → number, `"0123"`/`"+90…"`/16+ digit ids stay text).
    /// Off by default: in Rust a `String` is text.
    pub fn numeric_strings(&mut self, enabled: bool) -> Result<&mut Self> {
        self.ensure_open()?;
        self.numeric_strings = enabled;
        Ok(self)
    }

    /// Fix the ZIP entry timestamps (Unix seconds, UTC) for reproducible output.
    pub fn timestamp(&mut self, unix_secs: i64) -> Result<&mut Self> {
        self.ensure_open()?;
        self.timestamp = Some(unix_secs);
        Ok(self)
    }

    /// Call `callback(rows_written, bytes_written)` every `every_rows` rows.
    pub fn on_progress(
        &mut self,
        every_rows: u64,
        callback: impl FnMut(u64, u64) + Send + 'static,
    ) -> Result<&mut Self> {
        self.ensure_open()?;
        if every_rows == 0 {
            return Err(Error::InvalidOption(
                "progress interval must be at least 1".into(),
            ));
        }
        self.progress = Some((Box::new(callback), every_rows));
        Ok(self)
    }

    /// Name of the first sheet (default `"Report"`). Use
    /// [`new_sheet`](Self::new_sheet) for later sheets.
    pub fn sheet_name(&mut self, name: impl Into<String>) -> Result<&mut Self> {
        self.ensure_not_started()?;
        self.next_sheet_name = Some(name.into());
        Ok(self)
    }

    /// Style the header row of the next sheet(s).
    pub fn set_header_style(&mut self, style: Style) -> Result<&mut Self> {
        self.ensure_open()?;
        self.header_style = Some(self.styles.register_style(&style)?);
        Ok(self)
    }

    /// Register a font/fill to stamp over whole data rows with
    /// [`write_styled_row`](Self::write_styled_row).
    pub fn register_row_style(&mut self, style: Style) -> Result<StyleId> {
        self.ensure_open()?;
        Ok(StyleId(self.styles.register_style(&style)?))
    }

    /// Number format for a 1-based column: a preset (`"date"`, `"datetime"`,
    /// `"datetime_iso"`, `"time"`, `"integer"`, `"decimal"`, `"percent"`,
    /// `"currency_try"`, `"currency_usd"`, `"currency_eur"`, `"currency_gbp"`)
    /// or a raw Excel format code such as `"#,##0.000"`.
    pub fn set_column_format(&mut self, column: u32, format: &str) -> Result<&mut Self> {
        self.column_format(column, format, false)
    }

    /// Like [`set_column_format`](Self::set_column_format) but never
    /// interprets `code` as a preset name.
    pub fn set_column_format_raw(&mut self, column: u32, code: &str) -> Result<&mut Self> {
        self.column_format(column, code, true)
    }

    fn column_format(&mut self, column: u32, format: &str, raw: bool) -> Result<&mut Self> {
        self.ensure_open()?;
        if column == 0 {
            return Err(Error::InvalidOption("column index must be >= 1".into()));
        }
        let id = self.styles.register_column_format(format, raw)?;
        self.column_styles.insert(column, id);
        self.column_format_names.insert(column, format.to_owned());
        Ok(self)
    }

    /// One of Excel's built-in number formats (`numFmtId` 0–49), e.g. 14 for
    /// the locale's short date.
    pub fn set_column_builtin_format(&mut self, column: u32, num_fmt_id: u32) -> Result<&mut Self> {
        self.ensure_open()?;
        if column == 0 {
            return Err(Error::InvalidOption("column index must be >= 1".into()));
        }
        if num_fmt_id > 49 {
            return Err(Error::InvalidOption(format!(
                "built-in numFmtId must be 0-49, got {num_fmt_id}"
            )));
        }
        let id = self.styles.register_builtin_num_fmt(num_fmt_id);
        self.column_styles.insert(column, id);
        self.column_format_names
            .insert(column, format!("builtin:{num_fmt_id}"));
        Ok(self)
    }

    /// Drop every column format and explicit width (e.g. before a sheet with a different layout).
    pub fn clear_column_formats(&mut self) -> Result<&mut Self> {
        self.ensure_open()?;
        self.column_styles.clear();
        self.column_format_names.clear();
        self.column_widths.clear();
        Ok(self)
    }

    /// Explicit widths (in characters) keyed by 1-based column.
    pub fn set_column_widths(
        &mut self,
        widths: impl IntoIterator<Item = (u32, f64)>,
    ) -> Result<&mut Self> {
        self.ensure_open()?;
        for (col, w) in widths {
            if col == 0 || !(w > 0.0 && w <= 255.0) {
                return Err(Error::InvalidOption(format!(
                    "invalid width {w} for column {col}"
                )));
            }
            self.column_widths.insert(col, w);
        }
        Ok(self)
    }

    /// Size unset columns from their header and number format:
    /// `max(8, header_len + 2, format_min)`.
    pub fn auto_column_width(&mut self, enabled: bool) -> Result<&mut Self> {
        self.ensure_open()?;
        self.auto_width = enabled;
        Ok(self)
    }

    /// Keep the header row visible while scrolling.
    pub fn freeze_first_row(&mut self) -> Result<&mut Self> {
        self.freeze_panes(1, 0)
    }

    /// Freeze the top `rows` rows and the left `columns` columns.
    pub fn freeze_panes(&mut self, rows: u32, columns: u32) -> Result<&mut Self> {
        self.ensure_open()?;
        self.freeze_rows = rows;
        self.freeze_cols = columns;
        Ok(self)
    }

    /// Add an AutoFilter over the header and data range.
    pub fn auto_filter(&mut self, enabled: bool) -> Result<&mut Self> {
        self.ensure_open()?;
        self.autofilter = enabled;
        Ok(self)
    }

    // ─── writing ──────────────────────────────────────────────────────────

    /// Begin the workbook with the header row of the first sheet. Pass an
    /// empty iterator for a sheet without a header.
    pub fn start<I, S>(&mut self, headers: I) -> Result<()>
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.ensure_not_started()?;
        let headers: Vec<String> = headers.into_iter().map(Into::into).collect();
        if headers.len() > MAX_COLUMNS {
            return Err(Error::TooManyColumns {
                count: headers.len(),
                max: MAX_COLUMNS,
            });
        }
        self.columns = headers;
        self.started = true;
        self.write_static_file(
            "_rels/.rels",
            concat!(
                "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n",
                "<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\n",
                "    <Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument\" Target=\"xl/workbook.xml\"/>\n",
                "</Relationships>"
            ),
        )
    }

    /// Append one row.
    pub fn write_row<I, C>(&mut self, row: I) -> Result<()>
    where
        I: IntoIterator<Item = C>,
        C: Into<Cell>,
    {
        self.write_row_inner(row, None)
    }

    /// Append one row with a registered style stamped over every cell
    /// (column number formats still win their cells).
    pub fn write_styled_row<I, C>(&mut self, row: I, style: StyleId) -> Result<()>
    where
        I: IntoIterator<Item = C>,
        C: Into<Cell>,
    {
        self.write_row_inner(row, Some(style.0))
    }

    /// Append many rows.
    pub fn write_rows<R, I, C>(&mut self, rows: R) -> Result<()>
    where
        R: IntoIterator<Item = I>,
        I: IntoIterator<Item = C>,
        C: Into<Cell>,
    {
        for row in rows {
            self.write_row(row)?;
        }
        Ok(())
    }

    fn write_row_inner<I, C>(&mut self, row: I, style: Option<u32>) -> Result<()>
    where
        I: IntoIterator<Item = C>,
        C: Into<Cell>,
    {
        self.ensure_open()?;
        if !self.started {
            return Err(Error::NotStarted);
        }
        let mut cells = std::mem::take(&mut self.scratch);
        cells.clear();
        cells.extend(row.into_iter().map(Into::into));
        if cells.len() > MAX_COLUMNS {
            let count = cells.len();
            self.scratch = cells;
            return Err(Error::TooManyColumns {
                count,
                max: MAX_COLUMNS,
            });
        }
        let r = self.write_cells(&cells, style);
        self.scratch = cells;
        r
    }

    fn write_cells(&mut self, cells: &[Cell], style: Option<u32>) -> Result<()> {
        if !self.sheet_open || self.sheet_row >= ROWS_PER_SHEET {
            self.roll_sheet()?;
        }
        self.sheet_row += 1;
        self.total_rows += 1;
        if !self.stats_columns.is_empty() {
            self.accumulate_stats(cells, true);
        }
        self.build_row(cells, style);
        self.row_buf_count += 1;
        if self.row_buf_count >= self.flush_interval {
            self.flush_row_buffer(false)?;
        }
        if let Some((cb, every)) = &mut self.progress {
            if self.total_rows % *every == 0 {
                cb(self.total_rows, self.offset);
            }
        }
        Ok(())
    }

    /// Finish the current sheet and continue on a new one called `name`,
    /// optionally with a different header row.
    pub fn new_sheet<I, S>(&mut self, name: impl Into<String>, headers: Option<I>) -> Result<()>
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.ensure_open()?;
        if !self.started {
            return Err(Error::NotStarted);
        }
        let name = name.into();
        if name.is_empty() {
            return Err(Error::InvalidOption("sheet name cannot be empty".into()));
        }
        let headers: Option<Vec<String>> = headers.map(|h| h.into_iter().map(Into::into).collect());
        if let Some(h) = &headers {
            if h.len() > MAX_COLUMNS {
                return Err(Error::TooManyColumns {
                    count: h.len(),
                    max: MAX_COLUMNS,
                });
            }
        }
        if self.sheet_open {
            self.flush_row_buffer(false)?;
            self.finish_current_sheet()?;
        }
        if let Some(h) = headers {
            self.columns = h;
        }
        self.next_sheet_name = Some(name);
        self.sheet_index += 1;
        self.start_new_sheet()
    }

    /// Write the remaining parts and the central directory, then flush the
    /// sink, so a `BufWriter<File>` is complete on disk as soon as this
    /// returns and a flush error is reported here instead of being lost in a
    /// `Drop`. The sink is not closed; get it back with
    /// [`into_inner`](Self::into_inner).
    pub fn finish(&mut self) -> Result<Summary> {
        self.ensure_open()?;
        if !self.started {
            return Err(Error::NotStarted);
        }
        if !self.sheet_open && self.sheets.is_empty() {
            // Header-only (or completely empty) export: still a valid workbook.
            self.sheet_index += 1;
            self.start_new_sheet()?;
        }
        if self.sheet_open {
            self.flush_row_buffer(false)?;
            self.finish_current_sheet()?;
        }

        let styles = self.styles.to_xml();
        self.write_static_file("xl/styles.xml", &styles)?;
        if self.shared.is_some() {
            let sst = self.shared_strings_xml();
            self.write_static_file("xl/sharedStrings.xml", &sst)?;
        }
        if let Some(every) = self.index_every {
            let index = Index {
                sync_period: every,
                sheets: std::mem::take(&mut self.finished_index),
                has_stats: !self.stats_columns.is_empty(),
                unknown_sections: Vec::new(),
            };
            self.write_static_bytes(ENTRY_PATH, &index.encode())?;
        }
        let rels = self.workbook_rels_xml();
        self.write_static_file("xl/_rels/workbook.xml.rels", &rels)?;
        let wb = self.workbook_xml();
        self.write_static_file("xl/workbook.xml", &wb)?;
        let ct = self.content_types_xml();
        self.write_static_file("[Content_Types].xml", &ct)?;

        if self.central.len() > ZIP32_MAX_ENTRIES {
            return Err(Error::Zip32Limit(format!(
                "{} entries exceed 65535",
                self.central.len()
            )));
        }
        self.assert_zip32(self.offset, "central directory start offset")?;
        let cd = zip::central_directory(&self.central, self.offset);
        self.emit(&cd)?;
        if let Err(e) = self.sink.flush() {
            self.failed = true;
            return Err(e.into());
        }
        self.closed = true;
        Ok(Summary {
            bytes: self.offset,
            rows: self.total_rows,
            sheets: self.sheets.len(),
        })
    }

    /// Bytes written to the sink so far.
    pub fn bytes_written(&self) -> u64 {
        self.offset
    }

    /// Data rows written so far.
    pub fn rows_written(&self) -> u64 {
        self.total_rows
    }

    /// The sink.
    pub fn get_ref(&self) -> &W {
        &self.sink
    }

    /// The sink, mutably — e.g. to drain a `Vec<u8>` between rows. Do not
    /// write to it yourself.
    pub fn get_mut(&mut self) -> &mut W {
        &mut self.sink
    }

    /// Give back the sink.
    pub fn into_inner(self) -> W {
        self.sink
    }

    // ─── internals: sheets ────────────────────────────────────────────────

    fn now(&self) -> i64 {
        self.timestamp.unwrap_or_else(|| {
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs() as i64)
                .unwrap_or(0)
        })
    }

    fn emit(&mut self, bytes: &[u8]) -> Result<()> {
        if let Err(e) = self.sink.write_all(bytes) {
            self.failed = true;
            return Err(e.into());
        }
        self.offset += bytes.len() as u64;
        Ok(())
    }

    fn assert_zip32(&self, value: u64, what: &str) -> Result<()> {
        if value > ZIP32_MAX {
            return Err(Error::Zip32Limit(format!(
                "{what} would be {:.1} MB, beyond the 4 GB ZIP32 limit",
                value as f64 / 1024.0 / 1024.0
            )));
        }
        Ok(())
    }

    fn roll_sheet(&mut self) -> Result<()> {
        if self.sheet_open {
            self.flush_row_buffer(false)?;
            self.finish_current_sheet()?;
        }
        self.sheet_index += 1;
        self.start_new_sheet()
    }

    fn start_new_sheet(&mut self) -> Result<()> {
        let count = self.columns.len() as u32;
        if count > 0 {
            if let Some((&col, _)) = self.column_styles.iter().find(|(c, _)| **c > count) {
                return Err(Error::InvalidOption(format!(
                    "column {col} has a format but the sheet has only {count} columns"
                )));
            }
        }
        let name = match self.next_sheet_name.take() {
            Some(n) => n,
            None if self.sheet_index == 1 => "Report".to_owned(),
            None => format!("Sheet{}", self.sheet_index),
        };
        let filename = format!("xl/worksheets/sheet{}.xml", self.sheet_index);
        self.sheets.push(SheetInfo {
            index: self.sheet_index,
            name: sanitize_sheet_name(&name),
            filename: filename.clone(),
        });
        self.sheet_offset = self.offset;
        self.sheet_row = 0;
        self.reset_sheet_accumulators();

        // Local header; sizes and CRC follow in the data descriptor.
        self.sheet_dos_time = zip::dos_time(self.now());
        let header = zip::local_header(
            &filename,
            zip::FLAG_DATA_DESCRIPTOR,
            self.sheet_dos_time,
            0,
            0,
            0,
        );
        self.emit(&header)?;
        self.deflater = Some(Deflater::new(self.level));
        self.crc = crc32fast::Hasher::new();
        self.sheet_uncomp = 0;
        self.sheet_comp = 0;
        self.row_buf.clear();
        self.row_buf_count = 0;
        self.rows_since_sync = 0;
        self.sheet_open = true;

        let preamble = self.sheet_preamble();
        self.sheet_write(preamble.as_bytes(), Flush::None)?;
        if !self.columns.is_empty() {
            self.sheet_row = 1;
        }
        Ok(())
    }

    fn reset_sheet_accumulators(&mut self) {
        self.cur_sync.clear();
        self.cur_crcs.clear();
        if !self.stats_columns.is_empty() {
            let n = self.stats_columns.len();
            self.stats_accum = vec![BlockStats::EMPTY; n];
            self.stats_sorted = vec![
                SortTrack {
                    asc: true,
                    desc: true,
                    prev: None
                };
                n
            ];
            self.cur_blocks = vec![Vec::new(); n];
            if !self.columns.is_empty() {
                // The header is matchable by a full scan, so it folds into block 0 (SPEC §4.1 law 2).
                let header: Vec<Cell> = self
                    .columns
                    .iter()
                    .map(|h| Cell::String(h.clone()))
                    .collect();
                self.accumulate_stats(&header, false);
            }
        }
    }

    /// Compress `data` into the current sheet entry.
    fn sheet_write(&mut self, data: &[u8], flush: Flush) -> Result<()> {
        self.crc.update(data);
        self.sheet_uncomp += data.len() as u64;
        let Self {
            deflater,
            sink,
            offset,
            sheet_comp,
            failed,
            ..
        } = self;
        let deflater = deflater.as_mut().expect("a sheet is open");
        let r = deflater.feed(data, flush, |chunk| {
            sink.write_all(chunk)?;
            *offset += chunk.len() as u64;
            *sheet_comp += chunk.len() as u64;
            Ok(())
        });
        if let Err(e) = r {
            *failed = true;
            return Err(e.into());
        }
        Ok(())
    }

    /// Compress the buffered rows. With the index on, a batch that crosses
    /// the sync period ends in a zlib FULL_FLUSH: the byte-aligned,
    /// window-reset resume point recorded as a KXSI sync point.
    fn flush_row_buffer(&mut self, force_sync: bool) -> Result<()> {
        if self.row_buf.is_empty() {
            return Ok(());
        }
        let buf = std::mem::take(&mut self.row_buf);
        let rows = self.row_buf_count;
        let sync = self
            .index_every
            .is_some_and(|every| force_sync || self.rows_since_sync + rows >= every as usize);
        let result = if sync {
            self.crc.update(buf.as_bytes());
            self.sheet_uncomp += buf.len() as u64;
            let running = self.crc.clone().finalize();
            // sheet_write would hash again; feed the deflater directly.
            let Self {
                deflater,
                sink,
                offset,
                sheet_comp,
                failed,
                ..
            } = self;
            let r = deflater.as_mut().expect("a sheet is open").feed(
                buf.as_bytes(),
                Flush::Full,
                |chunk| {
                    sink.write_all(chunk)?;
                    *offset += chunk.len() as u64;
                    *sheet_comp += chunk.len() as u64;
                    Ok(())
                },
            );
            if let Err(e) = r {
                *failed = true;
                Err(e.into())
            } else {
                self.cur_sync.push(SyncPoint {
                    row: self.sheet_row as u64 + 1,
                    comp_offset: self.sheet_comp,
                    uncomp_offset: self.sheet_uncomp,
                });
                self.cur_crcs.push(running);
                if !self.stats_columns.is_empty() {
                    self.close_stats_block();
                }
                self.rows_since_sync = 0;
                Ok(())
            }
        } else {
            let r = self.sheet_write(buf.as_bytes(), Flush::None);
            if self.index_every.is_some() {
                self.rows_since_sync += rows;
            }
            r
        };
        self.row_buf = buf;
        self.row_buf.clear();
        self.row_buf_count = 0;
        result
    }

    fn finish_current_sheet(&mut self) -> Result<()> {
        self.flush_row_buffer(false)?;
        let mut footer = String::from("</sheetData>");
        if self.autofilter && !self.columns.is_empty() && self.sheet_row >= 1 {
            footer.push_str(&format!(
                "<autoFilter ref=\"A1:{}{}\"/>",
                column_letters(self.columns.len() as u32),
                self.sheet_row
            ));
        }
        footer.push_str("</worksheet>");
        self.sheet_write(footer.as_bytes(), Flush::Finish)?;
        let crc = std::mem::take(&mut self.crc).finalize();
        self.deflater = None;
        self.sheet_open = false;

        let info = self.sheets.last().expect("a sheet is open").clone();
        self.assert_zip32(
            self.sheet_comp,
            &format!("sheet '{}' compressed size", info.filename),
        )?;
        self.assert_zip32(
            self.sheet_uncomp,
            &format!("sheet '{}' uncompressed size", info.filename),
        )?;
        self.assert_zip32(self.offset, "cumulative archive offset at end of sheet")?;
        let dd = zip::data_descriptor(crc, self.sheet_comp as u32, self.sheet_uncomp as u32);
        self.emit(&dd)?;
        self.central.push(CentralEntry {
            name: info.filename.clone(),
            crc32: crc,
            compressed_size: self.sheet_comp,
            uncompressed_size: self.sheet_uncomp,
            offset: self.sheet_offset,
            flags: zip::FLAG_DATA_DESCRIPTOR,
            dos_time: self.sheet_dos_time,
        });

        if self.index_every.is_some() {
            let mut column_stats = Vec::new();
            if !self.stats_columns.is_empty() {
                self.close_stats_block();
                for (i, &col) in self.stats_columns.iter().enumerate() {
                    column_stats.push(ColumnStats {
                        column: col,
                        sorted_asc: self.stats_sorted[i].asc,
                        sorted_desc: self.stats_sorted[i].desc,
                        blocks: std::mem::take(&mut self.cur_blocks[i]),
                    });
                }
            }
            self.finished_index.push(SheetIndex {
                entry: info.filename,
                total_rows: self.sheet_row,
                sheet_crc32: crc,
                sync_points: std::mem::take(&mut self.cur_sync),
                sync_point_crcs: Some(std::mem::take(&mut self.cur_crcs)),
                column_stats,
            });
        }
        Ok(())
    }

    // ─── internals: STAT ──────────────────────────────────────────────────

    fn accumulate_stats(&mut self, cells: &[Cell], track_order: bool) {
        for (i, &col) in self.stats_columns.iter().enumerate() {
            let v = cells.get(col as usize - 1).and_then(stat_numeric_value);
            let acc = &mut self.stats_accum[i];
            let Some(v) = v else {
                acc.other += 1;
                continue;
            };
            if acc.count == 0 {
                acc.min = v;
                acc.max = v;
            } else {
                if v < acc.min {
                    acc.min = v;
                }
                if v > acc.max {
                    acc.max = v;
                }
            }
            acc.sum += v;
            acc.count += 1;
            if track_order {
                let s = &mut self.stats_sorted[i];
                if let Some(prev) = s.prev {
                    if v < prev {
                        s.asc = false;
                    }
                    if v > prev {
                        s.desc = false;
                    }
                }
                s.prev = Some(v);
            }
        }
    }

    fn close_stats_block(&mut self) {
        for i in 0..self.stats_columns.len() {
            let block = std::mem::replace(&mut self.stats_accum[i], BlockStats::EMPTY);
            self.cur_blocks[i].push(block);
        }
    }

    // ─── internals: XML ───────────────────────────────────────────────────

    fn letter(&mut self, col: u32) -> &str {
        while self.letters.len() < col as usize {
            let n = self.letters.len() as u32 + 1;
            self.letters.push(column_letters(n));
        }
        &self.letters[col as usize - 1]
    }

    fn merged_style(&mut self, row: u32, col: u32) -> u32 {
        if let Some(&id) = self.merge_cache.get(&(row, col)) {
            return id;
        }
        let id = self.styles.merge_row_with_column(row, col);
        self.merge_cache.insert((row, col), id);
        id
    }

    fn build_row(&mut self, cells: &[Cell], row_style: Option<u32>) {
        let mut x = std::mem::take(&mut self.row_buf);
        let row_index = self.sheet_row;
        let mut idx = itoa::Buffer::new();
        let row_num: &str = idx.format(row_index);
        let has_col_styles = !self.column_styles.is_empty();
        let s_attr = row_style.map(|s| format!(" s=\"{s}\"")).unwrap_or_default();
        if self.compact {
            x.push_str("<row>");
        } else {
            x.push_str("<row r=\"");
            x.push_str(row_num);
            x.push_str("\">");
        }
        for (i, cell) in cells.iter().enumerate() {
            let col = i as u32 + 1;
            // `<c r="B7"` or `<c`
            x.push_str("<c");
            if !self.compact {
                x.push_str(" r=\"");
                let l = self.letter(col);
                x.push_str(l);
                x.push_str(row_num);
                x.push('"');
            }
            let col_style = if has_col_styles {
                self.column_styles.get(&col).copied()
            } else {
                None
            };
            match cell {
                Cell::Empty => {
                    x.push_str(&s_attr);
                    x.push_str("/>");
                }
                Cell::String(s) if s.is_empty() => {
                    x.push_str(&s_attr);
                    x.push_str("/>");
                }
                Cell::String(s) => {
                    if self.numeric_strings {
                        if let Some(n) = php_numeric(s) {
                            if preserve_numeric_string(s) {
                                x.push_str(&s_attr);
                                x.push_str(" t=\"inlineStr\"><is><t>");
                                push_escaped(&mut x, s);
                                x.push_str("</t></is></c>");
                            } else {
                                self.push_number_cell(&mut x, col_style, row_style, &s_attr, |x| {
                                    match n {
                                        PhpNumber::Int(i) => {
                                            x.push_str(itoa::Buffer::new().format(i))
                                        }
                                        PhpNumber::Float(f) => push_float(x, f),
                                    }
                                });
                            }
                            continue;
                        }
                    }
                    let escaped = escape(s);
                    let shared_idx = match &mut self.shared {
                        Some(sst) => sst.intern(&escaped),
                        None => None,
                    };
                    x.push_str(&s_attr);
                    if let Some(i) = shared_idx {
                        x.push_str(" t=\"s\"><v>");
                        x.push_str(itoa::Buffer::new().format(i));
                        x.push_str("</v></c>");
                    } else if needs_preserve(&escaped) {
                        x.push_str(" t=\"inlineStr\"><is><t xml:space=\"preserve\">");
                        x.push_str(&escaped);
                        x.push_str("</t></is></c>");
                    } else {
                        x.push_str(" t=\"inlineStr\"><is><t>");
                        x.push_str(&escaped);
                        x.push_str("</t></is></c>");
                    }
                }
                Cell::Int(v) => {
                    let v = *v;
                    self.push_number_cell(&mut x, col_style, row_style, &s_attr, |x| {
                        x.push_str(itoa::Buffer::new().format(v))
                    });
                }
                Cell::Float(v) if !v.is_finite() => {
                    x.push_str(&s_attr);
                    x.push_str("/>");
                }
                Cell::Float(v) => {
                    let v = *v;
                    self.push_number_cell(&mut x, col_style, row_style, &s_attr, |x| {
                        push_float(x, v)
                    });
                }
                Cell::Bool(b) => {
                    x.push_str(&s_attr);
                    x.push_str(if *b {
                        " t=\"b\"><v>1</v></c>"
                    } else {
                        " t=\"b\"><v>0</v></c>"
                    });
                }
                Cell::DateTime(dt) => {
                    let base = col_style.unwrap_or(STYLE_DATETIME);
                    let style = match row_style {
                        Some(r) => self.merged_style(r, base),
                        None => base,
                    };
                    x.push_str(" s=\"");
                    x.push_str(itoa::Buffer::new().format(style));
                    x.push_str("\" t=\"n\"><v>");
                    match dt.secs {
                        Some(s) if s % 86_400 == 0 => {
                            x.push_str(itoa::Buffer::new().format(s / 86_400))
                        }
                        _ => push_float_php14(&mut x, dt.serial),
                    }
                    x.push_str("</v></c>");
                }
            }
        }
        x.push_str("</row>");
        self.row_buf = x;
    }

    fn push_number_cell(
        &mut self,
        x: &mut String,
        col_style: Option<u32>,
        row_style: Option<u32>,
        s_attr: &str,
        value: impl FnOnce(&mut String),
    ) {
        match col_style {
            Some(c) => {
                let s = match row_style {
                    Some(r) => self.merged_style(r, c),
                    None => c,
                };
                x.push_str(" s=\"");
                x.push_str(itoa::Buffer::new().format(s));
                x.push('"');
            }
            None => x.push_str(s_attr),
        }
        x.push_str(" t=\"n\"><v>");
        value(x);
        x.push_str("</v></c>");
    }

    fn sheet_preamble(&mut self) -> String {
        let mut x = String::with_capacity(512);
        x.push_str(r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#);
        x.push_str(
            r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">"#,
        );
        if self.freeze_rows > 0 || self.freeze_cols > 0 {
            let top_left = format!(
                "{}{}",
                column_letters(self.freeze_cols + 1),
                self.freeze_rows + 1
            );
            let pane = match (self.freeze_rows > 0, self.freeze_cols > 0) {
                (true, true) => "bottomRight",
                (true, false) => "bottomLeft",
                _ => "topRight",
            };
            x.push_str(r#"<sheetViews><sheetView workbookViewId="0"><pane"#);
            if self.freeze_cols > 0 {
                x.push_str(&format!(" xSplit=\"{}\"", self.freeze_cols));
            }
            if self.freeze_rows > 0 {
                x.push_str(&format!(" ySplit=\"{}\"", self.freeze_rows));
            }
            x.push_str(&format!(
                " topLeftCell=\"{top_left}\" activePane=\"{pane}\" state=\"frozen\"/></sheetView></sheetViews>"
            ));
        }
        x.push_str(&self.cols_xml());
        x.push_str("<sheetData>");
        if !self.columns.is_empty() {
            let s_attr = self
                .header_style
                .map(|s| format!(" s=\"{s}\""))
                .unwrap_or_default();
            x.push_str(if self.compact {
                "<row>"
            } else {
                "<row r=\"1\">"
            });
            for i in 0..self.columns.len() {
                x.push_str("<c");
                if !self.compact {
                    x.push_str(" r=\"");
                    let l = self.letter(i as u32 + 1).to_owned();
                    x.push_str(&l);
                    x.push_str("1\"");
                }
                x.push_str(&s_attr);
                x.push_str(" t=\"inlineStr\"><is><t>");
                push_escaped(&mut x, &self.columns[i]);
                x.push_str("</t></is></c>");
            }
            x.push_str("</row>");
        }
        x
    }

    fn cols_xml(&self) -> String {
        let count = self.columns.len() as u32;
        let max_explicit = self.column_widths.keys().next_back().copied().unwrap_or(0);
        let upper = count.max(max_explicit);
        let mut resolved: Vec<(u32, f64)> = Vec::new();
        for col in 1..=upper {
            if let Some(&w) = self.column_widths.get(&col) {
                resolved.push((col, w));
            } else if self.auto_width && col <= count {
                let header_len = self.columns[col as usize - 1].chars().count() as u32;
                let fmt_min =
                    min_width_for_format(self.column_format_names.get(&col).map(String::as_str));
                resolved.push((col, 8.max(header_len + 2).max(fmt_min) as f64));
            }
        }
        if resolved.is_empty() {
            return String::new();
        }
        let mut x = String::from("<cols>");
        for (col, w) in resolved {
            x.push_str(&format!("<col min=\"{col}\" max=\"{col}\" width=\""));
            push_float(&mut x, w);
            x.push_str("\" customWidth=\"1\"/>");
        }
        x.push_str("</cols>");
        x
    }

    // ─── internals: static parts ──────────────────────────────────────────

    fn write_static_file(&mut self, name: &str, content: &str) -> Result<()> {
        self.write_static_bytes(name, content.as_bytes())
    }

    fn write_static_bytes(&mut self, name: &str, content: &[u8]) -> Result<()> {
        let compressed = zip::deflate_all(content, self.level);
        let crc = crc32fast::hash(content);
        self.assert_zip32(
            content.len() as u64,
            &format!("static file '{name}' uncompressed size"),
        )?;
        self.assert_zip32(
            compressed.len() as u64,
            &format!("static file '{name}' compressed size"),
        )?;
        self.assert_zip32(self.offset, "cumulative archive offset before static file")?;
        let dos = zip::dos_time(self.now());
        self.central.push(CentralEntry {
            name: name.to_owned(),
            crc32: crc,
            compressed_size: compressed.len() as u64,
            uncompressed_size: content.len() as u64,
            offset: self.offset,
            flags: 0,
            dos_time: dos,
        });
        let header = zip::local_header(
            name,
            0,
            dos,
            crc,
            compressed.len() as u32,
            content.len() as u32,
        );
        self.emit(&header)?;
        self.emit(&compressed)
    }

    fn content_types_xml(&self) -> String {
        let mut x = String::from(concat!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n",
            "<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\">\n",
            "    <Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/>\n",
            "    <Default Extension=\"xml\" ContentType=\"application/xml\"/>"
        ));
        for i in 1..=self.sheets.len() {
            x.push_str(&format!(
                "\n    <Override PartName=\"/xl/worksheets/sheet{i}.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml\"/>"
            ));
        }
        x.push_str(concat!(
            "\n    <Override PartName=\"/xl/workbook.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml\"/>",
            "\n    <Override PartName=\"/xl/styles.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml\"/>"
        ));
        if self.shared.is_some() {
            x.push_str("\n    <Override PartName=\"/xl/sharedStrings.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.sharedStrings+xml\"/>");
        }
        if self.index_every.is_some() {
            // REQUIRED (SPEC §2.1): without it Excel opens the file in repair mode.
            x.push_str(&format!("\n    <Override PartName=\"/{ENTRY_PATH}\" ContentType=\"application/octet-stream\"/>"));
        }
        x.push_str("\n</Types>");
        x
    }

    fn workbook_rels_xml(&self) -> String {
        let mut x = String::from(concat!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n",
            "<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">"
        ));
        let n = self.sheets.len();
        for i in 1..=n {
            x.push_str(&format!(
                "\n    <Relationship Id=\"rId{i}\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet\" Target=\"worksheets/sheet{i}.xml\"/>"
            ));
        }
        x.push_str(&format!(
            "\n    <Relationship Id=\"rId{}\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles\" Target=\"styles.xml\"/>",
            n + 1
        ));
        if self.shared.is_some() {
            x.push_str(&format!(
                "\n    <Relationship Id=\"rId{}\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/sharedStrings\" Target=\"sharedStrings.xml\"/>",
                n + 2
            ));
        }
        x.push_str("\n</Relationships>");
        x
    }

    fn workbook_xml(&self) -> String {
        let mut x = String::from(concat!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n",
            "<workbook xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\">\n",
            "    <sheets>"
        ));
        for s in &self.sheets {
            x.push_str("\n        <sheet name=\"");
            push_escaped(&mut x, &s.name);
            x.push_str(&format!("\" sheetId=\"{0}\" r:id=\"rId{0}\"/>", s.index));
        }
        x.push_str("\n    </sheets>\n</workbook>");
        x
    }

    fn shared_strings_xml(&self) -> String {
        let sst = self.shared.as_ref().expect("shared strings enabled");
        let mut ordered: Vec<(&str, u32)> = sst.map.iter().map(|(k, v)| (k.as_ref(), *v)).collect();
        ordered.sort_unstable_by_key(|(_, i)| *i);
        let mut x = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?><sst xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\" count=\"{}\" uniqueCount=\"{}\">",
            sst.references,
            ordered.len()
        );
        for (text, _) in ordered {
            x.push_str(if needs_preserve(text) {
                "<si><t xml:space=\"preserve\">"
            } else {
                "<si><t>"
            });
            x.push_str(text);
            x.push_str("</t></si>");
        }
        x.push_str("</sst>");
        x
    }
}

impl SharedStrings {
    fn intern(&mut self, escaped: &str) -> Option<u32> {
        if let Some(&i) = self.map.get(escaped) {
            self.references += 1;
            return Some(i);
        }
        if self.map.len() >= self.max_unique {
            return None;
        }
        let i = self.map.len() as u32;
        self.map.insert(escaped.into(), i);
        self.references += 1;
        Some(i)
    }
}

/// The value a cell contributes to `STAT` (SPEC §4.1): numbers, numeric
/// strings (always — stats widen, never narrow), booleans as 0/1, dates as
/// their serial. Everything else (and non-finite floats) counts as `other`.
fn stat_numeric_value(cell: &Cell) -> Option<f64> {
    match cell {
        Cell::Int(i) => Some(*i as f64),
        Cell::Float(f) if f.is_finite() => Some(*f),
        Cell::String(s) => php_numeric(s).map(PhpNumber::as_f64),
        Cell::Bool(b) => Some(if *b { 1.0 } else { 0.0 }),
        Cell::DateTime(d) => Some(d.serial),
        _ => None,
    }
}

fn sanitize_sheet_name(name: &str) -> String {
    let replaced: String = name
        .chars()
        .map(|c| {
            if matches!(c, ':' | '*' | '?' | '/' | '\\' | '[' | ']') {
                '_'
            } else {
                c
            }
        })
        .take(31)
        .collect();
    if replaced.is_empty() {
        "Sheet".to_owned()
    } else {
        replaced
    }
}
