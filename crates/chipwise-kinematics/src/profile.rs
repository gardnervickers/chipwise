//! TCP machine data and per-job mounting, tool and carriage references.
#![warn(missing_docs)]

use std::{
    collections::BTreeMap,
    fmt, fs,
    path::{Path, PathBuf},
};

use chipwise_geom::{Unit3, Vec3};
use chipwise_tools::{Machine, RotarySide, TcpCodes};

use crate::{Error, IDENTITY, Joint, JointName, Joints, Kinematics, Transform, for_machine};

#[path = "body_profile.rs"]
mod body_profile;
use body_profile::BodyProfile;
pub use body_profile::{BodyMount, BodyProfileError, MachineBody};

/// Physical rotary travel, in unwrapped degrees.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum RotaryTravel {
    /// No mechanical travel bounds, independently of controller address wrapping.
    Continuous,
    /// Inclusive physical limits.
    Limited {
        /// Low limit in degrees.
        min: f64,
        /// High limit in degrees.
        max: f64,
    },
}

impl RotaryTravel {
    /// Whether a physical angle fits these bounds.
    pub fn contains(self, degrees: f64) -> bool {
        degrees.is_finite()
            && match self {
                Self::Continuous => true,
                Self::Limited { min, max } => (min..=max).contains(&degrees),
            }
    }
}

/// One rotary stage in the validated chain, with its zero-angle geometry.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RotaryProfile {
    /// Joint address in the legacy XYZABC layout.
    pub name: JointName,
    /// Unit direction at zero angles in work space.
    pub direction: Unit3,
    /// Whether the stage moves the table or head.
    pub side: RotarySide,
    /// Multiplier from physical angle to right-handed rotation.
    pub sign: f64,
    /// Physical rotary travel.
    pub travel: RotaryTravel,
    /// Whether the rotary can make full revolutions independently of address wrapping.
    pub continuous: bool,
    /// Inclusive absolute winding limit, in degrees, for a continuous rotary.
    pub winding_limit_deg: Option<f64>,
    /// Whether to prefer rotary commands closer to zero.
    pub prefer_unwound: bool,
    /// Maximum rate in degrees per second, when supplied by the machine.
    pub max_rate: Option<f64>,
    /// Maximum acceleration in degrees per second squared.
    pub max_acceleration: Option<f64>,
    /// Table pivot in zero-angle work space, or head pivot relative to the gauge point.
    pub pivot: [f64; 3],
}

/// Immutable machine profile backed by the same transforms as the simulator.
#[derive(Debug, Clone)]
pub struct MachineModel {
    source: Machine,
    physical: Machine,
    one_turn: Machine,
    linear: Vec<Joint>,
    rotaries: Vec<RotaryProfile>,
    body_rotary: Option<RotaryProfile>,
    body_profile: BodyProfile,
    tcp: TcpCodes,
}

/// Failed machine-profile construction or lookup.
#[derive(Debug)]
pub enum ProfileError {
    /// The underlying machine or layout is invalid.
    Kinematics(Error),
    /// The profile declares no TCP on and off codes. Retained for callers
    /// that require tool-centre-point control.
    MissingTcp,
    /// The currently supported inverse accepts at most two rotary stages.
    TooManyRotaries,
    /// A continuous rotary declaration is malformed or references an absent rotary.
    ContinuousRotaries,
    /// A per-axis winding limit is invalid for the installed rotary.
    InvalidWindingLimit(String),
    /// An unknown bundled machine name was requested.
    UnknownMachine(String),
    /// A JSON or YAML machine record failed to decode.
    Json(String),
    /// Reading a profile file failed.
    File {
        /// Requested profile file.
        path: PathBuf,
        /// File I/O error.
        error: std::io::Error,
    },
    /// The machine body profile failed validation.
    Body(BodyProfileError),
}

