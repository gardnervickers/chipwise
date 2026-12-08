//! A setup's work frame.

use chipwise_cam::Planned;
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::program::plan_setup;

pub type Vec3 = [f64; 3];

#[derive(Clone, Copy)]
pub struct Frame {
    pub origin: Vec3,
    pub rows: [Vec3; 3],
}

impl Frame {
    pub fn from_setup(setup: &Value) -> Result<Self, String> {
        Ok(Self {
            origin: read(&setup["origin_model"], "setup origin")?,
            rows: read(&setup["rotation"], "setup rotation")?,
        })
    }

    pub fn direction(self, direction: Vec3) -> Vec3 {
        self.rows.map(|row| dot(row, direction))
    }

    pub fn work(self, point: Vec3) -> Vec3 {
        self.direction(std::array::from_fn(|i| point[i] - self.origin[i]))
    }

    /// A direction in this setup's work frame, in the model frame.
    pub fn model_direction(self, direction: Vec3) -> Vec3 {
        std::array::from_fn(|i| (0..3).map(|j| self.rows[j][i] * direction[j]).sum())
    }

    pub fn model(self, point: Vec3) -> Vec3 {
        std::array::from_fn(|i| {
            self.origin[i] + (0..3).map(|j| self.rows[j][i] * point[j]).sum::<f64>()
        })
    }

    pub fn model_to_work(
        self,
    ) -> Result<chipwise_geom::Rigid<chipwise_geom::Part, chipwise_geom::Work>, String> {
        use chipwise_geom::glam::{DMat3, DQuat, DVec3};

        let [x, y, z] = self.rows.map(DVec3::from_array);
        let rotation = DQuat::from_mat3(&DMat3::from_cols(x, y, z).transpose());
        chipwise_geom::Rigid::from_rotation_translation(rotation, self.work([0.0; 3]).into())
            .map_err(|error| error.to_string())
    }

    /// Map a point in this setup's stock frame to another setup's stock frame.
    pub fn transform_into(self, other: Self) -> chipwise_kinematics::Transform {
        let shift = other.work(self.origin);
        std::array::from_fn(|i| match (i / 4, i % 4) {
            (3, 3) => 1.,
            (3, _) => 0.,
            (row, 3) => shift[row],
            (row, col) => dot(other.rows[row], self.rows[col]),
        })
    }
}

pub(crate) fn read<T: DeserializeOwned>(value: &Value, label: &str) -> Result<T, String> {
    T::deserialize(value).map_err(|error| format!("{label}: {error}"))
}

pub fn dot(a: Vec3, b: Vec3) -> f64 {
    (0..3).map(|i| a[i] * b[i]).sum()
}

/// The work frame of a setup of the plan, or of its first setup.
pub fn setup_frame(planned: &Planned, setup: Option<&str>) -> Result<Frame, String> {
    Frame::from_setup(plan_setup(planned, setup)?)
}
