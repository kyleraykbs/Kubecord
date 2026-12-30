//! The Android app's Rust side. `android/` (Kotlin, Jetpack Compose) draws;
//! everything else is the desktop's own code in kc-app and below it.
//!
//! The two talk JSON: Kotlin calls [`app::App::call`] with `{"do": …}` and
//! gets what to draw ([`view`]) or nothing; the app tells Kotlin what changed
//! with `{"type": …}` events, and Kotlin then asks for what it shows.

pub mod admin;
pub mod app;
pub mod notify;
pub mod people;
mod logging;
pub mod looks;
mod words;
mod updates;
pub mod view;

#[cfg(target_os = "android")]
mod android;
#[cfg(target_os = "android")]
mod picture;
#[cfg(target_os = "android")]
mod sound;
