# kolay-xlsx-stream-rs

Constant-memory streaming **XLSX** for Rust, and the first Excel package for
[Laravel for Rust](https://laravel.com/rust).

This repository is the Rust port of the PHP package
[`kolay/xlsx-stream`](https://github.com/turgutahmet/kolay-xlsx-stream).
Both write the same bytes and read each other's files.

| crate | |
|---|---|
| [`kolay-xlsx-stream`](crates/kolay-xlsx-stream) | Framework-independent core: a streaming writer for any `io::Write` or `Stream<Bytes>`, plus the KXSI random-access index. Works with axum, actix-web, hyper, plain CLI programs, or anything else. |
| [`kolay-xlsx-stream-laravel`](crates/kolay-xlsx-stream-laravel) | A thin `laravel-rust` layer: `ServiceProvider`, `.env` config, `Download`, `Disk::write_stream` (S3 multipart), queue jobs. |

```rust
let mut w = XlsxWriter::new(BufWriter::new(File::create("report.xlsx")?));
w.set_header_style(Style::new().bold())?;
w.start(["id", "name", "salary"])?;
for u in users { w.write_row(row![u.id, u.name, u.salary])?; }
w.finish()?;
```

```rust
// Laravel for Rust
pub async fn export(xlsx: Inject<Xlsx>) -> Download {
    let rows = User::query().lazy_by_id(1000).map_ok(|u| row![u.id, u.name, u.email]);
    xlsx.export(["id", "name", "email"], rows).download("users.xlsx")
}
```

## What sets it apart

* **No temp file, no `Seek`, and bytes go out as rows come in.** Memory stays
  around 3.5 MB whether the export has 1,000 or 10,000,000 rows.
* **Fast.** 1M rows × 6 columns are written in 1.0 s, or 0.58 s in compact
  mode, with byte parity to PHP. That is 2.2× rust_xlsxwriter's
  constant-memory mode and 3.5× the PHP package. With `rust-backend` and
  level 1, kolay matches hypaxel (0.30 s). See [BENCHMARK.md](BENCHMARK.md).
* **Born-indexed.** The optional KXSI sidecar gives O(1) row counts and
  sync points for random row access, at about 0.03 % of the file size.
  The format is specified independently of any language in [SPEC.md](SPEC.md).
* **Cross-language.** The tests decode the PHP reference implementation's
  10 conformance vectors. They rewrite vectors 01–04 and two feature fixtures
  byte for byte. The fixtures cover styles, formats, layout, dates and compact
  mode.
  `tools/crosscheck` checks PHP ↔ Rust in both directions, locally and over S3.

## Development

```sh
cargo test --workspace --all-features                 # unit, conformance, round-trip, laravel tests
cargo test -p kolay-xlsx-stream --no-default-features --features rust-backend,stream
cargo test --release -p kolay-xlsx-stream --test roundtrip   # includes the 1M-row sheet rollover

# real S3 (uses AWS_* from the environment; writes, reads back and deletes)
KXS_S3_TEST=1 cargo test --release -p kolay-xlsx-stream-laravel --test integration s3 -- --nocapture

# PHP ↔ Rust cross-check (needs a checkout of the PHP package with vendor/)
KOLAY_PHP_DIR=../kolay-xlsx-stream php tools/crosscheck/crosscheck.php write-local php.xlsx
cargo run --release -p kolay-xlsx-stream --example crosscheck -- read php.xlsx

# benchmark
(cd tools/bench && cargo run --release -- kolay 1000000 out.xlsx)
```

See [CONTRIBUTING.md](CONTRIBUTING.md), [SECURITY.md](SECURITY.md),
[CHANGELOG.md](CHANGELOG.md), [UPGRADE.md](UPGRADE.md) (moving from the PHP
package) and [ROADMAP.md](ROADMAP.md).

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or
[MIT license](LICENSE-MIT) at your option. Unless you explicitly state otherwise,
any contribution intentionally submitted for inclusion in this work, as defined
in the Apache-2.0 license, shall be dual licensed as above, without any
additional terms or conditions.
