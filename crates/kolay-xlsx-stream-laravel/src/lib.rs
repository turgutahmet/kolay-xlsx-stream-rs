//! # kolay-xlsx-stream-laravel
//!
//! [Laravel for Rust](https://laravel.com/rust) integration for
//! [`kolay-xlsx-stream`](https://docs.rs/kolay-xlsx-stream): turn a model
//! cursor into an `.xlsx` download, or stream it straight onto a disk
//! (S3 multipart upload included). Constant memory and no temp file, whether
//! the export has a hundred rows or ten million.
//!
//! ```ignore
//! use kolay_xlsx_stream_laravel::{Xlsx, row};
//! use laravel::container::Inject;
//! use laravel::http::Download;
//! use laravel::stream::TryStreamExt;
//!
//! // GET /users/export
//! pub async fn export(xlsx: Inject<Xlsx>) -> Download {
//!     let rows = User::query().cursor().map_ok(|u| row![u.id, u.name, u.email]);
//!     xlsx.export(["id", "name", "email"], rows).download("users.xlsx")
//! }
//! ```
//!
//! Register the provider once:
//!
//! ```ignore
//! laravel::Application::configure()
//!     .with_providers(|p| { p.add(kolay_xlsx_stream_laravel::XlsxStreamServiceProvider); })
//! ```
//!
//! ## Configuration (`.env`)
//!
//! | Variable | Default | Meaning |
//! |---|---|---|
//! | `XLSX_STREAM_COMPRESSION_LEVEL` | `5` | deflate level 1–9 |
//! | `XLSX_STREAM_BUFFER_FLUSH_INTERVAL` | `1000` | rows per compressed batch |
//! | `XLSX_STREAM_COMPACT` | `false` | omit `r="A1"` refs (≈ half the size) |
//! | `XLSX_STREAM_INDEX_EVERY` | `0` | KXSI sync period in rows; `0` = no index |
//! | `XLSX_STREAM_CHUNK_SIZE` | `65536` | bytes per emitted chunk |
//! | `XLSX_STREAM_DISK` | — | disk for [`Export::to_disk`]; falls back to `FILESYSTEM_DISK` |

use std::future::Future;

use futures_util::stream::{self, Stream, StreamExt};
use laravel::config::{Config, Env};
use laravel::container::{Container, Registrar};
use laravel::foundation::ServiceProvider;
use laravel::http::Download;
use laravel::storage::{self, Disk};

pub use kolay_xlsx_stream as core;
pub use kolay_xlsx_stream::{Cell, Error, ExcelDateTime, Style, StyleId, Summary, XlsxWriter, row};

/// MIME type of `.xlsx` files.
pub const XLSX_CONTENT_TYPE: &str =
    "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet";

/// Package configuration, read from the environment.
#[derive(Clone, Debug, laravel::config::Section)]
pub struct XlsxStreamConfig {
    /// Deflate level 1–9.
    #[env("XLSX_STREAM_COMPRESSION_LEVEL", default = 5)]
    pub compression_level: u32,
    /// Rows compressed per batch.
    #[env("XLSX_STREAM_BUFFER_FLUSH_INTERVAL", default = 1000)]
    pub buffer_flush_interval: usize,
    /// Omit the optional `r` cell references.
    #[env("XLSX_STREAM_COMPACT", default = false)]
    pub compact: bool,
    /// KXSI sync period in rows; 0 disables the index.
    #[env("XLSX_STREAM_INDEX_EVERY", default = 0)]
    pub index_every: u32,
    /// Target size of each emitted byte chunk.
    #[env("XLSX_STREAM_CHUNK_SIZE", default = 65536)]
    pub chunk_size: usize,
    /// Disk used by [`Export::to_disk`]; the default disk when unset.
    #[env("XLSX_STREAM_DISK")]
    pub disk: Option<String>,
}

/// Registers [`XlsxStreamConfig`] and the [`Xlsx`] service.
#[derive(Debug, Clone, Copy, Default)]
pub struct XlsxStreamServiceProvider;

impl ServiceProvider for XlsxStreamServiceProvider {
    fn config(&self, config: &mut Config, env: &Env) {
        config.discover(env!("CARGO_CRATE_NAME"), env);
    }

    fn register(&self, app: &mut Registrar) {
        app.singleton(|app: Container| async move {
            Ok(Xlsx::new(
                app.config().section::<XlsxStreamConfig>().clone(),
            ))
        });
    }
}

/// Entry point: builds configured writers and exports. Resolve it with
/// `Inject<Xlsx>`, or construct one directly with [`Xlsx::new`].
#[derive(Clone, Debug)]
pub struct Xlsx {
    config: XlsxStreamConfig,
}

impl Xlsx {
    /// A service with explicit configuration (no container needed).
    pub fn new(config: XlsxStreamConfig) -> Self {
        Self { config }
    }

