//! HTTP API tests for the CAM workbench server. One binary keeps the shared
//! planner throttles in `common` global across every area.

#[path = "api/adaptive_wavefront.rs"]
mod adaptive_wavefront;
#[path = "api/authoring.rs"]
mod authoring;
#[path = "api/common.rs"]
mod common;
#[path = "api/coolant.rs"]
mod coolant;
#[path = "api/edits.rs"]
mod edits;
#[path = "api/finish.rs"]
mod finish;
#[path = "api/libraries.rs"]
mod libraries;
#[path = "api/post.rs"]
mod post;
#[allow(dead_code)] // tests/sample_parts.rs uses the rest.
#[path = "support/posted.rs"]
mod posted;
#[path = "api/refusals.rs"]
mod refusals;
#[path = "api/samples.rs"]
mod samples;
#[path = "api/selection.rs"]
mod selection;
#[path = "api/setups.rs"]
mod setups;
#[path = "api/stock.rs"]
mod stock;
#[path = "api/workbench.rs"]
mod workbench;
