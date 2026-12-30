#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("media error: {0}")]
    Message(String),
    /// The user closed a portal's picker without choosing.
    #[error("cancelled")]
    Cancelled,
}

pub type Result<T, E = Error> = std::result::Result<T, E>;

impl From<kc_audio::Error> for Error {
    fn from(error: kc_audio::Error) -> Self {
        Self::Message(error.0)
    }
}
