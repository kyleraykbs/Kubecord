#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("voice transport error: {0}")]
    Message(String),
    /// The voice server closed the connection before the call was set up.
    /// The code decides whether trying again can help.
    #[error("voice closed: {reason} ({code:?})")]
    Closed { code: Option<u16>, reason: String },
}

pub type Result<T, E = Error> = std::result::Result<T, E>;
