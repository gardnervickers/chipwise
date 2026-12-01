//! Tool library exchange, validation, and feature compatibility for Chipwise CAM.
#![forbid(unsafe_code)]

mod barrel;
mod default_library;
mod fusion;
mod linuxcnc;
mod machine;
mod model;
mod query;
mod validation;

pub use barrel::*;
pub use default_library::*;
pub use fusion::*;
pub use linuxcnc::*;
pub use machine::*;
pub use model::*;
pub use query::*;
pub use validation::*;

use serde::{Deserialize, Serialize};
use std::{fmt, io};

#[derive(Debug)]
pub enum Error {
    Io(io::Error),
    Json(serde_json::Error),
    Yaml(serde_yaml::Error),
    Invalid(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => error.fmt(f),
            Self::Json(error) => error.fmt(f),
            Self::Yaml(error) => error.fmt(f),
            Self::Invalid(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(error) => Some(error),
            Self::Json(error) => Some(error),
            Self::Yaml(error) => Some(error),
            Self::Invalid(_) => None,
        }
    }
}

impl From<io::Error> for Error {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

impl From<serde_json::Error> for Error {
    fn from(error: serde_json::Error) -> Self {
        Self::Json(error)
    }
}

impl From<serde_yaml::Error> for Error {
    fn from(error: serde_yaml::Error) -> Self {
        Self::Yaml(error)
    }
}

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ImportReport {
    pub library: Library,
    pub issues: Vec<Issue>,
}

pub fn import_chipwise(input: &str) -> Result<ImportReport> {
    let library = serde_json::from_str(input)?;
    let issues = validate(&library);
    Ok(ImportReport { library, issues })
}

pub fn export_chipwise(library: &Library) -> Result<serde_json::Value> {
    Ok(serde_json::to_value(library)?)
}