impl fmt::Display for ProfileError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Kinematics(error) => error.fmt(f),
            Self::MissingTcp => f.write_str("A TCP machine profile must specify TCP modal codes."),
            Self::TooManyRotaries => {
                f.write_str("TCP lowering supports at most two rotary stages.")
            }
            Self::ContinuousRotaries => {
                f.write_str("continuous_rotaries must list distinct installed rotary addresses.")
            }
            Self::InvalidWindingLimit(axis) => write!(
                f,
                "Rotary {axis} requires continuous travel and a finite positive winding_limit_deg."
            ),
            Self::UnknownMachine(name) => write!(f, "Unknown bundled machine profile {name:?}."),
            Self::Json(error) => f.write_str(error),
            Self::File { path, error } => {
                write!(f, "Cannot read machine profile {}: {error}", path.display())
            }
            Self::Body(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for ProfileError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Kinematics(error) => Some(error),
            Self::File { error, .. } => Some(error),
            Self::Body(error) => Some(error),
            _ => None,
        }
    }
}

impl MachineModel {
    /// Read a machine JSON record and validate it for TCP lowering.
    pub fn from_json(json: &str) -> Result<Self, ProfileError> {
        let machine =
            Machine::from_yaml(json).map_err(|error| ProfileError::Json(error.to_string()))?;
        Self::from_machine(&machine)
    }

    /// Load a YAML or JSON machine profile. STL paths are relative to this file.
    pub fn from_path(path: impl AsRef<Path>) -> Result<Self, ProfileError> {
        let path = path.as_ref();
        let input = fs::read_to_string(path).map_err(|error| ProfileError::File {
            path: path.to_owned(),
            error,
        })?;
        let machine =
            Machine::from_yaml(&input).map_err(|error| ProfileError::Json(error.to_string()))?;
        Self::build(&machine, path.parent(), None)
    }

    /// Build from the shared machine model, accepting the legacy `continuous_rotaries` list.
    /// Use [`Self::from_machine_in`] when the record references STL files.
    pub fn from_machine(machine: &Machine) -> Result<Self, ProfileError> {
        Self::build(machine, None, None)
    }

    /// Build from a parsed record and resolve its STL paths against `directory`.
    pub fn from_machine_in(
        machine: &Machine,
        directory: impl AsRef<Path>,
    ) -> Result<Self, ProfileError> {
        Self::build(machine, Some(directory.as_ref()), None)
    }

    /// Apply a job's rotary sign and, for a pivot post, fill missing linear
    /// rates from the profile's ceiling. Keep the validated body snapshot.
    pub fn with_rotary_motion(
        self,
        sign: Option<f64>,
        fill_linear_rates: bool,
    ) -> Result<Self, ProfileError> {
        if self.rotaries.is_empty() || (sign.is_none() && !fill_linear_rates) {
            return Ok(self);
        }
        let mut machine = self.source;
        if let Some(sign) = sign {
            for axis in machine.rotary.iter_mut().chain(machine.rotaries.iter_mut()) {
                axis.sign = sign;
            }
        }
        if fill_linear_rates {
            let ceiling = machine.max_rapid_mm_min.unwrap_or(machine.max_feed_mm_min) / 60.0;
            let motion = machine.linear_motion.get_or_insert_with(Default::default);
            for axis in [&mut motion.x, &mut motion.y, &mut motion.z] {
                axis.max_velocity.get_or_insert(ceiling);
            }
        }
        Self::build(&machine, None, Some(self.body_profile))
    }

