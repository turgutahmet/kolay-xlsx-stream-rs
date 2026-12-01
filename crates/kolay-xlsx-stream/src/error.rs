use std::fmt;

/// Result alias used throughout the crate.
pub type Result<T, E = Error> = std::result::Result<T, E>;

/// Everything that can go wrong while writing or reading a workbook.
#[derive(Debug)]
#[non_exhaustive]
pub enum Error {
    /// The underlying sink or source failed.
    Io(std::io::Error),
    /// A setting that must be chosen before [`start`](crate::XlsxWriter::start) was changed afterwards.
    AlreadyStarted,
    /// A row was written before [`start`](crate::XlsxWriter::start) was called.
    NotStarted,
    /// The writer was already finished, or a previous I/O error left it unusable.
    Closed,
    /// A row or header has more columns than Excel allows (16,384).
    TooManyColumns { count: usize, max: usize },
    /// An option value is out of range or malformed.
    InvalidOption(String),
    /// The archive would exceed a ZIP32 limit (4 GiB per entry/offset, 65,535 entries).
    Zip32Limit(String),
    /// A KXSI sidecar or an archive failed validation.
    InvalidIndex(String),
    /// The archive is not a readable ZIP / XLSX file.
    InvalidArchive(String),
    /// A row source (for example a database cursor) yielded an error.
    Source(Box<dyn std::error::Error + Send + Sync + 'static>),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Io(e) => write!(f, "I/O error: {e}"),
            Error::AlreadyStarted => f.write_str("this setting must be applied before start()"),
            Error::NotStarted => {
                f.write_str("call start() with the header row before writing rows")
            }
            Error::Closed => f.write_str("the writer is already finished (or failed earlier)"),
            Error::TooManyColumns { count, max } => {
                write!(f, "{count} columns exceed Excel's limit of {max}")
            }
            Error::InvalidOption(msg) => write!(f, "invalid option: {msg}"),
            Error::Zip32Limit(msg) => write!(f, "ZIP32 limit exceeded: {msg}"),
            Error::InvalidIndex(msg) => write!(f, "invalid KXSI index: {msg}"),
            Error::InvalidArchive(msg) => write!(f, "invalid archive: {msg}"),
            Error::Source(e) => write!(f, "row source failed: {e}"),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Error::Io(e) => Some(e),
            Error::Source(e) => Some(e.as_ref()),
            _ => None,
        }
    }
}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Error::Io(e)
    }
}
