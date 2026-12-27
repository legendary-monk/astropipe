//! Astrophoto stacking and editing. No I/O: callers supply bytes and receive pixels.

pub mod aligned;
pub mod analyse;
pub mod calibrate;
pub mod comet;
pub mod decode;
pub mod defects;
pub mod edit;
pub mod export;
pub mod flat;
pub mod frame;
pub mod geometry;
pub mod import;
pub mod landscape;
pub mod layers;
pub mod linear;
pub mod noise;
pub mod raster;
pub mod register;
mod rounding;
pub mod session;
mod shading;
pub mod sharpen;
pub mod skymap;
pub mod stack;
pub mod streaks;
pub mod surface;
mod track;