    fn build(
        machine: &Machine,
        directory: Option<&Path>,
        loaded: Option<BodyProfile>,
    ) -> Result<Self, ProfileError> {
        // A controller without tool-centre-point control declares no codes.
        // Posts that write machine-aligned coordinates do not need them.
        let tcp = machine.tcp.clone().unwrap_or(TcpCodes {
            on: Vec::new(),
            off: Vec::new(),
        });
        if machine.rotary_axes().len() > 2 {
            return Err(ProfileError::TooManyRotaries);
        }
        let kin = for_machine(machine, IDENTITY).map_err(ProfileError::Kinematics)?;
        let mut continuous = Vec::new();
        if let Some(value) = machine.additional_fields.get("continuous_rotaries") {
            for entry in value
                .as_sequence()
                .ok_or(ProfileError::ContinuousRotaries)?
            {
                let name = entry.as_str().ok_or(ProfileError::ContinuousRotaries)?;
                if continuous.contains(&name) || !kin.rotary().iter().any(|axis| axis.name == name)
                {
                    return Err(ProfileError::ContinuousRotaries);
                }
                continuous.push(name);
            }
        }
        let rotaries = kin
            .rotary()
            .iter()
            .map(|axis| {
                let continuous = axis.continuous || continuous.contains(&axis.name.as_str());
                let travel = match axis.winding_limit_deg {
                    Some(limit) if continuous && limit.is_finite() && limit > 0.0 => {
                        RotaryTravel::Limited {
                            min: -limit,
                            max: limit,
                        }
                    }
                    Some(_) => return Err(ProfileError::InvalidWindingLimit(axis.name.clone())),
                    None if continuous => RotaryTravel::Continuous,
                    None => RotaryTravel::Limited {
                        min: axis.min,
                        max: axis.max,
                    },
                };
                Ok(RotaryProfile {
                    name: JointName::parse(&axis.name)
                        .ok_or(ProfileError::Kinematics(Error::InvalidRotary))?,
                    direction: Unit3::new(Vec3::from_array(axis.axis))
                        .ok_or(ProfileError::Kinematics(Error::InvalidRotary))?,
                    side: axis.moves,
                    sign: axis.sign,
                    travel,
                    continuous,
                    winding_limit_deg: axis.winding_limit_deg,
                    prefer_unwound: axis.prefer_unwound,
                    max_rate: axis.max_velocity,
                    max_acceleration: axis.max_acceleration,
                    pivot: axis.center,
                })
            })
            .collect::<Result<Vec<_>, _>>()?;
        let body_profile = match loaded {
            Some(profile) => profile,
            None => {
                BodyProfile::load(machine, kin.joints(), directory).map_err(ProfileError::Body)?
            }
        };
        let mut one_turn = machine.clone();
        let mut physical = machine.clone();
        for axis in one_turn
            .rotaries
            .iter_mut()
            .chain(one_turn.rotary.iter_mut())
        {
            axis.min = -180.0;
            axis.max = 180.0;
        }
        for axis in physical
            .rotaries
            .iter_mut()
            .chain(physical.rotary.iter_mut())
        {
            if axis.continuous || continuous.contains(&axis.name.as_str()) {
                // The shared inverse accepts finite endpoints for unbounded axes.
                let limit = axis.winding_limit_deg.unwrap_or(1e15);
                axis.min = -limit;
                axis.max = limit;
            }
        }
        Ok(Self {
            source: machine.clone(),
            physical,
            one_turn,
            linear: kin
                .joints()
                .iter()
                .copied()
                .filter(|joint| !joint.name.is_rotary())
                .collect(),
            rotaries,
            body_rotary: None,
            body_profile,
            tcp,
        })
    }

    /// The effective work-frame machine record, including its TCP configuration.
    pub fn machine(&self) -> &Machine {
        &self.source
    }

    /// Set the job's validated controller override without reopening the
    /// profile's collision meshes or changing the machine kinematics.
    pub fn set_controller_blend(&mut self, blend: chipwise_tools::ControllerBlend) {
        self.source.controller_blend = Some(blend);
    }

    /// Set the post's cycle capabilities on an already validated profile.
    pub fn set_cycle_options(&mut self, rigid_tapping: bool, canned_cycles: Option<bool>) {
        self.source.rigid_tapping = rigid_tapping;
        if let Some(enabled) = canned_cycles {
            self.source
                .additional_fields
                .insert("canned_cycles".into(), serde_yaml::Value::Bool(enabled));
        } else {
            self.source.additional_fields.remove("canned_cycles");
        }
    }

    /// Physical linear joints in address order. Velocity is in mm/s.
    pub fn linear(&self) -> &[Joint] {
        &self.linear
    }

    /// Stage order is table then head, innermost stage first on each side.
    pub fn rotaries(&self) -> &[RotaryProfile] {
        &self.rotaries
    }

    /// Express a single table A in a work offset touched off on its axis.
    /// Machine bodies still rotate about the original, table-datum pivot.
    pub fn zero_on_a_axis(&mut self) {
        let [axis] = self.rotaries.as_mut_slice() else {
            return;
        };
        if axis.side != RotarySide::Table || axis.name != JointName::A {
            return;
        }
        self.body_rotary.get_or_insert(*axis);
        axis.pivot = [0.; 3];
        for machine in [&mut self.source, &mut self.physical, &mut self.one_turn] {
            for stage in machine.rotaries.iter_mut().chain(machine.rotary.iter_mut()) {
                stage.center = [0.; 3];
            }
        }
    }

