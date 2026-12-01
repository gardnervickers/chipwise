use crate::{Span, Toolpath};
use serde::{Deserialize, Serialize};
use std::fmt;

const FORMAT: &str = "chipwise-toolpath";
const LINEAR_VERSION: u32 = 1;
const SPLINE_VERSION: u32 = 2;

/// Versioned on-disk collection of part-frame toolpaths in millimetres.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ToolpathDocument {
    /// File format identifier, `"chipwise-toolpath"`.
    pub format: String,
    /// Schema version. Version 2 adds spline spans to version 1.
    pub version: u32,
    /// Toolpaths in execution order, in the right-handed part frame.
    pub toolpaths: Vec<Toolpath>,
}

/// A JSON or schema error for the part-frame toolpath document.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum DocumentError {
    /// JSON syntax or toolpath schema error.
    Json {
        /// Diagnostic from the JSON codec, including source position when available.
        message: String,
    },
    /// Unexpected file format identifier.
    WrongFormat {
        /// Identifier found in the document.
        found: String,
    },
    /// A spline span appeared under the version 1 schema.
    SplineRequiresVersion2,
    /// Unsupported schema version.
    UnsupportedVersion {
        /// Version found in the document.
        found: u32,
    },
}

impl fmt::Display for DocumentError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Json { message } => write!(f, "Toolpath JSON error: {message}"),
            Self::WrongFormat { found } => {
                write!(f, "Expected toolpath format {FORMAT:?}, found {found:?}")
            }
            Self::SplineRequiresVersion2 => f.write_str("Spline spans require toolpath version 2"),
            Self::UnsupportedVersion { found } => write!(
                f,
                "Unsupported toolpath version {found}, expected {LINEAR_VERSION} or {SPLINE_VERSION}"
            ),
        }
    }
}

impl std::error::Error for DocumentError {}

impl From<serde_json::Error> for DocumentError {
    fn from(error: serde_json::Error) -> Self {
        Self::Json {
            message: error.to_string(),
        }
    }
}

impl ToolpathDocument {
    /// Wraps toolpaths in the oldest schema that can represent them.
    pub fn new(toolpaths: Vec<Toolpath>) -> Self {
        Self {
            format: FORMAT.to_owned(),
            version: if has_splines(&toolpaths) {
                SPLINE_VERSION
            } else {
                LINEAR_VERSION
            },
            toolpaths,
        }
    }

    /// Writes canonical compact JSON for the part-frame toolpaths.
    pub fn to_json_string(&self) -> Result<String, DocumentError> {
        self.check_schema()?;
        Ok(serde_json::to_string(self)?)
    }

    /// Writes canonical JSON with two-space indentation for the part-frame toolpaths.
    pub fn to_pretty_json_string(&self) -> Result<String, DocumentError> {
        self.check_schema()?;
        Ok(serde_json::to_string_pretty(self)?)
    }

    fn check_schema(&self) -> Result<(), DocumentError> {
        check_header(&self.format, self.version)?;
        if self.version == LINEAR_VERSION && has_splines(&self.toolpaths) {
            return Err(DocumentError::SplineRequiresVersion2);
        }
        Ok(())
    }

    /// Reads part-frame toolpaths and checks the format and schema version.
    /// Call [`Self::validate`] for geometric and machining diagnostics.
    pub fn from_json_str(json: &str) -> Result<Self, DocumentError> {
        match serde_json::from_str::<Self>(json) {
            Ok(document) => {
                document.check_schema()?;
                Ok(document)
            }
            Err(error) => {
                // A different schema can have an incompatible payload. Report
                // a recognized header error even if that payload fails decoding.
                #[derive(Deserialize)]
                struct Header {
                    format: String,
                    version: u32,
                }
                if let Ok(header) = serde_json::from_str::<Header>(json) {
                    check_header(&header.format, header.version)?;
                }
                Err(error.into())
            }
        }
    }
}

pub(crate) fn check_header(format: &str, version: u32) -> Result<(), DocumentError> {
    if format != FORMAT {
        return Err(DocumentError::WrongFormat {
            found: format.to_owned(),
        });
    }
    if !matches!(version, LINEAR_VERSION | SPLINE_VERSION) {
        return Err(DocumentError::UnsupportedVersion { found: version });
    }
    Ok(())
}

fn has_splines(toolpaths: &[Toolpath]) -> bool {
    toolpaths.iter().any(|path| {
        path.spans
            .iter()
            .any(|span| matches!(span, Span::Spline { .. }))
    })
}
