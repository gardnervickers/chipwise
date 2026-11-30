//! Per-operation engine selection and canonical Next previews.
//!
//! The production registry starts empty. A registered Next operation yields a
//! part-frame toolpath in its outcome and contributes no camlib motions. The
//! preview API can compare it with a separate camlib baseline. Lowering and
//! posting canonical paths, and simulating their effect on subsequent stock,
//! need integration before a job with a Next preview can be exported.

#![forbid(unsafe_code)]

use std::{collections::BTreeMap, fmt, sync::OnceLock};

use chipwise_feeds::MachineProfile;
use chipwise_toolpath::{Toolpath, ValidateOptions, ValidationError};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{Bounds, Job, Operation, Part, Planned, Setup, Stock, effective_tool_library};

/// Planning engine selected at the job or operation level.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Engine {
    #[default]
    Camlib,
    Next,
}

impl Job {
    /// An explicit operation choice overrides the job's default.
    pub fn effective_engine(&self, operation: &Operation) -> Engine {
        operation.engine.or(self.engine).unwrap_or_default()
    }
}

/// Resolved job inputs for one operation's canonical preview.
pub struct NextPlanInput<'a> {
    pub job: &'a Job,
    pub operation: &'a Operation,
    pub setup: &'a Setup,
    pub part: &'a Part,
    pub stock: &'a Stock,
    /// Stock bounds in the part frame before any operation executes.
    pub stock_bounds: Bounds,
    /// Effective catalog rows after applying job-level restrictions.
    pub tools: &'a [Value],
    /// The explicit tool override, if set.
    pub tool: Option<&'a Value>,
    /// The feeds-and-speeds profile with applicable job overrides.
    pub machine: &'a MachineProfile,
    /// The catalog machine, including its travel and rotary configuration.
    pub machine_definition: &'a chipwise_tools::Machine,
}

#[derive(Debug)]
pub enum NextPlanError {
    OperationNotFound {
        operation: String,
    },
    UnsupportedKind {
        kind: String,
    },
    Input {
        operation: String,
        message: String,
    },
    Strategy {
        operation: String,
        stage: String,
        location: Option<[f64; 3]>,
        message: String,
    },
    InvalidToolpath {
        operation: String,
        diagnostics: Vec<ValidationError>,
    },
}

impl fmt::Display for NextPlanError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::OperationNotFound { operation } => write!(f, "Unknown operation {operation}"),
            Self::UnsupportedKind { kind } => {
                write!(f, "Next is unavailable for operation kind {kind}")
            }
            Self::Input { operation, message } => write!(f, "{operation}: {message}"),
            Self::Strategy {
                operation,
                stage,
                location,
                message,
            } => {
                write!(f, "{operation} ({stage}): {message}")?;
                if let Some([x, y, z]) = location {
                    write!(f, " at [{x}, {y}, {z}] mm")?;
                }
                Ok(())
            }
            Self::InvalidToolpath {
                operation,
                diagnostics,
            } => {
                write!(f, "{operation}: invalid canonical toolpath")?;
                if let Some(diagnostic) = diagnostics.first() {
                    write!(f, ": {}", diagnostic.message)?;
                }
                Ok(())
            }
        }
    }
}

impl std::error::Error for NextPlanError {}

/// Produces the same part-frame path for the same input, independently of call order.
pub trait NextPlanner: Send + Sync {
    /// Validation limits for the strategy. Roughing strategies can supply their
    /// own budget, and sampled strategies can specify the tool-axis lever arm.
    fn validation_options(&self, _input: &NextPlanInput<'_>) -> ValidateOptions {
        ValidateOptions::default()
    }

    fn plan(&self, input: NextPlanInput<'_>) -> Result<Toolpath, NextPlanError>;
}

#[derive(Default)]
pub struct NextRegistry {
    planners: BTreeMap<String, Box<dyn NextPlanner>>,
}

impl NextRegistry {
    pub fn production() -> &'static Self {
        static REGISTRY: OnceLock<NextRegistry> = OnceLock::new();
        REGISTRY.get_or_init(|| Self {
            planners: BTreeMap::from([
                // Register each strategy as ("kind".into(), Box::new(Planner) as Box<dyn NextPlanner>).
            ]),
        })
    }

    /// Register a planner for the native operation kind.
    pub fn register(&mut self, kind: impl Into<String>, planner: impl NextPlanner + 'static) {
        self.planners.insert(kind.into(), Box::new(planner));
    }

    pub fn kinds(&self) -> impl Iterator<Item = &str> {
        self.planners.keys().map(String::as_str)
    }

    pub fn supports(&self, kind: &str) -> bool {
        self.planners.contains_key(kind)
    }

    /// Plan one normalized operation with Next, irrespective of its saved engine choice.
    pub fn plan_operation(
        &self,
        part: &Part,
        planned: &Planned,
        id: &str,
    ) -> Result<Toolpath, NextPlanError> {
        let job = &planned.job;
        let operation = job
            .operations
            .iter()
            .find(|operation| operation.id == id)
            .ok_or_else(|| NextPlanError::OperationNotFound {
                operation: id.into(),
            })?;
        let planner = self.planner(&operation.kind)?;
        let stock = job
            .stock
            .bounds(part.bbox)
            .map_err(|message| input_error(operation, message))?;
        let library =
            effective_tool_library(job).map_err(|message| input_error(operation, message))?;
        let machine = job
            .machine_overrides
            .resolve(&job.machine)
            .map_err(|message| input_error(operation, message))?;
        run(planner, part, job, operation, stock, &library, &machine)
    }

