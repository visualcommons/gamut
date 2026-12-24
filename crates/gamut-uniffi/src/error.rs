//! The one error type every fallible binding raises.

use gamut::core::{Error, ErrorKind};

/// Why an operation failed. The message says what was wrong.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error, uniffi::Error)]
#[uniffi(flat_error)]
pub enum GamutError {
    /// The input or a setting was malformed, truncated, or otherwise invalid.
    #[error("{0}")]
    InvalidInput(String),
    /// The requested format, profile, or feature is not supported.
    #[error("{0}")]
    Unsupported(String),
    /// An underlying I/O operation failed.
    #[error("{0}")]
    Io(String),
}

impl From<Error> for GamutError {
    fn from(error: Error) -> Self {
        let message = error.to_string();
        match error.kind() {
            ErrorKind::InvalidInput => Self::InvalidInput(message),
            ErrorKind::Io => Self::Io(message),
            // `ErrorKind` is `#[non_exhaustive]`: a kind this crate does not know yet is reported
            // as "not supported here", as `gamut-ffi` reports it.
            _ => Self::Unsupported(message),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_error_kind_maps_to_its_variant_and_keeps_its_message() {
        let io = || Error::from(std::io::Error::other("disk"));
        for (error, expected) in [
            (
                Error::invalid_input("op", "bad"),
                GamutError::InvalidInput(Error::invalid_input("op", "bad").to_string()),
            ),
            (
                Error::unsupported("op", "no"),
                GamutError::Unsupported(Error::unsupported("op", "no").to_string()),
            ),
            (io(), GamutError::Io(io().to_string())),
        ] {
            assert_eq!(GamutError::from(error), expected);
        }
    }
}
