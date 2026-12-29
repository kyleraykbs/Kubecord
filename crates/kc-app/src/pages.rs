//! How many messages to ask Discord for at a time, and asking until they come.

use std::future::Future;
use std::time::Duration;

use kc_core::Snowflake;
use kc_http::{Error, HttpClient};
use kc_state::Message;

/// How long one request for messages may take. A stream filling the
/// connection can leave a request without any answer.
const PAGE_TIMEOUT: Duration = Duration::from_secs(12);
/// The waits between tries.
const PAGE_WAITS: [Duration; 3] = [Duration::from_secs(1), Duration::from_secs(3), Duration::from_secs(6)];

/// A page of a channel's messages (before `before`, or the newest). One
/// that fails or never answers is asked for again a few times.
pub async fn messages(
    http: &HttpClient,
    channel: Snowflake,
    limit: u8,
    before: Option<Snowflake>,
) -> Result<Vec<Message>, Error> {
    let asked = std::time::Instant::now();
    let page = persist(PAGE_TIMEOUT, &PAGE_WAITS, || http.messages(channel, limit, before)).await;
    let took_ms = asked.elapsed().as_millis() as u64;
    tracing::info!(%channel, took_ms, older = before.is_some(), came = page.as_ref().map_or(0, Vec::len), ok = page.is_ok(), "messages asked for");
    page
}

async fn persist<T, F: Future<Output = Result<T, Error>>>(
    timeout: Duration,
    waits: &[Duration],
    ask: impl Fn() -> F,
) -> Result<T, Error> {
    let mut waits = waits.iter();
    loop {
        let result = tokio::time::timeout(timeout, ask())
            .await
            .unwrap_or_else(|_| Err(Error::Other("Discord did not answer".to_owned())));
        match result {
            Err(error) if passing(&error) => {
                let Some(wait) = waits.next() else {
                    return Err(error);
                };
                tracing::warn!(%error, "messages did not load; asking again");
                tokio::time::sleep(*wait).await;
            }
            result => return result,
        }
    }
}

/// Whether the same request may work a moment later: the connection or
/// Discord's servers failed, not "you may not see this".
fn passing(error: &Error) -> bool {
    match error {
        Error::Request(_) | Error::Other(_) => true,
        Error::Api { status, .. } => status.is_server_error(),
        _ => false,
    }
}

/// Whether Discord answered that the account may not have the messages (or
/// that there is no such channel), rather than failing to answer.
pub fn refused(error: &Error) -> bool {
    matches!(error, Error::Api { status, .. } if matches!(status.as_u16(), 400 | 403 | 404))
}

/// How many messages the web client fetches when a channel opens: enough to
/// fill its window, by its own formula (the window less 145 px, at least
/// 400, over a 91 px message, plus 5%), between 10 and 30. Fetching a fixed
/// 50 every time is a pattern no browser makes.
pub fn initial_page(window_height: i32) -> u8 {
    let viewport = f64::from((window_height - 145).max(400));
    (1.05 * (viewport / 91.0).ceil()).ceil().clamp(10.0, 30.0) as u8
}

/// The page fetched when scrolling past what is loaded: twice the first, as
/// the web client did in a capture (10, then 20).
pub fn scroll_page(window_height: i32) -> u8 {
    initial_page(window_height) * 2
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    const SOON: Duration = Duration::from_millis(20);

    fn refused() -> Error {
        Error::Api { status: "403".parse().unwrap(), code: None, message: String::new(), retry_after: None }
    }

    #[tokio::test]
    async fn a_page_that_fails_or_hangs_is_asked_for_again() {
        let tries = Cell::new(0);
        let page = persist(SOON, &[SOON; 3], || {
            tries.set(tries.get() + 1);
            let at = tries.get();
            async move {
                match at {
                    1 => Err(Error::Other("connection reset".to_owned())),
                    2 => std::future::pending().await,
                    _ => Ok("messages"),
                }
            }
        });
        assert_eq!(page.await.unwrap(), "messages");
        assert_eq!(tries.get(), 3);
    }

    #[tokio::test]
    async fn it_gives_up_in_the_end_and_at_once_when_not_allowed() {
        let tries = Cell::new(0);
        let count = |error: fn() -> Error| {
            tries.set(tries.get() + 1);
            async move { Err::<(), _>(error()) }
        };
        assert!(persist(SOON, &[SOON; 3], || count(|| Error::Other(String::new()))).await.is_err());
        assert_eq!(tries.replace(0), 4);
        assert!(persist(SOON, &[SOON; 3], || count(refused)).await.is_err());
        assert_eq!(tries.get(), 1);
        assert!(super::refused(&refused()) && !super::refused(&Error::Other(String::new())));
    }
}
