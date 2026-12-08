//! MangaReadersRoom core library.
//!
//! The UI binary (`src/main.rs`) is a thin shell; everything that can be tested
//! without a window lives here.

pub mod archive;
pub mod decode;
pub mod i18n;
pub mod layout;
pub mod library;
pub mod meta;
pub mod naming;
pub mod pdf;
pub mod presence;
pub mod rescan;
pub mod settings;
pub mod shelf;
pub mod source;
pub mod text;
