# Upgrade guide

## From the PHP package (`kolay/xlsx-stream` 3.x)

The Rust writer follows the PHP API one-to-one, so a PHP export translates
line by line. Given the same calls, both produce the same file.

| PHP | Rust |
|---|---|
| `new SinkableXlsxWriter(new FileSink($path))` | `XlsxWriter::new(BufWriter::new(File::create(path)?))` |
| `S3MultipartSink` | `kolay-xlsx-stream-laravel`: `export(..).to_disk(path)`; or feed `stream::into_byte_stream` to any S3 uploader |
| `PhpStreamSink('php://output')` | `stream::into_byte_stream` as a response body / `Export::download()` |
| `startFile($headers)` | `start(headers)` |
| `writeRow($row)` | `write_row(row![...])` |
| `writeRow($row, $styleId)` | `write_styled_row(row![...], style_id)` |
| `writeRows($rows)` | `write_rows(rows)` |
| `newSheet($name, $headers)` | `new_sheet(name, Some(headers))` |
| `finishFile()` | `finish()` → `Summary { bytes, rows, sheets }` |
| `setCompressionLevel(n)` | `compression_level(n)` |
| `setBufferFlushInterval(n)` | `buffer_flush_interval(n)` |
| `compact()` | `compact(true)` |
| `withRandomAccessIndex(every: n)` | `with_random_access_index(n)` |
| `withColumnStats([..])` | `with_column_stats([..])` |
| `setHeaderStyle([...])` | `set_header_style(Style::new().bold().fill("#..."))` |
| `registerRowStyle([...])` | `register_row_style(Style::...)` → `StyleId` |
| `setColumnFormat($col, 'date')` | `set_column_format(col, "date")` |
| `setColumnFormat($col, $code, raw: true)` | `set_column_format_raw(col, code)` |
| `setColumnFormat($col, 14)` | `set_column_builtin_format(col, 14)` |
| `freezeFirstRow()` / `freezeRowsAndColumns(r, c)` | `freeze_first_row()` / `freeze_panes(r, c)` |
| `setColumnWidths([..])` / `setAutoColumnWidth()` | `set_column_widths([(col, w)])` / `auto_column_width(true)` |
| `enableAutoFilter()` | `auto_filter(true)` |
| `onProgress(fn)` | `on_progress(every_rows, fn)` |

Differences that come from Rust being typed:

- **Strings stay strings.** PHP's writer turns numeric-looking strings
  (`"42"`) into numbers. In Rust a `String` is text. Call
  `numeric_strings(true)` to get the PHP behavior, including keeping
  `"0123"`, `"+90..."` and 16+ digit ids as text.
- **Floats keep full precision.** PHP prints floats with 14 significant
  digits. Rust prints the shortest form that round-trips, in the same layout
  (`1.0E+25`). Values with up to 14 significant digits render identically.
- **Dates** are `ExcelDateTime` (or `chrono` types with the `chrono` feature).
  A zoned `chrono::DateTime` is written in its local wall-clock time.
  PHP's `DateTimeInterface` path uses the UTC timestamp.
- **Headers without data rows** produce a valid header-only workbook. PHP
  throws an error in that case.
- **ZIP timestamps** are UTC. Call `timestamp(unix)` for reproducible builds.

Not ported yet: the reader (`StreamingXlsxReader`), template mode, and the
sketch, query and profile surface. See [ROADMAP.md](ROADMAP.md).

## Between `0.x` releases

Until 1.0, a minor release can break the API. Each one will have a section
here.
