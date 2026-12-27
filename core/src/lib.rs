//! Astrophoto stacking and editing. No I/O: callers supply bytes and receive pixels.

pub mod analyse;
pub mod calibrate;
pub mod decode;
pub mod defects;
pub mod edit;
pub mod export;
pub mod flat;
pub mod frame;
pub mod geometry;
pub mod import;
pub mod linear;
pub mod register;
mod rounding;
mod shading;
pub mod skymap;
pub mod stack;
pub mod surface;
mod track;
