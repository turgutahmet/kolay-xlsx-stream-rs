//! Async adapter: rows in, `Stream<Item = Result<Bytes>>` out.
//!
//! The produced stream plugs straight into anything that consumes byte
//! streams — an axum/hyper response body, Laravel for Rust's
//! `Disk::write_stream` (S3 multipart upload) or `Download::try_stream` —
//! without a temp file and with memory bounded by one chunk.

use std::pin::Pin;

use bytes::Bytes;
use futures_core::Stream;
use futures_util::StreamExt;

use crate::cell::Cell;
use crate::error::{Error, Result};
use crate::writer::XlsxWriter;

/// Default size of the chunks the stream yields.
pub const DEFAULT_CHUNK_SIZE: usize = 64 * 1024;

/// Turn a started writer and a stream of rows into a stream of XLSX bytes.
///
/// Configure the writer and call [`XlsxWriter::start`] with the header row
/// first; rows are then pulled from `rows` on demand (backpressure is
/// preserved: nothing is read ahead of the consumer). A row-source error
/// ends the stream with [`Error::Source`].
///
/// Compression runs inline on the polling task — roughly a few hundred
/// nanoseconds per cell. For multi-million-row exports in a latency-
/// sensitive server, drive it from a blocking task or a queue job.
///
/// ```
/// use futures_util::{StreamExt, stream};
/// use kolay_xlsx_stream::{XlsxWriter, row, stream::into_byte_stream};
///
/// # futures_executor::block_on(async {
/// let mut w = XlsxWriter::new(Vec::new());
/// w.start(["id", "name"]).unwrap();
/// let rows = stream::iter((1..=3).map(|i| Ok::<_, std::io::Error>(row![i, format!("user-{i}")])));
/// let chunks: Vec<_> = into_byte_stream(w, rows).collect().await;
/// assert!(chunks.iter().all(Result::is_ok));
/// # });
/// ```
pub fn into_byte_stream<S, R, C, E>(
    writer: XlsxWriter<Vec<u8>>,
    rows: S,
) -> impl Stream<Item = Result<Bytes>> + Send + 'static
where
    S: Stream<Item = std::result::Result<R, E>> + Send + 'static,
    R: IntoIterator<Item = C>,
    C: Into<Cell>,
    E: Into<Box<dyn std::error::Error + Send + Sync>>,
{
    into_byte_stream_with_chunk_size(writer, rows, DEFAULT_CHUNK_SIZE)
}

/// [`into_byte_stream`] with an explicit target chunk size in bytes.
pub fn into_byte_stream_with_chunk_size<S, R, C, E>(
    writer: XlsxWriter<Vec<u8>>,
    rows: S,
    chunk_size: usize,
) -> impl Stream<Item = Result<Bytes>> + Send + 'static
where
    S: Stream<Item = std::result::Result<R, E>> + Send + 'static,
    R: IntoIterator<Item = C>,
    C: Into<Cell>,
    E: Into<Box<dyn std::error::Error + Send + Sync>>,
{
    struct State<S> {
        writer: Option<XlsxWriter<Vec<u8>>>,
        rows: Pin<Box<S>>,
    }
    let chunk_size = chunk_size.max(1);
    let state = State {
        writer: Some(writer),
        rows: Box::pin(rows),
    };

    futures_util::stream::unfold(state, move |mut st| async move {
        loop {
            let writer = st.writer.as_mut()?;
            if writer.get_ref().len() >= chunk_size {
                let chunk = take_chunk(writer.get_mut(), chunk_size);
                return Some((Ok(chunk), st));
            }
            match st.rows.next().await {
                Some(Ok(row)) => {
                    if let Err(e) = writer.write_row(row) {
                        st.writer = None;
                        return Some((Err(e), st));
                    }
                }
                Some(Err(e)) => {
                    st.writer = None;
                    return Some((Err(Error::Source(e.into())), st));
                }
                None => {
                    let finished = writer.finish();
                    let mut writer = st.writer.take().expect("checked above");
                    return match finished {
                        Ok(_) => {
                            let rest = std::mem::take(writer.get_mut());
                            if rest.is_empty() {
                                None
                            } else {
                                Some((Ok(Bytes::from(rest)), st))
                            }
                        }
                        Err(e) => Some((Err(e), st)),
                    };
                }
            }
        }
    })
}

fn take_chunk(buf: &mut Vec<u8>, chunk_size: usize) -> Bytes {
    let next = Vec::with_capacity(chunk_size + chunk_size / 4);
    Bytes::from(std::mem::replace(buf, next))
}
