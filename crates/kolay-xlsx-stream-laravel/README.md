# kolay-xlsx-stream-laravel

[![crates.io](https://img.shields.io/crates/v/kolay-xlsx-stream-laravel.svg)](https://crates.io/crates/kolay-xlsx-stream-laravel)
[![docs.rs](https://docs.rs/kolay-xlsx-stream-laravel/badge.svg)](https://docs.rs/kolay-xlsx-stream-laravel)

Excel (`.xlsx`) exports for [Laravel for Rust](https://laravel.com/rust)
(`laravel-rust`). Rows go straight from a model cursor to a download, or to a
disk such as S3. The writer itself keeps memory flat, at about 4 MB for 100
rows or 10 million, and never creates a temp file. What happens downstream
depends on the destination: an S3 upload buffers one 8 MiB multipart part,
and a local disk writes a temporary file that it swaps in once the write
completes.

This crate is a thin layer over
[`kolay-xlsx-stream`](https://crates.io/crates/kolay-xlsx-stream) and
re-exports it. The files it writes are byte-compatible with the PHP package
[`kolay/xlsx-stream`](https://packagist.org/packages/kolay/xlsx-stream).

```toml
[dependencies]
kolay-xlsx-stream-laravel = "0.1.0-alpha.1"
laravel-rust = { version = "0.1.3", features = ["s3"] }   # s3 only if you use an S3 disk
```

## Setup

```rust
use kolay_xlsx_stream_laravel::XlsxStreamServiceProvider;

laravel::Application::configure()
    .with_providers(|p| { p.add(XlsxStreamServiceProvider); })
    // ...
```

## Download

```rust
use kolay_xlsx_stream_laravel::{Xlsx, Style, row};
use laravel::container::Inject;
use laravel::http::Download;
use laravel::stream::TryStreamExt;

pub async fn export(xlsx: Inject<Xlsx>) -> Download {
    let rows = User::query().lazy_by_id(1000).map_ok(|u| row![u.id, u.name, u.email, u.created_at]);

    xlsx.export(["ID", "Name", "E-mail", "Joined"], rows)
        .configure(|w| {
            w.set_header_style(Style::new().bold().fill("#DDEBF7"))?;
            w.set_column_format(4, "datetime")?;
            w.freeze_first_row()?;
            Ok(())
        })
        .download("users.xlsx")
}
```

The response streams while the cursor is read. A database error midway ends
the download, and the error is reported through the framework.

## Straight to a disk (S3 multipart)

```rust
xlsx.export(headers, rows).to_disk("exports/users.xlsx").await?;              // XLSX_STREAM_DISK or default disk
xlsx.export(headers, rows).to(&laravel::storage::disk("s3")?, "exports/u.xlsx").await?;
```

`Disk::write_stream` uploads S3 objects in 8 MiB multipart parts, so the
complete workbook never exists in memory or on local disk. This was tested
against real S3: 600k rows (12 MB) uploaded, read back and validated.
Model timestamps (`laravel::time::Timestamp`) can go straight into `row![...]`.
They are written as UTC wall-clock time. To write local time, convert first
with `.to_zoned_datetime(tz)`.

## Queued exports

Exports that run for a long time belong in a job:

```rust
use kolay_xlsx_stream_laravel::{Xlsx, row};
use laravel::container::Inject;
use laravel::stream::TryStreamExt;

#[derive(laravel::queue::Queueable)]
pub struct ExportUsers {
    pub path: String,
}

#[laravel::queue::job(queue = "exports", tries = 3)]
impl ExportUsers {
    async fn handle(self, xlsx: Inject<Xlsx>) -> laravel::Result<()> {
        let rows = User::query().lazy_by_id(5000).map_ok(|u| row![u.id, u.email]);
        xlsx.export(["id", "email"], rows).to_disk(&self.path).await
    }
}

// ExportUsers { path: "exports/users.xlsx".into() }.dispatch().await?;
```

## Configuration

| `.env` | default | |
|---|---|---|
| `XLSX_STREAM_COMPRESSION_LEVEL` | `5` | deflate level 1–9 |
| `XLSX_STREAM_BUFFER_FLUSH_INTERVAL` | `1000` | rows per compressed batch |
| `XLSX_STREAM_COMPACT` | `false` | omit `r="A1"` refs (≈ half the file size) |
| `XLSX_STREAM_INDEX_EVERY` | `0` | write a KXSI random-access index every N rows (`0` = off) |
| `XLSX_STREAM_CHUNK_SIZE` | `65536` | bytes per emitted chunk |
| `XLSX_STREAM_DISK` | — | disk for `to_disk()`; defaults to `FILESYSTEM_DISK` |

Without the container, use `Xlsx::new(XlsxStreamConfig::from_env(&env))`.
`.into_stream()` gives the raw `Stream<Item = Result<Bytes, Error>>`.

## Compatibility

`laravel-rust` is at `0.x`, so a minor release can break things. This crate
follows `laravel-rust = "0.1"` and will be updated for each new minor.
The MSRV is 1.99, the same as `laravel-rust`.

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or
[MIT license](LICENSE-MIT) at your option.
