//! periphsim-core: device profiles, field generators and frame encoding.
//! No I/O here (except reading CSV files referenced by a profile).

pub mod checksum;
pub mod field;
pub mod fmt;
pub mod frame;
pub mod matcher;
pub mod presets;
pub mod profile;
pub mod render;
pub mod session;
pub mod value;

pub use profile::{Faults, Profile, Transport};
pub use render::Renderer;
pub use value::Value;

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
#[error("{0}")]
pub struct Error(pub String);

impl Error {
    pub fn new(msg: impl Into<String>) -> Error {
        Error(msg.into())
    }
}
