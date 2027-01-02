//! Platform-independent logic shared by every AnymePlayr target.
//!
//! Nothing in here may depend on Tauri or on a specific OS: it must stay
//! pure, fast and covered by unit tests.

pub mod address;
pub mod cookie;
pub mod download;
pub mod episode;
pub mod filler;
pub mod netguard;
pub mod outside;
pub mod playlist;
pub mod range;
pub mod referrer;
pub mod remote;
pub mod remux;
pub mod skip;
pub mod song;
pub mod stream;
pub mod subtitle;
pub mod sync;
pub mod update;
