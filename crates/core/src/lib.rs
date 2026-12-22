//! BongPlayer without its window. Everything here can be tested without Windows or a sound card.

pub mod analysis;
pub mod app;
mod automix;
pub mod commands;
mod desk;
pub mod library;
pub mod lyrics;
pub mod m3u;
pub mod midi;
pub mod net;
pub mod radio;
pub mod state;
pub mod store;
pub mod tags;

pub use app::{App, Options};
