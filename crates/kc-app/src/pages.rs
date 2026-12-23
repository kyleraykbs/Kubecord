//! How many messages to ask Discord for at a time.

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
