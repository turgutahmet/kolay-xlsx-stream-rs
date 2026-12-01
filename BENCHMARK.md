# Benchmarks

## Write: 1,000,000 rows × 6 columns

The columns are integer, unique string, repeated string (5 values), float,
boolean and date. Every case writes a local file through a buffered writer.
Each case runs in its own process, and peak RSS comes from `/usr/bin/time -l`.

Test setup: Apple M-series (arm64), macOS, Rust 1.100.1 `--release`,
PHP 8.2.28, zlib 1.2.12. Measured on 2026-12-02 with 0.1.0-alpha.2; each
figure is the best of 3 runs.

**Default build** (`zlib` feature: stock zlib, byte parity with PHP):

| writer | time | rows/s | file | peak RSS |
|---|---:|---:|---:|---:|
| **kolay-xlsx-stream** | 1.04 s | 962k | 34.1 MB | 3.3 MB |
| **kolay-xlsx-stream** `compact(true)` | **0.58 s** | 1.71M | **13.4 MB** | 3.2 MB |
| kolay-xlsx-stream + KXSI index (every 10k) | 1.00 s | 1.00M | 34.1 MB | 3.4 MB |
| kolay-xlsx-stream `shared_strings(500k)` ¹ | 1.23 s | 814k | 33.9 MB | 72.0 MB |
| rust_xlsxwriter 0.94 `constant_memory` | 2.28 s | 439k | 34.0 MB | 3.4 MB |
| hypaxel 0.5 (its defaults: zlib-rs, level 1) | 0.36 s | 2.77M | 19.5 MB | 3.0 MB |
| kolay/xlsx-stream (PHP) | 3.67 s | 272k | 34.1 MB | 26.4 MB |
| kolay/xlsx-stream (PHP) `compact()` | 2.66 s | 376k | 13.4 MB | 26.5 MB |
| kolay/xlsx-stream (PHP) indexed | 3.59 s | 279k | 34.1 MB | 26.4 MB |

**`rust-backend`** (SIMD zlib-rs; bytes no longer identical to PHP):

| kolay-xlsx-stream | time | file |
|---|---:|---:|
| defaults | 0.83 s | 32.4 MB |
| `compact(true)` | 0.46 s | 13.2 MB |
| `compact(true)` + `compression_level(1)` | **0.30 s** | 21.4 MB |
| hypaxel 0.5, same build | 0.27 s | 24.8 MB |
| kolay/xlsx-stream (PHP) `compact()` | 2.66 s | 376k | 13.4 MB | 26.5 MB |
| kolay/xlsx-stream (PHP) indexed | 3.59 s | 279k | 34.1 MB | 26.4 MB |

¹ The `name` column has 1M unique values, so the shared-string table fills to
its 500k cap. This is the worst case for shared strings. Use them for
repeated text such as statuses, departments and countries.

What the numbers show:

- **The deflate engine decides the speed.** After the alpha.2 changes (no
  allocation when formatting floats, dates or row numbers), a `sample`
  profile puts about 85 % of the default build's time inside zlib
  (`deflate_slow`/`longest_match`). Stock zlib at level 5 is what gives byte
  parity with PHP. With the same engine and level as hypaxel (zlib-rs,
  level 1), kolay is within about 10 % of it and its file is smaller.
  alpha.1 took 1.43 s for the default build and 0.92 s compact.

- Memory doesn't depend on row count. The writer holds one row batch and the
  deflate window.
- The index costs about 5 % in time and 0.03 % in size.
- The Rust and PHP writers produce the **same sheet XML** for the same data.
  This was checked with `cmp` on the extracted `sheet1.xml`.
- rust_xlsxwriter in constant-memory mode writes the worksheet to a temp file
  and builds the archive in `save()`. kolay sends bytes from the first row
  batch onward, with no temp file.

## Real S3 (Laravel for Rust `Disk::write_stream`)

| | |
|---|---|
| 600,000 rows → 12.0 MB `.xlsx` streamed to S3 (multipart, 8 MiB parts) | 7.1 s end to end, network-bound, from a home connection |
| Read back, KXSI validated, PHP `StreamingXlsxReader::fromS3()` `rowCount()` + `rowAt()` on the Rust file | ✓ |
| Rust reads a PHP-written S3 workbook and resumes at a sync point | ✓ |

## Reproduce

```sh
cd tools/bench
cargo build --release
for c in kolay kolay-compact kolay-indexed kolay-shared xlsxwriter-cm; do
  /usr/bin/time -l ./target/release/kxs-bench $c 1000000 /tmp/$c.xlsx
done
KOLAY_PHP_DIR=/path/to/kolay-xlsx-stream /usr/bin/time -l php -d memory_limit=-1 bench.php 1000000 /tmp/php.xlsx
```
