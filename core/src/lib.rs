//! Astrophoto stacking and editing. No I/O: callers supply bytes and receive pixels.

pub mod analyse;
pub mod calibrate;
pub mod deblur;
pub mod decode;
pub mod defects;
pub mod edit;
pub mod export;
pub mod flat;
pub mod frame;
pub mod geometry;
pub mod glow;
mod icc;
pub mod import;
pub mod landscape;
pub mod layers;
pub mod linear;
pub mod noise;
mod par;
pub mod register;
mod rounding;
pub mod session;
mod shading;
pub mod skymap;
pub mod stack;
pub mod streaks;
pub mod surface;
mod track;
