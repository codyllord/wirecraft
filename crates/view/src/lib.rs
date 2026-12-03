//! What the 3D antenna view shows, as geometry: the floor grid, labels, scale figure, pattern
//! surface, current curves and the viewing angle. Front ends do their own painting.

pub mod angle;
pub mod current;
pub mod pattern;
pub mod scene;

pub use angle::{middle_of, Angle};
pub use scene::Point;
