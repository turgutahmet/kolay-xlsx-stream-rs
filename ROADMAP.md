# Roadmap

## v0.1.0-alpha (this release)

- [x] Streaming writer with no temp file and no `Seek`, writing to `io::Write` or `Stream<Bytes>`
- [x] Inline and shared strings, header and row styles, column formats, multi-sheet, compact mode
- [x] KXSI writing (core, `STAT`, `SCRC`) and decoding, byte-identical with PHP
- [x] Laravel layer: provider, config, `Download`, `to_disk()`, export job example

## v0.1

- [ ] Streaming reader: `rows()`, `row_count()` (O(1) with an index), `row_at(n)` from a sync point
- [ ] Shared strings and styles while reading (date detection)
- [ ] `tests/SpecVectors` reader round trip through the row reader

## v0.2

- [ ] S3 range reader with no temp file and no `Seek` (behind an `s3` feature, `aws-sdk-s3`)
- [ ] Streaming template fill (`use_template`, `sheet(name, data_start_row)`)
- [ ] Group-boundary sync points, `STRZ`/`ARGP`/`CORR` sections

## Later

- [ ] Sketches: t-digest (`TDIG`/`TDGB`), HyperLogLog (`CHLL`), Misra-Gries (`TOPK`)
- [ ] Query engine and `profile()`
- [ ] `ext-php-rs` native accelerator for the PHP package

## Out of scope

Charts, images, formulas, editing existing workbooks in memory, and ZIP64
(the 4 GB ZIP32 limit is kept, as in the PHP package).