    pub(crate) fn axis_touch_off(&self) -> Option<[f64; 3]> {
        self.body_rotary.map(|axis| axis.pivot)
    }

    pub(crate) fn body_rotaries(&self) -> &[RotaryProfile] {
        self.body_rotary
            .as_ref()
            .map_or(&self.rotaries, std::slice::from_ref)
    }

    /// Validated machine collision geometry, in profile order.
    pub fn bodies(&self) -> &[MachineBody] {
        &self.body_profile.bodies
    }

    /// The same machine without collision bodies, for checks that must not
    /// place the work on a table it does not fit.
    pub fn without_bodies(&self) -> Self {
        let mut model = self.clone();
        model.body_profile.bodies = Vec::new().into();
        model
    }

    /// Whether each of X, Y and Z moves the table side of the machine.
    pub fn table_linear(&self) -> [bool; 3] {
        self.body_profile.table_linear
    }

    /// Gap in mm the profile leaves between its supporting table body and
    /// the seated work, such as the stock a chuck grips behind the part.
    pub fn work_standoff_mm(&self) -> f64 {
        self.body_profile.work_standoff_mm
    }

    /// Whether the profile declares an intentional contact between two bodies.
    pub fn body_pair_excluded(&self, a: &str, b: &str) -> bool {
        self.body_profile.excludes(a, b)
    }

    /// Controller TCP activation and cancellation codes. Both lists are
    /// empty when the profile declares no tool-centre-point control.
    pub fn tcp(&self) -> &TcpCodes {
        &self.tcp
    }

    /// Whether the profile declares tool-centre-point control.
    pub fn has_tcp(&self) -> bool {
        self.source.tcp.is_some()
    }

    /// Build the existing kinematics for this mounting. Use the profile's
    /// inverse enumeration for authoritative travel and winding.
    pub fn kinematics(&self, setup: &Setup) -> Result<Box<dyn Kinematics>, Error> {
        for_machine(&self.physical, setup.work_from_part)
    }

    pub(crate) fn principal_kinematics(&self, setup: &Setup) -> Result<Box<dyn Kinematics>, Error> {
        for_machine(&self.one_turn, setup.work_from_part)
    }

    pub(crate) fn orientation_stages(&self) -> impl Iterator<Item = &RotaryProfile> {
        let table_count = self
            .rotaries
            .iter()
            .take_while(|axis| axis.side == RotarySide::Table)
            .count();
        let (table, head) = self.rotaries.split_at(table_count);
        head.iter().chain(table.iter().rev())
    }
}

/// Mounting and optional physical references for one lowered program.
#[derive(Debug, Clone, serde::Serialize)]
pub struct Setup {
    /// Row-major legacy rigid transform from part to zero-angle work space.
    pub work_from_part: Transform,
    /// Linear machine-minus-work coordinates in mm, before tool length. Together with
    /// gauge length this enables absolute linear travel checks.
    pub work_offset: Option<[f64; 3]>,
    /// Gauge point to zero-angle tip distance in mm, by canonical tool ID.
    pub gauge_lengths: BTreeMap<String, f64>,
    /// Initial physical rotary angles and TCP program tip coordinates.
    pub start_joints: Option<Joints>,
    /// Where the work frame sits on the profile's table bodies, as a
    /// translation into the body datum. It moves the part and workholding for
    /// machine-body clearance only; program coordinates and kinematics keep
    /// `work_from_part`. `None` keeps the work frame as the body datum.
    pub table_from_work: Option<[f64; 3]>,
}

impl Default for Setup {
    fn default() -> Self {
        Self {
            work_from_part: IDENTITY,
            work_offset: None,
            gauge_lengths: BTreeMap::new(),
            start_joints: None,
            table_from_work: None,
        }
    }
}

pub(crate) fn zero_spindle() -> Unit3 {
    Unit3::Z
}

pub(crate) fn part_direction(frame: Transform, direction: Unit3) -> Unit3 {
    let d = direction.get();
    let vector = Vec3::new(
        Vec3::new(frame[0], frame[4], frame[8]).dot(d),
        Vec3::new(frame[1], frame[5], frame[9]).dot(d),
        Vec3::new(frame[2], frame[6], frame[10]).dot(d),
    );
    Unit3::new(vector).unwrap_or(direction)
}
