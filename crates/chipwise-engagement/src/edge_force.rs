//! First-order mechanistic milling forces at a frozen tool pose.
//!
//! Each station describes a quadrature strip of a physical cutting edge.
//! Its uncut chip area is feed since the preceding edge passage times the
//! positive feed projection onto the outward meridian normal times strip
//! width. Only fresh stock contributes. A measured edge coefficient may
//! additionally act along the true length of the engaged edge.
//!
//! Coefficients, geometry of actual teeth, feed and spindle sense are caller
//! inputs. Elastic deflection, dynamic runout, chatter and rubbing in already
//! cut material are outside this rigid, quasi-static model.

use crate::swept_stock::StockColumns;
use crate::{EdgeProbe, EngagementModel, Point, Status};
use serde::{Deserialize, Serialize};
use std::f64::consts::TAU;

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EdgeStation {
    pub radius_mm: f64,
    pub height_mm: f64,
    /// Signed right-handed offset about the tip-to-spindle axis. Includes
    /// helix lead/lag at this station relative to the tooth's phase.
    pub phase_offset_rad: f64,
    /// Outward unit normal in (radial, tip-to-spindle axial) coordinates.
    pub normal: [f64; 2],
    /// Width along the edge projection into the meridian plane, e.g. dz on
    /// an end mill's cylindrical wall or dr on its flat bottom.
    pub width_mm: f64,
    /// Actual spatial edge length represented by this station, including helix.
    pub edge_length_mm: f64,
    /// Linear tool-tip advance between this and the preceding edge passage at
    /// this radius and height. For uneven pitch, compute it from that local
    /// pitch and spindle/feed rates. Zero denotes no removal.
    pub feed_per_passage_mm: f64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Tooth {
    /// Right-handed angle at shaft phase zero, from world +X about tool axis.
    pub phase_offset_rad: f64,
    pub stations: Vec<EdgeStation>,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Rotation {
    /// Viewed from the spindle toward the workpiece (usual M3).
    Clockwise,
    Counterclockwise,
}

impl Rotation {
    fn sign(self) -> f64 {
        match self {
            Self::Clockwise => -1.,
            Self::Counterclockwise => 1.,
        }
    }
}

/// Components in order: opposing rotation, opposite the outward normal, and
/// meridian tangent (-normal_axial, normal_radial). On a cylindrical exterior
/// the latter two point inward radially and toward the spindle. Components
/// are signed. Use one coherent basis when fitting coefficients to data.
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ForceCoefficients {
    pub shear_n_per_mm2: [f64; 3],
    pub edge_n_per_mm: [f64; 3],
}

/// Fresh cutting contact at a quadrature point. The station's full true
/// edge length contributes when its midpoint is engaged. Refine the station
/// mesh to resolve contact transitions that fall inside the strip.
#[derive(Clone, Copy, Debug)]
pub struct StationCut<'a> {
    pub tooth_index: usize,
    pub station_index: usize,
    pub station: &'a EdgeStation,
    /// Actual linear advance since the previous edge passage, after feed scaling.
    pub feed_per_passage_mm: f64,
    pub chip_thickness_mm: f64,
    pub chip_area_mm2: f64,
    pub engaged_edge_length_mm: f64,
}

/// Constitutive law for a station in fresh material, evaluated before the
/// contributions of different stations or teeth are summed. Return signed
/// newtons in the basis (opposing rotation, opposite outward normal, meridian
/// tangent). Return an error when the cut falls outside the law's calibration.
/// The caller can carry material, cutting speed, or calibration data in the law.
pub trait EdgeForceLaw: Send + Sync {
    /// Optional validation of model-level calibration before a program is run.
    fn validate(&self) -> Result<(), String> {
        Ok(())
    }
    fn components_n(&self, cut: &StationCut<'_>) -> Result<[f64; 3], String>;
}

impl<L: EdgeForceLaw + ?Sized> EdgeForceLaw for Box<L> {
    fn validate(&self) -> Result<(), String> {
        (**self).validate()
    }
    fn components_n(&self, cut: &StationCut<'_>) -> Result<[f64; 3], String> {
        (**self).components_n(cut)
    }
}

impl EdgeForceLaw for ForceCoefficients {
    fn validate(&self) -> Result<(), String> {
        if self
            .shear_n_per_mm2
            .iter()
            .chain(&self.edge_n_per_mm)
            .all(|x| x.is_finite())
        {
            Ok(())
        } else {
            Err("force coefficients must be finite".into())
        }
    }

    fn components_n(&self, cut: &StationCut<'_>) -> Result<[f64; 3], String> {
        Ok(std::array::from_fn(|i| {
            self.shear_n_per_mm2[i] * cut.chip_area_mm2
                + self.edge_n_per_mm[i] * cut.engaged_edge_length_mm
        }))
    }
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EdgeLoad {
    /// Reaction on the cutter in the workpiece/world coordinate system.
    pub force_world_n: Point,
    /// Signed torque on the cutter about the tip-to-spindle axis, N·m.
    pub torque_nm: f64,
}

impl EdgeLoad {
    pub fn norm_n(&self) -> f64 {
        self.force_world_n[0]
            .hypot(self.force_world_n[1])
            .hypot(self.force_world_n[2])
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RevolutionLoads {
    /// Arithmetic mean of the vector and signed torque over the phase samples.
    pub mean: EdgeLoad,
    /// Largest sampled resultant force magnitude (not a continuous bound).
    pub peak_norm_n: f64,
    pub peak_phase_rad: f64,
    pub peak: EdgeLoad,
}

pub struct EdgeForceModel<L = ForceCoefficients> {
    teeth: Vec<Tooth>,
    law: L,
    rotation: Rotation,
}

impl EdgeForceModel {
    pub fn new(
        teeth: Vec<Tooth>,
        coefficients: ForceCoefficients,
        rotation: Rotation,
    ) -> Result<Self, String> {
        Self::with_law(teeth, coefficients, rotation)
    }
}

impl<L: EdgeForceLaw> EdgeForceModel<L> {
    /// Install a caller-supplied station law. A `Box<dyn EdgeForceLaw>` can
    /// select among unrelated law implementations at runtime.
    pub fn with_law(teeth: Vec<Tooth>, law: L, rotation: Rotation) -> Result<Self, String> {
        law.validate()?;
        if teeth.is_empty() {
            return Err("force model needs at least one tooth".into());
        }
        for (i, tooth) in teeth.iter().enumerate() {
            if !tooth.phase_offset_rad.is_finite() || tooth.stations.is_empty() {
                return Err(format!(
                    "tooth {i} requires a finite phase and at least one station"
                ));
            }
            for (j, s) in tooth.stations.iter().enumerate() {
                let dimensions = [s.radius_mm, s.height_mm, s.feed_per_passage_mm];
                if !dimensions.iter().all(|x| x.is_finite() && *x >= 0.)
                    || ![s.width_mm, s.edge_length_mm]
                        .iter()
                        .all(|x| x.is_finite() && *x > 0.)
                    || s.edge_length_mm < s.width_mm * (1. - 32. * f64::EPSILON)
                    || !s.phase_offset_rad.is_finite()
                    || !s.normal.iter().all(|x| x.is_finite())
                    || (s.normal[0].hypot(s.normal[1]) - 1.).abs() > 1e-8
                {
                    return Err(format!(
                        "invalid dimensions, phase, feed, or unit normal at tooth {i}, station {j}"
                    ));
                }
            }
        }
        Ok(Self {
            teeth,
            law,
            rotation,
        })
    }

    fn pose<'a, S: StockColumns>(
        &self,
        model: &'a EngagementModel<S>,
        index: usize,
        fraction: f64,
    ) -> Result<(EdgeProbe<'a, S>, f64), String> {
        let probe = model.edge_probe(index, fraction)?;
        let motion = &model.stock().moves()[index];
        if motion.rapid {
            return Err("rapid interference has no cutting-force model".into());
        }
        if motion.from == motion.to {
            return Err("stationary motion has no cutting-force model".into());
        }
        Ok((probe, f64::from(motion.dir)))
    }

    /// Shaft phase increases with elapsed rotation for either spindle sense.
    /// Tool axis points toward the spindle; from that viewpoint +X is the
    /// zero-phase tooth and CCW is positive. Reversing setup mirrors world Y.
    pub fn at_phase<S: StockColumns>(
        &self,
        model: &EngagementModel<S>,
        index: usize,
        fraction: f64,
        phase_rad: f64,
    ) -> Result<EdgeLoad, String> {
        if !phase_rad.is_finite() {
            return Err("shaft phase must be finite".into());
        }
        let (probe, dir) = self.pose(model, index, fraction)?;
        self.load(&probe, dir, phase_rad, 1.)
    }

    fn load<S: StockColumns>(
        &self,
        probe: &EdgeProbe<'_, S>,
        dir: f64,
        phase_rad: f64,
        feed_scale: f64,
    ) -> Result<EdgeLoad, String> {
        let spin = self.rotation.sign();
        let shaft = spin * phase_rad.rem_euclid(TAU);
        let mut load = EdgeLoad::default();
        for (tooth_index, tooth) in self.teeth.iter().enumerate() {
            let flute = shaft + tooth.phase_offset_rad.rem_euclid(TAU);
            for (station_index, s) in tooth.stations.iter().enumerate() {
                let azimuth = dir * (flute + s.phase_offset_rad.rem_euclid(TAU));
                let hit = probe.contact(s.radius_mm, s.height_mm, azimuth, s.normal)?;
                if hit.status != Status::Ok {
                    return Err(format!(
                        "cutting force is indeterminate for {:?} edge contact",
                        hit.status
                    ));
                }
                if hit.chip_projection == 0. || s.feed_per_passage_mm == 0. || feed_scale == 0. {
                    continue;
                }
                let feed_per_passage_mm = s.feed_per_passage_mm * feed_scale;
                let chip_thickness_mm = feed_per_passage_mm * hit.chip_projection;
                let chip_area_mm2 = chip_thickness_mm * s.width_mm;
                if !chip_area_mm2.is_finite() || !chip_thickness_mm.is_finite() {
                    return Err(format!(
                        "non-finite chip dimensions at tooth {tooth_index}, station {station_index}"
                    ));
                }
                let components = self
                    .law
                    .components_n(&StationCut {
                        tooth_index,
                        station_index,
                        station: s,
                        feed_per_passage_mm,
                        chip_thickness_mm,
                        chip_area_mm2,
                        engaged_edge_length_mm: s.edge_length_mm,
                    })
                    .map_err(|e| format!("tooth {tooth_index}, station {station_index}: {e}"))?;
                if !components.iter().all(|v| v.is_finite()) {
                    return Err(format!(
                        "non-finite force from law at tooth {tooth_index}, station {station_index}"
                    ));
                }
                let [tangential, normal, meridional] = components;
                let [nr, nz] = s.normal;
                let radial = -nr * normal - nz * meridional;
                let axial = -nz * normal + nr * meridional;
                let circumferential = -dir * spin * tangential;
                let (sin, cos) = azimuth.sin_cos();
                load.force_world_n[0] += radial * cos - circumferential * sin;
                load.force_world_n[1] += radial * sin + circumferential * cos;
                load.force_world_n[2] += dir * axial;
                load.torque_nm -= spin * s.radius_mm * tangential / 1000.;
            }
        }
        if !load
            .force_world_n
            .iter()
            .chain([&load.torque_nm])
            .all(|v| v.is_finite())
        {
            return Err("non-finite cutting load".into());
        }
        Ok(load)
    }

    /// Evaluate uniformly spaced shaft phases over one revolution at a fixed
    /// pose. Increase phase count and station resolution to assess convergence.
    pub fn over_revolution<S: StockColumns>(
        &self,
        model: &EngagementModel<S>,
        index: usize,
        fraction: f64,
        phase_count: usize,
    ) -> Result<RevolutionLoads, String> {
        self.over_revolution_with_feed_scale(model, index, fraction, phase_count, 1.)
    }

    /// Scale each station's feed since the prior passage. The engaged edge
    /// length term is independent of positive feed, and is zero at zero feed.
    pub fn over_revolution_with_feed_scale<S: StockColumns>(
        &self,
        model: &EngagementModel<S>,
        index: usize,
        fraction: f64,
        phase_count: usize,
        feed_scale: f64,
    ) -> Result<RevolutionLoads, String> {
        if !feed_scale.is_finite() || feed_scale < 0. {
            return Err("feed scale must be finite and nonnegative".into());
        }
        if phase_count == 0 {
            return Err("revolution requires at least one phase sample".into());
        }
        let (probe, dir) = self.pose(model, index, fraction)?;
        let mut result = RevolutionLoads {
            mean: EdgeLoad::default(),
            peak_norm_n: 0.,
            peak_phase_rad: 0.,
            peak: EdgeLoad::default(),
        };
        let weight = 1. / phase_count as f64;
        for i in 0..phase_count {
            let phase = TAU * (i as f64 * weight);
            let load = self.load(&probe, dir, phase, feed_scale)?;
            for axis in 0..3 {
                result.mean.force_world_n[axis] += load.force_world_n[axis] * weight;
            }
            result.mean.torque_nm += load.torque_nm * weight;
            let norm = load.norm_n();
            if !norm.is_finite() {
                return Err("non-finite force magnitude".into());
            }
            if i == 0 || norm > result.peak_norm_n {
                result.peak_norm_n = norm;
                result.peak_phase_rad = phase;
                result.peak = load;
            }
        }
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometry::{AxialBand, AxialBands, GeometryCatalog};
    use crate::{Bounds, Move, Settings, Shape, Tool};
    use std::f64::consts::{FRAC_PI_2, FRAC_PI_3, PI};

    const STOCK: Bounds = Bounds {
        min: [-20., -20., -10.],
        max: [20., 20., 10.],
    };
    const FLAT: Tool = Tool {
        radius: 3.,
        flute_length: 5.,
        shape: Shape::Flat,
    };
    const WALL: EdgeStation = EdgeStation {
        radius_mm: 3.,
        height_mm: 1.,
        phase_offset_rad: 0.,
        normal: [1., 0.],
        width_mm: 2.,
        edge_length_mm: 2.,
        feed_per_passage_mm: 0.1,
    };

    fn motion(tool: Tool, from: Point, to: Point, dir: i8) -> Move {
        Move {
            from,
            to,
            dir,
            tool: Some(tool),
            rapid: false,
        }
    }
    fn slot() -> EngagementModel {
        let pass = motion(FLAT, [-6., 0., 0.], [6., 0., 0.], 1);
        EngagementModel::new(vec![STOCK], vec![pass, pass], Settings::default()).unwrap()
    }
    fn tooth(phase: f64, stations: Vec<EdgeStation>) -> Tooth {
        Tooth {
            phase_offset_rad: phase,
            stations,
        }
    }
    fn coeffs(shear: [f64; 3], edge: [f64; 3]) -> ForceCoefficients {
        ForceCoefficients {
            shear_n_per_mm2: shear,
            edge_n_per_mm: edge,
        }
    }
    fn close(a: f64, b: f64, tol: f64) {
        assert!((a - b).abs() <= tol, "expected {b} ± {tol}, got {a}");
    }
    fn vector(actual: Point, expected: Point, tol: f64) {
        for (a, b) in actual.into_iter().zip(expected) {
            close(a, b, tol);
        }
    }

    #[test]
    fn injected_law_uses_local_radius_chip_size_and_its_calibration_range() {
        struct CalibratedLaw;
        impl EdgeForceLaw for CalibratedLaw {
            fn components_n(&self, cut: &StationCut<'_>) -> Result<[f64; 3], String> {
                if cut.chip_thickness_mm > 0.08 {
                    return Err("chip thickness exceeds 0.08 mm calibration".into());
                }
                let tangential = 100.0 * cut.station.radius_mm * cut.chip_area_mm2;
                let normal = 1000.0 * cut.chip_thickness_mm.powi(2);
                let meridional = 0.5 * cut.engaged_edge_length_mm;
                Ok([tangential, normal, meridional])
            }
        }
        let law: Box<dyn EdgeForceLaw> = Box::new(CalibratedLaw);
        let force = EdgeForceModel::with_law(vec![tooth(0., vec![WALL])], law, Rotation::Clockwise)
            .unwrap();
        let model = slot();
        let load = force
            .over_revolution_with_feed_scale(&model, 0, 0.5, 1, 0.5)
            .unwrap();
        // At phase zero h=0.05 mm, chip area=0.1 mm², radius=3 mm.
        vector(load.peak.force_world_n, [-2.5, 30.0, 1.0], 1e-10);
        close(load.peak.torque_nm, 0.09, 1e-10);
        let problem = force.over_revolution(&model, 0, 0.5, 360).unwrap_err();
        assert!(problem.contains("tooth 0, station 0: chip thickness exceeds"));
        // The same high nominal feed in a previously cleared slot has no loaded station.
        close(
            force.at_phase(&model, 1, 0.5, 0.).unwrap().norm_n(),
            0.,
            1e-10,
        );
    }

    #[test]
    fn straight_slot_mean_sampled_peak_and_recut() {
        let model = slot();
        for (rotation, spin) in [(Rotation::Clockwise, -1.), (Rotation::Counterclockwise, 1.)] {
            let force = EdgeForceModel::new(
                vec![tooth(0., vec![WALL])],
                coeffs([1000., 0., 0.], [0.; 3]),
                rotation,
            )
            .unwrap();
            // Ft=200 cos(theta) N in the leading half. The integral of cos²
            // over its engaged half-turn is pi/2; the peak is at theta=0.
            let rev = force.over_revolution(&model, 0, 0.5, 720).unwrap();
            vector(rev.mean.force_world_n, [0., -spin * 50., 0.], 1e-10);
            close(rev.mean.torque_nm, -spin * 0.6 / PI, 2e-6);
            close(rev.peak_norm_n, 200., 1e-12);
            close(rev.peak_phase_rad, 0., 1e-12);
            vector(rev.peak.force_world_n, [0., -spin * 200., 0.], 1e-10);
            let repeat = force.over_revolution(&model, 1, 0.5, 720).unwrap();
            close(repeat.peak_norm_n, 0., 1e-12);
            close(repeat.mean.torque_nm, 0., 1e-12);
        }
    }

    #[test]
    fn axial_helix_integral_matches_partly_engaged_flute_with_edge_terms() {
        // Over 2 mm the helix advances by pi/3. At phase pi/3 only the first
        // millimetre of the edge is cutting, up to absolute azimuth pi/2.
        let height = 2.;
        let twist = FRAC_PI_3 / height;
        let edge_per_height = (1.0 + (FLAT.radius * twist).powi(2)).sqrt();
        let n = 240;
        let dz = height / n as f64;
        let stations = (0..n)
            .map(|i| {
                let z = (i as f64 + 0.5) * dz;
                EdgeStation {
                    height_mm: z,
                    phase_offset_rad: twist * z,
                    width_mm: dz,
                    edge_length_mm: dz * edge_per_height,
                    ..WALL
                }
            })
            .collect();
        let k = coeffs([1000., 360., -90.], [5., 2., 0.8]);
        let force =
            EdgeForceModel::new(vec![tooth(0., stations)], k, Rotation::Counterclockwise).unwrap();
        let load = force.at_phase(&slot(), 0, 0.5, FRAC_PI_3).unwrap();
        // Closed integrals of sin, cos, sin*cos, and cos² at the engaged
        // helix endpoints. The expressions are independent of station count.
        let (a, b) = (FRAC_PI_3, FRAC_PI_2);
        let (dc, ds) = (b.sin() - a.sin(), a.cos() - b.cos());
        let sc = 0.5 * (b.sin().powi(2) - a.sin().powi(2));
        let cc = (b - a) / 2. + ((2. * b).sin() - (2. * a).sin()) / 4.;
        let [kt, kn, km] = k.shear_n_per_mm2.map(|v| v * WALL.feed_per_passage_mm);
        let [et, en, em] = k.edge_n_per_mm.map(|v| v * edge_per_height);
        let expected = [
            (kt * sc - kn * cc + et * ds - en * dc) / twist,
            (-kt * cc - kn * sc - et * dc - en * ds) / twist,
            (km * dc + em * (b - a)) / twist,
        ];
        vector(load.force_world_n, expected, 0.0002);
        close(
            load.torque_nm,
            -FLAT.radius / 1000. * (kt * dc + et * (b - a)) / twist,
            1e-6,
        );
    }

    #[test]
    fn four_opposed_face_edges_cancel_lateral_force_on_plunge() {
        let station = EdgeStation {
            radius_mm: 2.,
            height_mm: 0.,
            normal: [0., -1.],
            width_mm: 0.5,
            edge_length_mm: 0.5,
            feed_per_passage_mm: 0.04,
            ..WALL
        };
        let teeth = (0..4)
            .map(|i| tooth(i as f64 * FRAC_PI_2, vec![station]))
            .collect();
        let force = EdgeForceModel::new(
            teeth,
            coeffs([100., 500., 120.], [2., 4., 6.]),
            Rotation::Clockwise,
        )
        .unwrap();
        for dir in [-1, 1] {
            let sign = f64::from(dir);
            let m = motion(FLAT, [0., 0., sign * 4.], [0., 0., -4. * sign], dir);
            let model = EngagementModel::new(vec![STOCK], vec![m], Settings::default()).unwrap();
            // Per edge: chip area=.02 mm², Ft=3 N, Fn=12 N. At four equally
            // spaced radii radial and tangential vectors cancel; torques add.
            let load = force.at_phase(&model, 0, 0.5, 0.315).unwrap();
            vector(load.force_world_n, [0., 0., sign * 48.], 1e-12);
            close(load.torque_nm, 0.024, 1e-12);
        }
    }

    #[test]
    fn unequal_pitch_feed_and_two_cutting_radii_set_distinct_torques() {
        let mut catalog = GeometryCatalog::default();
        let geometry = AxialBands::new(vec![
            AxialBand {
                bottom: 0.,
                top: 1.,
                radius: 1.,
            },
            AxialBand {
                bottom: 2.,
                top: 3.,
                radius: 4.,
            },
        ])
        .unwrap();
        let t = catalog.register(geometry).unwrap();
        let m = motion(t, [-5., 0., 0.], [5., 0., 0.], -1);
        let model =
            EngagementModel::with_geometries(vec![STOCK], vec![m], Settings::default(), catalog)
                .unwrap();
        let near = EdgeStation {
            radius_mm: 1.,
            height_mm: 0.5,
            width_mm: 1.,
            edge_length_mm: 1.,
            feed_per_passage_mm: 0.03,
            ..WALL
        };
        let far = EdgeStation {
            radius_mm: 4.,
            height_mm: 2.5,
            feed_per_passage_mm: 0.08,
            ..near
        };
        let teeth = vec![tooth(0., vec![near]), tooth(FRAC_PI_3, vec![far])];
        let force =
            EdgeForceModel::new(teeth, coeffs([1000., 0., 0.], [0.; 3]), Rotation::Clockwise)
                .unwrap();
        // From below, spindle-frame azimuth +60° is world -60°. Ft1=30
        // and Ft2=40 N act at 1 and 4 mm, respectively.
        let load = force.at_phase(&model, 0, 0.5, 0.).unwrap();
        vector(
            load.force_world_n,
            [-40. * FRAC_PI_3.sin(), -50., 0.],
            1e-10,
        );
        close(load.torque_nm, 0.190, 1e-12);
    }

    #[test]
    fn conical_edge_resolves_meridian_components_on_a_ramp() {
        let cutter = Tool {
            shape: Shape::Cone {
                slope: 1.,
                tip_radius: 0.,
            },
            ..FLAT
        };
        let unit = 1. / 2_f64.sqrt();
        let station = EdgeStation {
            radius_mm: 1.,
            height_mm: 1.,
            normal: [unit, -unit],
            ..WALL
        };
        let force = EdgeForceModel::new(
            vec![tooth(0., vec![station])],
            coeffs([30., 40., -10.], [0.; 3]),
            Rotation::Clockwise,
        )
        .unwrap();
        for dir in [-1, 1] {
            let sign = f64::from(dir);
            let m = motion(cutter, [-2., 0., 2. * sign], [2., 0., -2. * sign], dir);
            let model = EngagementModel::new(vec![STOCK], vec![m], Settings::default()).unwrap();
            // Feed is parallel to the outward 45° nose normal. The full
            // nominal chip gives Ft=6 N, Fn=8 N, Fmeridian=-2 N.
            let load = force.at_phase(&model, 0, 0.5, 0.).unwrap();
            vector(
                load.force_world_n,
                [-10. * unit, 6. * sign, 6. * unit * sign],
                1e-10,
            );
        }
    }

    #[test]
    fn scaling_feed_preserves_only_the_engaged_edge_term_at_positive_feed() {
        let force = EdgeForceModel::new(
            vec![tooth(0., vec![WALL])],
            coeffs([500., 0., 0.], [5., 0., 0.]),
            Rotation::Clockwise,
        )
        .unwrap();
        let model = slot();
        // Phase zero: 10 N edge term; 100 N shear at unit feed.
        for (scale, expected) in [(0., 0.), (0.5, 60.), (1., 110.), (2., 210.)] {
            let r = force
                .over_revolution_with_feed_scale(&model, 0, 0.5, 1, scale)
                .unwrap();
            close(r.peak_norm_n, expected, 1e-12);
        }
        assert!(
            force
                .over_revolution_with_feed_scale(&model, 0, 0.5, 2, -1.)
                .is_err()
        );
        assert!(force.over_revolution(&model, 0, 0.5, 0).is_err());
    }

    #[test]
    fn station_requires_physical_edge_length_to_cover_its_meridian_projection() {
        let station = EdgeStation {
            edge_length_mm: WALL.width_mm * 0.9,
            ..WALL
        };
        let layout = vec![tooth(0.0, vec![station])];
        assert!(
            EdgeForceModel::new(layout, coeffs([1.; 3], [0.; 3]), Rotation::Clockwise).is_err()
        );
    }

    #[test]
    fn never_interprets_missing_or_unknown_geometry_as_a_known_zero_force() {
        let bad = motion(
            Tool {
                shape: Shape::Unsupported,
                ..FLAT
            },
            [-6., 0., 0.],
            [6., 0., 0.],
            1,
        );
        let cut = motion(FLAT, bad.from, bad.to, 1);
        let idle = Move {
            to: cut.from,
            ..cut
        };
        let rapid = Move { rapid: true, ..cut };
        let model = EngagementModel::new(
            vec![STOCK],
            vec![bad, cut, idle, rapid],
            Settings::default(),
        )
        .unwrap();
        let station = EdgeStation {
            feed_per_passage_mm: 0.,
            ..WALL
        };
        let force = EdgeForceModel::new(
            vec![tooth(0., vec![station])],
            coeffs([1.; 3], [1.; 3]),
            Rotation::Clockwise,
        )
        .unwrap();
        assert!(force.at_phase(&model, 0, 0.5, 0.).is_err());
        assert!(force.at_phase(&model, 1, 0.5, 0.).is_err());
        assert!(force.at_phase(&model, 2, 0.5, 0.).is_err());
        assert!(force.at_phase(&model, 3, 0.5, 0.).is_err());
        assert!(force.at_phase(&model, 1, 0.5, f64::NAN).is_err());
    }
}
