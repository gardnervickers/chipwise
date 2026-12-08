//! Layer 1: the part, and the authored job with its stock and setups.

use std::sync::Arc;

pub use chipwise_cam::{
    BarAxis, BarBlank, Bounds, Coolant, Fixture, FixtureKind, Fixtures, Job, JobPreferences,
    MachineOverrides, Operation, OperationTargets, Origin, OriginAxis, OriginXY, OriginZ,
    Place, Reference, Setup, SetupAxes, SetupAxis, SetupFixture, Size, Stock, ToolSelection,
    Workholding,
};

use crate::Error;

/// Analysed part geometry. Cheap to clone and share between documents.
#[derive(Clone)]
pub struct Part(Arc<chipwise_cam::Part>);

impl Part {
    /// Read and analyse a STEP file.
    pub fn from_step(bytes: &[u8]) -> Result<Self, Error> {
        chipwise_cam::analyse_step(bytes)
            .map(|part| Self(Arc::new(part)))
            .map_err(Error::InvalidPart)
    }

    /// SHA-256 of the source bytes, in lowercase hex. A job names its part
    /// by this.
    pub fn sha256(&self) -> &str {
        &self.0.sha256
    }

    /// The part's bounding box in the model frame, in millimetres.
    pub fn bounds(&self) -> Bounds {
        self.0.bbox
    }

    /// The core part record, for crates of this workspace.
    #[doc(hidden)]
    pub fn inner(&self) -> &chipwise_cam::Part {
        &self.0
    }
}

/// A document's revision. Every edit gives a new one, and each result
/// records the revision it was made from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Rev(u64);

impl Rev {
    pub fn get(self) -> u64 {
        self.0
    }
}

/// A part and the job authored for it.
#[derive(Clone)]
pub struct Document {
    part: Part,
    job: Job,
    rev: Rev,
}

impl Document {
    /// A document for `part`. The job is bound to the part: its part
    /// reference is set to this part's hash.
    pub fn new(part: Part, mut job: Job) -> Self {
        job.step.sha256 = part.sha256().to_owned();
        Self {
            part,
            job,
            rev: Rev(1),
        }
    }

    /// Open a saved job for `part`. A job saved for other geometry is
    /// refused.
    pub fn load(part: Part, bytes: &[u8]) -> Result<Self, Error> {
        let job = chipwise_cam::authoring::read_job(bytes)
            .map_err(|error| Error::InvalidJob(error.to_string()))?;
        if !job.step.sha256.is_empty() && job.step.sha256 != part.sha256() {
            return Err(Error::InvalidJob(
                "The job was saved for a different part.".into(),
            ));
        }
        Ok(Self::new(part, job))
    }

    /// The job as bytes that [Document::load] reads.
    pub fn save(&self) -> Vec<u8> {
        serde_json::to_vec_pretty(&self.job).expect("a job is plain data")
    }

    pub fn part(&self) -> &Part {
        &self.part
    }

    pub fn job(&self) -> &Job {
        &self.job
    }

    pub fn rev(&self) -> Rev {
        self.rev
    }

    /// Change the job. Returns the new revision; results made from earlier
    /// revisions are stale.
    pub fn edit(&mut self, change: impl FnOnce(&mut Job)) -> Rev {
        change(&mut self.job);
        self.job.step.sha256 = self.part.sha256().to_owned();
        self.rev = Rev(self.rev.0 + 1);
        self.rev
    }
}