    fn planner(&self, kind: &str) -> Result<&dyn NextPlanner, NextPlanError> {
        self.planners
            .get(kind)
            .map(Box::as_ref)
            .ok_or_else(|| NextPlanError::UnsupportedKind { kind: kind.into() })
    }

    pub(crate) fn dispatch(
        &self,
        part: &Part,
        job: &Job,
        stock: Bounds,
        library: &Value,
        machine: &MachineProfile,
    ) -> EnginePlans {
        EnginePlans(
            job.operations
                .iter()
                .filter(|operation| job.effective_engine(operation) == Engine::Next)
                .filter_map(|operation| {
                    let plan = match self.planner(&operation.kind) {
                        Ok(planner) if operation.enabled => EnginePlan::Preview(run(
                            planner, part, job, operation, stock, library, machine,
                        )),
                        Ok(_) => return None,
                        Err(note) => EnginePlan::Fallback(note),
                    };
                    Some((operation.id.clone(), plan))
                })
                .collect(),
        )
    }
}

fn input_error(operation: &Operation, message: impl Into<String>) -> NextPlanError {
    NextPlanError::Input {
        operation: operation.id.clone(),
        message: message.into(),
    }
}

fn run(
    planner: &dyn NextPlanner,
    part: &Part,
    job: &Job,
    operation: &Operation,
    stock_bounds: Bounds,
    library: &Value,
    machine: &MachineProfile,
) -> Result<Toolpath, NextPlanError> {
    let setup = job
        .setups
        .iter()
        .find(|setup| setup.id == operation.setup)
        .ok_or_else(|| input_error(operation, "The operation has no configured setup"))?;
    let tools = library["tools"].as_array().map_or(&[][..], Vec::as_slice);
    let tool = operation
        .overrides
        .get("tool")
        .and_then(Value::as_str)
        .map(|id| {
            tools.iter().find(|tool| tool["id"] == id).ok_or_else(|| {
                input_error(
                    operation,
                    format!("Tool {id} is outside the effective catalog"),
                )
            })
        })
        .transpose()?;
    let machine_definition = crate::catalogs::machine_profile(&job.machine)
        .map_err(|message| input_error(operation, message))?;
    let input = NextPlanInput {
        job,
        operation,
        setup,
        part,
        stock: &job.stock,
        stock_bounds,
        tools,
        tool,
        machine,
        machine_definition,
    };
    let options = planner.validation_options(&input);
    let path = planner.plan(input)?;
    if path.op.0 != operation.id {
        return Err(input_error(
            operation,
            format!("Next toolpath belongs to operation {}", path.op.0),
        ));
    }
    path.validate(&options)
        .map_err(|diagnostics| NextPlanError::InvalidToolpath {
            operation: operation.id.clone(),
            diagnostics,
        })?;
    Ok(path)
}

enum EnginePlan {
    Fallback(NextPlanError),
    Preview(Result<Toolpath, NextPlanError>),
}

pub(crate) struct EnginePlans(BTreeMap<String, EnginePlan>);

impl EnginePlans {
    pub(crate) fn uses_next(&self, id: &str) -> bool {
        matches!(self.0.get(id), Some(EnginePlan::Preview(_)))
    }

    pub(crate) fn exclude_from_camlib(&self, geometry: &mut Value) {
        for operation in geometry["setups"]
            .as_array_mut()
            .into_iter()
            .flatten()
            .flat_map(|setup| setup["operations"].as_array_mut().into_iter().flatten())
        {
            if operation["id"]
                .as_str()
                .is_some_and(|id| self.uses_next(id))
            {
                operation["enabled"] = json!(false);
            }
        }
    }

    pub(crate) fn publish(&self, operation: &mut Operation, outcome: &mut Value) {
        match self.0.get(&operation.id) {
            Some(EnginePlan::Fallback(note)) => {
                let note = format!("{note}. Using camlib.");
                if let Some(readouts) = operation.readouts.as_object_mut() {
                    readouts.insert("engineNote".into(), json!(note));
                }
                outcome["engineNote"] = json!(note);
            }
            Some(EnginePlan::Preview(preview)) => {
                outcome["engine"] = json!(Engine::Next);
                operation.regions.clear();
                match preview {
                    Ok(toolpath) => {
                        operation.tool_ids = vec![toolpath.tool.0.clone()];
                        outcome["toolpath"] = json!(toolpath);
                        outcome["status"] = json!("preview");
                        outcome["reason"] =
                            json!("Next preview requires lowering before simulation or posting");
                    }
                    Err(error) => {
                        outcome["status"] = json!("refused");
                        outcome["reason"] = json!(error.to_string());
                    }
                }
            }
            None => {}
        }
    }
}

#[cfg(test)]
mod tests;
