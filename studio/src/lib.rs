//! Aurion Studio: noise reduction of the RAW photos of a night, on a PC.
//!
//! For each photo: defects of the sensor (isolated hot pixels, horizontal
//! bands), then merge with the photos around it **where nothing moved**, then
//! noise reduction of what remains, stronger where fewer photos were merged.
//! The result is a copy of the DNG with new pixels: same size, same colours,
//! same metadata. The originals are only read.

pub mod clean;
pub mod dng;
pub mod merge;
pub mod night;
pub mod nlm;
pub mod picture;
pub mod planes;
