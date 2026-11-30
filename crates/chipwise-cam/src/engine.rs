//! Strategy registration and dispatch for canonical part-frame toolpaths.

#![forbid(unsafe_code)]

use std::{collections::BTreeMap, fmt, sync::OnceLock};

use chipwise_feeds::MachineProfile;
use chipwise_toolpath::{Toolpath, ValidateOptions, ValidationError};
use serde_json::Value;

use crate::{Bounds, Job, Operation, Part, Planned, Setup, Stock, effective_tool_library};

/// Resolved job inputs for one operation's canonical toolpath.
pub struct NextPlanInput<'a> {
    pub job: &'a Job,
    pub operation: &'a Operation,
    /// Resolved operation targets and setup-local feature geometry.
    pub geometry: &'a Value,
    pub setup: &'a Setup,
    pub part: &'a Part,
    pub stock: &'a Stock,
    /// Stock bounds in the part frame before any operation executes.
    pub stock_bounds: Bounds,
    /// Effective catalog rows after applying job-level restrictions.
    pub tools: &'a [Value],
    /// The resolved tool, if selected during cutting resolution.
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
                write!(f, "no strategy available yet for {kind}")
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

    /// Preview one operation with its registered strategy.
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
        let geometry = planned.plan["setups"]
            .as_array()
            .into_iter()
            .flatten()
            .flat_map(|setup| setup["operations"].as_array().into_iter().flatten())
            .find(|target| target["id"] == id)
            .ok_or_else(|| {
                input_error(operation, "The operation has no resolved setup geometry")
            })?;
        if let Some(reason) = geometry["refusal"].as_str() {
            return Err(input_error(operation, reason));
        }
        run(
            planner, part, job, operation, geometry, stock, &library, &machine,
        )
    }

    pub(crate) fn planner(&self, kind: &str) -> Result<&dyn NextPlanner, NextPlanError> {
        self.planners
            .get(kind)
            .map(Box::as_ref)
            .ok_or_else(|| NextPlanError::UnsupportedKind { kind: kind.into() })
    }
}

fn input_error(operation: &Operation, message: impl Into<String>) -> NextPlanError {
    NextPlanError::Input {
        operation: operation.id.clone(),
        message: message.into(),
    }
}

pub(crate) fn run(
    planner: &dyn NextPlanner,
    part: &Part,
    job: &Job,
    operation: &Operation,
    geometry: &Value,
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
        .or_else(|| {
            operation
                .calculated
                .as_ref()
                .and_then(|cut| cut.get("tool"))
        })
        .and_then(Value::as_str)
        .map(|id| -> Result<Value, NextPlanError> {
            let mut tool = tools
                .iter()
                .find(|tool| tool["id"] == id)
                .cloned()
                .ok_or_else(|| {
                    input_error(
                        operation,
                        format!("Tool {id} is outside the effective catalog"),
                    )
                })?;
            if let Some(stickout) = operation
                .calculated
                .as_ref()
                .and_then(|cut| cut.get("stickout_mm"))
            {
                tool["stickout"] = stickout.clone();
            }
            Ok(tool)
        })
        .transpose()?;
    let machine_definition = crate::catalogs::machine_profile(&job.machine)
        .map_err(|message| input_error(operation, message))?;
    let input = NextPlanInput {
        job,
        operation,
        geometry,
        setup,
        part,
        stock: &job.stock,
        stock_bounds,
        tools,
        tool: tool.as_ref(),
        machine,
        machine_definition,
    };
    let options = planner.validation_options(&input);
    let path = planner.plan(input)?;
    if path.op.0 != operation.id {
        return Err(input_error(
            operation,
            format!("Toolpath belongs to operation {}", path.op.0),
        ));
    }
    path.validate(&options)
        .map_err(|diagnostics| NextPlanError::InvalidToolpath {
            operation: operation.id.clone(),
            diagnostics,
        })?;
    Ok(path)
}

#[cfg(test)]
mod tests;
