# kolay-xlsx-stream

[![crates.io](https://img.shields.io/crates/v/kolay-xlsx-stream.svg)](https://crates.io/crates/kolay-xlsx-stream)
[![docs.rs](https://docs.rs/kolay-xlsx-stream/badge.svg)](https://docs.rs/kolay-xlsx-stream)
[![license](https://img.shields.io/crates/l/kolay-xlsx-stream.svg)](#license)

Constant-memory **streaming XLSX writer** for Rust. It writes rows to any
`std::io::Write`, or turns a row stream into a `Stream<Item = Result<Bytes>>`.
It doesn't need a temp file or `Seek`, and it doesn't hold the workbook in
memory until a final save.

This is the Rust port of the PHP package
[`kolay/xlsx-stream`](https://packagist.org/packages/kolay/xlsx-stream).
Given the same calls, it **writes the same bytes**. That claim is checked
against the PHP package's own conformance vectors.

> **Status: `0.1.0-alpha`.** The writer is complete and tested. The reading
> side currently covers inspecting the index (row counts, resume offsets).
> The streaming row reader and the S3 range reader are on the [roadmap](#roadmap).

```toml
[dependencies]
kolay-xlsx-stream = "0.1.0-alpha.2"
```

## Why

| | memory | temp file | first byte out | `Stream<Bytes>` | random-access index | PHP byte-compatible |
|---|---|---|---|---|---|---|
| **kolay-xlsx-stream** | flat (~3.5 MB) | no | after the first row batch | yes | **yes (KXSI)** | **yes** |
| hypaxel | flat | no | immediately | yes (tokio `AsyncWrite`) | no | no |
| rust_xlsxwriter (constant_memory) | flat | yes | after `save()` | no | no | no |
| umya-spreadsheet | whole workbook | — | after `save()` | no | no | no |

Benchmark for 1,000,000 rows × 6 columns on an Apple M-series machine (from [`BENCHMARK.md`](https://github.com/turgutahmet/kolay-xlsx-stream-rs/blob/main/BENCHMARK.md)):

| writer | settings | time | peak RSS | file |
|---|---|---|---|---|
| hypaxel 0.5 | defaults (zlib-rs, level 1) | 0.36 s | 3.0 MB | 19.5 MB |
| **kolay-xlsx-stream** | `rust-backend`, `compact(true)`, `compression_level(1)` | **0.30 s** | 3.5 MB | 21.4 MB |
| **kolay-xlsx-stream** | `rust-backend`, `compact(true)` | 0.46 s | 3.5 MB | 13.2 MB |
| **kolay-xlsx-stream** | defaults, `compact(true)` (PHP byte parity) | 0.58 s | 3.2 MB | **13.4 MB** |
| **kolay-xlsx-stream** | defaults (PHP byte parity) | 1.04 s | 3.3 MB | 34.1 MB |
| rust_xlsxwriter 0.94 | constant_memory | 2.28 s | 3.4 MB | 34.0 MB |
| kolay/xlsx-stream (PHP 8.2) | defaults | 3.67 s | 26.4 MB | 34.1 MB |

About 85 % of the default configuration's time is spent inside zlib. The
defaults (stock zlib, level 5) are what make the output match the PHP package
byte for byte. If you don't need byte parity, the `rust-backend` feature
(SIMD zlib-rs) together with `compression_level(1)` runs at hypaxel's speed.

## Writing

```rust
use kolay_xlsx_stream::{ExcelDateTime, Style, XlsxWriter, row};
use std::{fs::File, io::BufWriter};

let mut w = XlsxWriter::new(BufWriter::new(File::create("report.xlsx")?));
w.set_header_style(Style::new().bold().color("#FFFFFF").fill("#4F81BD"))?;
w.set_column_format(3, "currency_try")?;   // presets or raw codes like "#,##0.000"
w.set_column_format(4, "date")?;
w.freeze_first_row()?.auto_filter(true)?.auto_column_width(true)?;

w.start(["id", "name", "salary", "joined"])?;
w.write_row(row![1, "Ada", 12_500.0, ExcelDateTime::from_ymd(2024, 1, 15).unwrap()])?;
w.write_row(row![2, "Grace", None::<f64>, ExcelDateTime::from_ymd(2023, 6, 1).unwrap()])?;

let highlight = w.register_row_style(Style::new().fill("#FFF2CC"))?;
w.write_styled_row(row![3, "Linus", 9_900, ExcelDateTime::from_unix(1_700_000_000)], highlight)?;

w.new_sheet("Departments", Some(["id", "title"]))?;
w.write_row(row![1, "R&D"])?;

let summary = w.finish()?;   // { bytes, rows, sheets }
# Ok::<(), Box<dyn std::error::Error>>(())
```

* **Cells.** Integers, floats, `bool`, `&str`/`String`, `Option<T>` (where `None` is an
  empty cell), `ExcelDateTime`, and `chrono` types with the `chrono` feature.
* **Multi-sheet.** Use `new_sheet`. Past Excel's 1,048,576-row limit the writer
  continues on a new sheet by itself, and that sheet repeats the header row.
* **Compact mode.** `compact(true)` leaves out the optional `r="A1"` references.
  Files come out about half the size and are written faster. Excel, LibreOffice,
  Numbers, calamine, PhpSpreadsheet and OpenSpout all read them.
* **Shared strings.** `shared_strings(max_unique)` stores repeated text once.
  Memory is capped: after `max_unique` distinct strings, new text is written
  inline instead.
* **ZIP32.** The 4 GB per-entry and per-offset limits are enforced with a clear
  error, the same as the PHP package. ZIP64 is not supported.

## Streaming as bytes (axum, Laravel for Rust, S3)

```rust
use futures_util::TryStreamExt;
use kolay_xlsx_stream::{XlsxWriter, row, stream::into_byte_stream};

async fn export(db_rows: impl futures_util::Stream<Item = Result<User, sqlx::Error>> + Send + 'static)
    -> axum::response::Response
{
    let mut w = XlsxWriter::new(Vec::new());
    w.start(["id", "email"]).unwrap();
    let rows = db_rows.map_ok(|u| row![u.id, u.email]);
    let body = axum::body::Body::from_stream(into_byte_stream(w, rows));
    ([(axum::http::header::CONTENT_TYPE,
       "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet")], body).into_response()
}
```

Rows are pulled only as the consumer reads, so backpressure is kept. Memory
stays bounded by one chunk (64 KiB by default) plus the deflate window. Any
consumer of `Stream<Item = Result<Bytes, E>>` works, including actix-web, hyper,
Poem, an S3 multipart uploader, and Laravel for Rust's `Disk::write_stream`
(see [`kolay-xlsx-stream-laravel`](https://crates.io/crates/kolay-xlsx-stream-laravel)).

## Born-indexed files (KXSI)

```rust
# use kolay_xlsx_stream::XlsxWriter;
# let mut w = XlsxWriter::new(Vec::new());
w.with_random_access_index(10_000)?;   // a sync point roughly every 10k rows
w.with_column_stats([2, 3])?;          // optional per-block min/max/sum zone maps
# Ok::<(), kolay_xlsx_stream::Error>(())
```

An indexed workbook contains an extra part, `xl/_kxs/index.bin`. Excel and
other tools ignore it. The part is described in
[`SPEC.md`](https://github.com/turgutahmet/kolay-xlsx-stream-rs/blob/main/SPEC.md),
a language-independent format specification. An index-aware reader gets:

* **O(1) `row_count`** from the header.
* **Random access in O(sync period).** At each sync point the deflate stream is
  byte-aligned and the window is reset (zlib `FULL_FLUSH`), so a fresh inflater
  can start there and read whole rows.
* **Zone maps (`STAT`) and prefix CRCs (`SCRC`)** for block pruning and integrity checks.

The index costs about 0.03 % of file size and adds about 5 % to write time. The
`archive` module reads the index back and checks it against the live ZIP
central directory. A stale index, for example after Excel re-saves the file,
is reported as absent rather than trusted:

```rust
# fn main() -> Result<(), Box<dyn std::error::Error>> {
# let mut w = kolay_xlsx_stream::XlsxWriter::new(Vec::new());
# w.with_random_access_index(100)?; w.start(["n"])?;
# for i in 0..1000 { w.write_row([i])?; } w.finish()?;
# std::fs::write("big.xlsx", w.into_inner())?;
use kolay_xlsx_stream::archive::XlsxArchive;

let mut ar = XlsxArchive::open(std::fs::File::open("big.xlsx")?)?;
if let Some(index) = ar.index()? {
    let sheet = &index.sheets[0];
    println!("{} rows", sheet.total_rows);                       // O(1)
    let p = sheet.seek_point(500).unwrap();                       // nearest sync point
    let xml = ar.inflate_from(&sheet.entry, p.comp_offset)?;      // starts at <row r="{p.row}">
}
# Ok(()) }
```

## Byte compatibility with PHP

Run the same calls in both languages and you get the same file. This covers
every sheet stream, every static part and the KXSI sidecar, down to the
compressed bytes. The PHP reader reads Rust output, including over S3 range
requests. The Rust side reads PHP output, locally and after downloading it
from S3. This is checked three ways:

* `tests/spec_vectors.rs` decodes all 10 conformance vectors of the PHP
  reference implementation. It also rewrites vectors 01–04, plus two feature
  fixtures, and compares them byte for byte. The feature fixtures cover styles,
  column formats, freeze panes, autofilter, widths, styled rows, dates with
  seconds, numeric strings and compact mode.
* `tools/crosscheck/` contains a script that writes and reads the same
  workbook through both packages.
* Float rendering follows PHP's layout (`1.0E+25`, `1.0E-5`). Values with up
  to 14 significant digits render identically. Longer values keep their full
  precision in Rust, where PHP would round to 14 digits.

Byte parity needs zlib's deflate. The default `zlib` feature uses the system
zlib, or builds a bundled copy if none is found. If you need pure Rust,
use `default-features = false, features = ["rust-backend", "stream"]`
(zlib-rs). Files are equally valid and decode to the same XML, but the
compressed bytes differ from PHP's. Byte parity also requires stock zlib on
both sides. A system zlib-ng, or a PHP built against it, also produces
different compressed bytes.

Shared strings (`shared_strings()`) exist only in this crate. In classic mode
the PHP writer always writes inline strings, so for this option "same bytes
as PHP" does not apply. Its output has been checked in Microsoft Excel,
LibreOffice and calamine.

## Cargo features

| feature | default | |
|---|---|---|
| `stream` | ✓ | async `Stream<Bytes>` adapter (`bytes`, `futures`) |
| `zlib` | ✓ | zlib backend: byte-identical to the PHP package |
| `rust-backend` | | pure-Rust deflate (zlib-rs), used when `zlib` is off |
| `chrono` | | `From<chrono::NaiveDate / NaiveDateTime / DateTime<Tz>>` for cells |
| `jiff` | | `From<jiff::Timestamp / ZonedDateTime / civil::*>` for cells (Laravel for Rust's `Timestamp`) |

## Roadmap

* **v0.1**: streaming reader (`rows()`, `row_at(n)`, `row_count()`) over `Read`.
* **v0.2**: S3 range reader (no temp file, no `Seek`), streaming template
  fill, and the remaining TLV sections.
* **Later**: sketches (t-digest, HLL, top-k), a query engine, and an
  `ext-php-rs` native accelerator for the PHP package.

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or
[MIT license](LICENSE-MIT) at your option.