    /// The active configuration.
    pub fn config(&self) -> &XlsxStreamConfig {
        &self.config
    }

    /// A writer over an in-memory chunk buffer with the configured defaults.
    pub fn writer(&self) -> Result<XlsxWriter<Vec<u8>>, Error> {
        let c = &self.config;
        let mut w = XlsxWriter::new(Vec::with_capacity(c.chunk_size + c.chunk_size / 4));
        w.compression_level(c.compression_level)?
            .buffer_flush_interval(c.buffer_flush_interval)?
            .compact(c.compact)?;
        if c.index_every > 0 {
            w.with_random_access_index(c.index_every)?;
        }
        Ok(w)
    }

    /// Describe an export: a header row and a stream of rows — typically
    /// `Model::query().cursor()` or `lazy_by_id(n)` mapped through [`row!`].
    pub fn export<H, S, R, C, E>(&self, headers: H, rows: S) -> Export<S>
    where
        H: IntoIterator,
        H::Item: Into<String>,
        S: Stream<Item = Result<R, E>> + Send + 'static,
        R: IntoIterator<Item = C>,
        C: Into<Cell>,
        E: Into<Box<dyn std::error::Error + Send + Sync>>,
    {
        Export {
            writer: self.writer(),
            headers: headers.into_iter().map(Into::into).collect(),
            rows,
            chunk_size: self.config.chunk_size,
            disk: self.config.disk.clone(),
        }
    }
}

/// A pending export. Finish it with [`download`](Export::download),
/// [`to_disk`](Export::to_disk) / [`to`](Export::to), or take the raw
/// [`into_stream`](Export::into_stream).
#[must_use = "an export does nothing until it is downloaded, stored or streamed"]
pub struct Export<S> {
    writer: Result<XlsxWriter<Vec<u8>>, Error>,
    headers: Vec<String>,
    rows: S,
    chunk_size: usize,
    disk: Option<String>,
}

impl<S> std::fmt::Debug for Export<S> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Export")
            .field("headers", &self.headers)
            .field("chunk_size", &self.chunk_size)
            .finish_non_exhaustive()
    }
}

impl<S, R, C, E> Export<S>
where
    S: Stream<Item = Result<R, E>> + Send + 'static,
    R: IntoIterator<Item = C>,
    C: Into<Cell>,
    E: Into<Box<dyn std::error::Error + Send + Sync>>,
{
    /// Adjust the writer before it starts: header style, column formats,
    /// freeze panes, shared strings, column stats…
    ///
    /// ```ignore
    /// xlsx.export(headers, rows).configure(|w| {
    ///     w.set_header_style(Style::new().bold())?;
    ///     w.set_column_format(3, "currency_try")?;
    ///     w.freeze_first_row()?;
    ///     Ok(())
    /// })
    /// ```
    pub fn configure(
        mut self,
        f: impl FnOnce(&mut XlsxWriter<Vec<u8>>) -> Result<(), Error>,
    ) -> Self {
        if let Ok(w) = &mut self.writer
            && let Err(e) = f(w)
        {
            self.writer = Err(e);
        }
        self
    }

    /// The workbook as a byte stream (chunks of about `chunk_size` bytes).
    pub fn into_stream(
        self,
    ) -> impl Stream<Item = Result<laravel::storage::Bytes, Error>> + Send + 'static {
        let started = self
            .writer
            .and_then(|mut w| w.start(self.headers).map(|()| w));
        match started {
            Ok(w) => kolay_xlsx_stream::stream::into_byte_stream_with_chunk_size(
                w,
                self.rows,
                self.chunk_size,
            )
            .left_stream(),
            Err(e) => stream::once(async move { Err(e) }).right_stream(),
        }
    }

    /// Stream the workbook to the browser as an attachment.
    pub fn download(self, filename: impl Into<String>) -> Download {
        Download::try_stream(filename, self.into_stream()).content_type(XLSX_CONTENT_TYPE)
    }

    /// Write the workbook to `path` on the configured disk
    /// (`XLSX_STREAM_DISK`, else the default disk). On S3 this is a
    /// multipart upload fed chunk by chunk.
    pub fn to_disk(
        self,
        path: impl Into<String>,
    ) -> impl Future<Output = laravel::Result<()>> + Send {
        let path = path.into();
        async move {
            let disk = match &self.disk {
                Some(name) if !name.is_empty() => storage::disk(name)?,
                _ => storage::default_disk()?,
            };
            disk.write_stream(&path, self.into_stream()).await
        }
    }

    /// Write the workbook to `path` on a specific disk.
    pub fn to(self, disk: &Disk, path: &str) -> impl Future<Output = laravel::Result<()>> + Send {
        disk.write_stream(path, self.into_stream())
    }
}
