//! # kolay-xlsx-stream
//!
//! Constant-memory XLSX for Rust, ported from the
//! [`kolay/xlsx-stream`](https://packagist.org/packages/kolay/xlsx-stream) PHP package
//! and byte-compatible with it.
//!
//! * **Streaming writer** — rows are compressed as they arrive and handed to
//!   any [`std::io::Write`]; no temp file, no `Seek`, nothing held until
//!   `save()`. Memory stays flat whether you write 1,000 rows or 10 million.
//! * **Byte stream out** — [`stream::into_byte_stream`] turns a row stream
//!   (a database cursor, say) into `Stream<Item = Result<Bytes>>` for HTTP
//!   downloads and S3 multipart uploads.
//! * **Born-indexed** — opt in to the KXSI sidecar (`xl/_kxs/index.bin`,
//!   specified in `SPEC.md`): O(1) row counts, sync points for random row
//!   access, per-block zone maps. Excel and every other reader ignore it.
//! * **Cross-language** — the same calls produce the same bytes as the PHP
//!   writer (pinned by the PHP package's conformance vectors), so files move
//!   freely between PHP and Rust services.
//!
//! ```
//! use kolay_xlsx_stream::{XlsxWriter, Style, ExcelDateTime, row};
//!
//! let mut w = XlsxWriter::new(Vec::new());
//! w.set_header_style(Style::new().bold().color("#FFFFFF").fill("#4F81BD"))?;
//! w.set_column_format(3, "date")?;
//! w.freeze_first_row()?;
//! w.with_random_access_index(10_000)?;
//! w.start(["id", "name", "joined"])?;
//! w.write_row(row![1, "Ada", ExcelDateTime::from_ymd(2024, 1, 15).unwrap()])?;
//! w.write_row(row![2, "Grace", None::<ExcelDateTime>])?;
//! w.finish()?;
//! let xlsx: Vec<u8> = w.into_inner();
//! # assert!(xlsx.len() > 1000);
//! # Ok::<(), kolay_xlsx_stream::Error>(())
//! ```
//!
//! ## Cargo features
//!
//! * `stream` *(default)* — the async [`stream`] adapter (`bytes` + `futures`).
//! * `chrono` — `From<chrono::…>` for date/time cells.
#![cfg_attr(docsrs, feature(doc_cfg))]

mod cell;
mod error;
mod style;
mod writer;
mod xml;
mod zip;

pub mod archive;
pub mod index;
#[cfg(feature = "stream")]
pub mod stream;

pub use cell::{Cell, ExcelDateTime};
pub use error::{Error, Result};
pub use style::{PRESETS, Style, StyleId};
pub use writer::{
    DEFAULT_MAX_SHARED_STRINGS, MAX_COLUMNS, MAX_ROWS_PER_SHEET, ROWS_PER_SHEET, Summary,
    XlsxWriter,
};
