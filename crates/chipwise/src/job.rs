//! Layer 1: the part, and the authored job with its stock and setups.

use std::sync::Arc;

pub use chipwise_cam::geometry_identity::{EdgeReference, FaceReference};
pub use chipwise_cam::{
    BarAxis, BarBlank, Bounds, Coolant, Fixture, FixtureKind, Fixtures, Job, JobPreferences,
    MachineOverrides, Operation, OperationTargets, Origin, OriginAxis, OriginXY, OriginZ, Place,
    Reference, Setup, SetupAxes, SetupAxis, SetupFixture, Size, Stock, StockAccuracy,
    ToolSelection, Workholding,
};

use crate::Error;

/// Analysed part geometry. Cheap to clone and share between documents.
#[derive(Clone)]
pub struct Part {
    inner: Arc<chipwise_cam::Part>,
}

impl Part {
    /// Read and analyse a STEP file.
    pub fn from_step(bytes: &[u8]) -> Result<Self, Error> {
        chipwise_cam::analyse_step(bytes)
            .map(|part| Self {
                inner: Arc::new(part),
            })
            .map_err(Error::InvalidPart)
    }

    /// Import with a tighter ceiling on nominal face tessellation deflection.
    /// The limit is in mm; the minimum supported limit is 0.0001 mm.
    /// Mesh positions keep kernel precision. This never coarsens the
    /// default mesh or changes the source digest.
    /// Store the requested ceiling in `Job::step` to reproduce the import.
    pub fn from_step_with_mesh_limit(bytes: &[u8], limit_mm: f64) -> Result<Self, Error> {
        chipwise_cam::analyse_step_with_mesh_limit(bytes, limit_mm)
            .map(|part| Self {
                inner: Arc::new(part),
            })
            .map_err(Error::InvalidPart)
    }

    /// Open the STEP product at the resolution named by a saved job.
    pub fn from_step_for_job(bytes: &[u8], job: &Job) -> Result<Self, Error> {
        let reference = &job.step;
        chipwise_cam::StepReference::validate_mesh_limit(reference.mesh_limit_mm)
            .map_err(Error::InvalidJob)?;
        let part = match reference.mesh_limit_mm {
            Some(limit) => {
                chipwise_cam::analyse_step_product_with_mesh_limit(bytes, reference.product, limit)
            }
            None => chipwise_cam::analyse_step_product(bytes, reference.product),
        }
        .map_err(Error::InvalidPart)?;
        if !reference.sha256.is_empty() && reference.sha256 != part.sha256 {
            return Err(Error::InvalidJob(
                "The job was saved for a different part.".into(),
            ));
        }
        job.check_step_frame(&part).map_err(Error::InvalidJob)?;
        Ok(Self {
            inner: Arc::new(part),
        })
    }

    pub(crate) fn from_host_step(bytes: &[u8], ids: Vec<String>) -> Result<Self, Error> {
        let mut part = chipwise_cam::analyse_step(bytes).map_err(Error::InvalidPart)?;
        part.set_host_face_ids(ids).map_err(Error::InvalidPart)?;
        Ok(Self {
            inner: Arc::new(part),
        })
    }

    pub fn face_reference(&self, index: usize) -> Option<FaceReference> {
        self.inner.face_reference(index)
    }

    pub fn edge_reference(&self, index: usize) -> Option<EdgeReference> {
        self.inner.edge_reference(index)
    }

    /// SHA-256 of the source bytes, in lowercase hex. A job names its part
    /// by this.
    pub fn sha256(&self) -> &str {
        &self.inner.sha256
    }

    /// The part's bounding box in the model frame, in millimetres.
    pub fn bounds(&self) -> Bounds {
        self.inner.bbox
    }

    /// The host's id of the face with this index, for a part the host built.
    /// Face indices are what picks, targets and findings name.
    pub fn host_face_id(&self, index: usize) -> Option<&str> {
        self.inner.host_face_id(index)
    }

    /// The index of the face the host gave this id.
    pub fn face_index(&self, host_id: &str) -> Option<usize> {
        self.inner.host_face_index(host_id)
    }

    /// Query a trimmed STEP spline in the part frame. The face handle
    /// borrows this geometry snapshot and never needs a live CAD host.
    pub fn freeform_face(
        &self,
        id: crate::freeform::FaceId,
    ) -> Result<crate::freeform::FreeformFace<'_>, crate::freeform::FaceError> {
        self.inner.freeform_face(id)
    }

    /// The core part record, for crates of this workspace.
    #[doc(hidden)]
    pub fn inner(&self) -> &chipwise_cam::Part {
        &self.inner
    }
}

/// A document's revision number. Each result records the number it was
/// made from. Numbers are local to a document's history.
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
    // Allocation identity distinguishes snapshots with the same revision number.
    snapshot: Arc<Rev>,
}

impl Document {
    /// A document for `part`. The job is bound to the part: its part
    /// reference is set to this part's hash.
    pub fn new(part: Part, mut job: Job) -> Self {
        job.step.sha256 = part.sha256().to_owned();
        job.step.frame = part.inner().step_frame();
        Self {
            part,
            job,
            snapshot: Arc::new(Rev(1)),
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
        job.check_step_frame(part.inner())
            .map_err(Error::InvalidJob)?;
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
        *self.snapshot
    }

    pub(crate) fn snapshot(&self) -> &Arc<Rev> {
        &self.snapshot
    }

    /// Change the job and return its new revision. Earlier results are stale.
    /// If the callback panics, partial changes remain and the part binding
    /// is restored.
    pub fn edit(&mut self, change: impl FnOnce(&mut Job)) -> Rev {
        struct RestorePartBinding<'a> {
            job: &'a mut Job,
            sha256: String,
            frame: Option<chipwise_cam::StepFrame>,
        }

        impl Drop for RestorePartBinding<'_> {
            fn drop(&mut self) {
                self.job.step.sha256 = std::mem::take(&mut self.sha256);
                self.job.step.frame = self.frame;
            }
        }

        let rev = Rev(self.rev().0 + 1);
        self.snapshot = Arc::new(rev);
        let binding = RestorePartBinding {
            job: &mut self.job,
            sha256: self.part.sha256().to_owned(),
            frame: self.part.inner().step_frame(),
        };
        change(binding.job);
        rev
    }
}
