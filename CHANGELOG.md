# Changelog

All notable changes to this project are documented here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and the project
uses [Semantic Versioning](https://semver.org/). While the version is `0.x`,
a minor release may contain breaking changes.

## [Unreleased]

## [0.1.0-alpha.3] - 2026-12-02

### Fixed

- `finish()` now flushes the sink. Before, with a `BufWriter<File>`, the end
  of the archive (central directory) stayed in the buffer until the writer
  was dropped. Opening the file in between failed with "end of central
  directory not found", and a flush error during `Drop` was silently lost.
  Found by testing the published alpha.2 as a downstream user.

## [0.1.0-alpha.2] - 2026-12-02

### Performance

- Float, date-serial and row-number formatting no longer allocate. Integral
  and plain-range values skip `format!`, and integral date serials skip the
  exact-digit path. Cells without column formats skip the per-cell lookup.
  1M rows now take 1.04 s (was 1.43 s), or 0.58 s in compact mode (was
  0.92 s). Output is unchanged: byte parity with PHP still holds.
- `rust-backend` now enables zlib-rs runtime CPU detection (SIMD). With
  `compact(true)` and `compression_level(1)` it writes 1M rows in 0.30 s.

### Fixed

- A sheet's ZIP local header and its central-directory entry now carry the
  same modification time. Before, the time was read once when the sheet
  opened and again when it finished. A sheet that spanned a 2-second DOS-time
  boundary, which is nearly every large export, got two different times, and
  strict readers rejected it: zip-rs (and so calamine) reports "last modified
  time mismatch". Excel and LibreOffice were not affected.

### Added

- `examples/showcase.rs` writes a workbook that uses every writer feature.
  Shared strings, styles, formats, compact mode and Turkish text were checked
  in Microsoft Excel and LibreOffice.

## [0.1.0-alpha.1] - 2026-12-01

The first release of the Rust port of `kolay/xlsx-stream` (PHP 3.5.0).

### `kolay-xlsx-stream`

- Streaming `XlsxWriter` over any `std::io::Write`. It needs no temp file and
  no `Seek`, and its memory use is constant.
- Cell types: integers, floats, booleans, strings, `Option`, `ExcelDateTime`,
  and `chrono` conversions behind the `chrono` feature. The `row!` macro
  builds rows.
- Inline strings by default. `shared_strings(max_unique)` adds a capped
  shared-string table.
- Header and row styles (bold, font color, fill, size, font). Column number
  formats come from presets, raw codes or Excel built-ins.
- Freeze panes, AutoFilter, explicit and automatic column widths.
- Multi-sheet workbooks. A sheet that reaches Excel's row limit continues
  on a new sheet automatically.
- `compact(true)` output, which leaves out `r` references.
- KXSI random-access index: header, core body, `STAT` zone maps and `SCRC`
  prefix CRCs, as in SPEC.md 1.8.1 (format version 2).
- `index::Index` encodes and decodes the sidecar, checking every structural
  invariant of SPEC §6 and skipping unknown TLV sections.
- `archive::XlsxArchive` reads the central directory and entries, inflates
  from a sync point, and validates the index against the live container
  (SPEC §6 checks 15–16).
- `stream::into_byte_stream` turns rows into `Stream<Item = Result<Bytes>>`
  with backpressure.
- PHP-compatible `numeric_strings(true)` mode.
- `jiff` feature that turns `jiff::Timestamp`, `ZonedDateTime`, and the
  civil date and time types into date cells.
- The `archive` reader treats its input as untrusted. Short or truncated
  files, central-directory sizes that point past the end of the file, and
  inflation beyond the declared size all return errors instead of panicking.
- Byte-identical output with the PHP package on the default `zlib` backend.
  The optional pure-Rust `rust-backend` (zlib-rs) produces the same XML.

### `kolay-xlsx-stream-laravel`

- `XlsxStreamServiceProvider`, `XlsxStreamConfig` (`XLSX_STREAM_*` env vars),
  and an injectable `Xlsx` service.
- `Export::download()` for a streamed `Download`, plus `to_disk()` / `to()`
  through `Disk::write_stream`, which uses S3 multipart.
- `Export::configure()` for full writer control and `into_stream()` for raw
  bytes.
- An example of a queued export job.

[Unreleased]: https://github.com/turgutahmet/kolay-xlsx-stream-rs/compare/v0.1.0-alpha.3...HEAD
[0.1.0-alpha.3]: https://github.com/turgutahmet/kolay-xlsx-stream-rs/compare/v0.1.0-alpha.2...v0.1.0-alpha.3
[0.1.0-alpha.2]: https://github.com/turgutahmet/kolay-xlsx-stream-rs/compare/v0.1.0-alpha.1...v0.1.0-alpha.2
[0.1.0-alpha.1]: https://github.com/turgutahmet/kolay-xlsx-stream-rs/releases/tag/v0.1.0-alpha.1
