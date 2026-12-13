//! Shared wire format and providers for the workbench Lab.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs, io,
    path::{Path, PathBuf},
};

use chipwise_dexel::{stock::StockShape, tool::Tool};
use chipwise_geom::TriMesh;
use chipwise_sim::verdict::VolumeSpec;
use chipwise_toolpath::{MoveKind, MoveTag};
use serde::Serialize;

use crate::{
    Case, CaseReport, Error, RunOptions, Tier,
    report::REPORT_VERSION,
    run_case,
    sweep::{Level, Motion, motion, sweep},
};

mod check;
mod machine;

/// Lab wire version, independent of the nested camcheck report version.
pub const VERSION: u32 = 2;
const VOLUME_RESOLUTION: usize = 60;

/// Registered cases and last known acceptance results.
#[derive(Serialize)]
pub struct CaseIndex {
    /// Lab wire version.
    pub schema_version: u32,
    /// Exported report tier, when the provider is static.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tier: Option<Tier>,
    /// Cases in registry order.
    pub cases: Vec<CaseEntry>,
}

/// Case metadata with a nullable verdict before any report has been produced.
#[derive(Serialize)]
pub struct CaseEntry {
    /// Stable slash-separated case ID.
    pub id: String,
    /// Display name.
    pub title: String,
    /// Case filter tags.
    pub tags: Vec<String>,
    /// Last known report verdict.
    pub passed: Option<bool>,
    /// Tier of the cached report.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tier: Option<Tier>,
}

impl CaseEntry {
    /// Make an entry without a verdict.
    pub fn new(case: &Case) -> Self {
        Self {
            id: case.id.clone(),
            title: case.title.clone(),
            tags: case.tags.clone(),
            passed: None,
            tier: None,
        }
    }
}

/// Part-frame display data and timed replay, independent of report tier.
#[derive(Serialize)]
pub struct CaseBundle {
    schema_version: u32,
    case_id: String,
    title: String,
    tags: Vec<String>,
    part: Mesh,
    face_sets: BTreeMap<String, BTreeSet<chipwise_geom::FaceId>>,
    stock: StockShape,
    fixtures: BTreeMap<String, Mesh>,
    tools: Vec<Tool>,
    timeline: Timeline,
    #[serde(skip_serializing_if = "Option::is_none")]
    machine: Option<machine::Replay>,
    #[serde(skip_serializing_if = "Option::is_none")]
    machine_error: Option<String>,
    transform_frames: BTreeMap<String, [f64; 16]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    comparison: Option<Comparison>,
}

#[derive(Serialize)]
struct Mesh {
    positions: Vec<f32>,
    triangles: Vec<u32>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    face_ids: Vec<chipwise_geom::FaceId>,
}

impl From<&TriMesh> for Mesh {
    fn from(mesh: &TriMesh) -> Self {
        Self {
            positions: mesh
                .vertices()
                .iter()
                .flat_map(|vertex| vertex.as_vec3().to_array())
                .collect(),
            triangles: mesh.triangles().iter().flatten().copied().collect(),
            face_ids: mesh.face_of().to_vec(),
        }
    }
}

#[derive(Serialize, PartialEq)]
struct Source {
    op_id: String,
    span: usize,
    item: usize,
    kind: MoveKind,
    tag: MoveTag,
}

#[derive(Serialize)]
struct Timeline {
    total_s: f64,
    poses: Vec<f32>,
    times: Vec<f64>,
    tool: Vec<u32>,
    source: Vec<usize>,
    sources: Vec<Source>,
}

impl From<Motion> for Timeline {
    fn from(motion: Motion) -> Self {
        let count = motion.moves.len();
        let mut timeline = Self {
            total_s: motion.cycle_time_s,
            poses: Vec::with_capacity(12 * count),
            times: Vec::with_capacity(2 * count),
            tool: Vec::with_capacity(count),
            source: Vec::with_capacity(count),
            sources: Vec::new(),
        };
        for (movement, origin) in motion.moves.into_iter().zip(motion.origins) {
            let source = Source {
                op_id: origin.op_id,
                span: origin.span,
                item: origin.item,
                kind: origin.kind,
                tag: origin.tag,
            };
            if timeline.sources.last() != Some(&source) {
                timeline.sources.push(source);
            }
            timeline.source.push(timeline.sources.len() - 1);
            for pose in [movement.from, movement.to] {
                timeline
                    .poses
                    .extend(pose.tip.into_iter().chain(pose.axis).map(|n| n as f32));
            }
            timeline.times.extend([movement.t0, movement.t1]);
            timeline.tool.push(movement.tool.unwrap_or(0));
        }
        timeline
    }
}

#[derive(Serialize)]
struct Comparison {
    toolpath: ComparisonPath,
    metrics: Vec<ComparisonMetric>,
    #[serde(skip_serializing_if = "Option::is_none")]
    final_stock: Option<Mesh>,
}

#[derive(Serialize)]
struct ComparisonPath {
    positions: Vec<f32>,
}

#[derive(Serialize)]
struct ComparisonMetric {
    metric: String,
    unit: String,
    lab: Option<f64>,
    reference: Option<f64>,
}

/// Build the Lab display and playback projection of a canonical case.
pub fn bundle(case: &Case) -> Result<CaseBundle, Error> {
    bundle_from(case, motion(case, Level::L3)?)
}

fn bundle_from(case: &Case, motion: Motion) -> Result<CaseBundle, Error> {
    let (machine, machine_error) = match machine::replay(case, &motion) {
        Ok(replay) => (Some(replay), None),
        Err(error) => (None, Some(error.to_string())),
    };
    let tools = case
        .tools
        .iter()
        .map(crate::case::ToolDefinition::simulator)
        .collect::<Result<_, _>>()?;
    Ok(CaseBundle {
        schema_version: VERSION,
        case_id: case.id.clone(),
        title: case.title.clone(),
        tags: case.tags.clone(),
        part: (&case.part).into(),
        face_sets: case.face_sets.clone(),
        stock: case.stock,
        fixtures: case
            .fixtures
            .iter()
            .map(|fixture| (fixture.name.clone(), (&fixture.mesh).into()))
            .collect(),
        tools,
        timeline: motion.into(),
        machine,
        machine_error,
        transform_frames: case
            .transforms
            .iter()
            .map(|setup| {
                (
                    setup.name.clone(),
                    setup
                        .rigid
                        .inverse()
                        .to_matrix()
                        .transpose()
                        .to_cols_array(),
                )
            })
            .collect(),
        comparison: None,
    })
}

/// Acceptance evidence and optional stock rendering metadata.
#[derive(Serialize)]
pub struct LabReport {
    /// Lab wire version.
    pub schema_version: u32,
    /// Unchanged camcheck report.
    pub report: CaseReport,
    /// Checked-in metrics baseline with matching case ID and report schema.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub baseline: Option<CaseReport>,
    /// Baseline read or schema diagnostic, if applicable.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub baseline_error: Option<String>,
    /// Removal-time volume descriptor. Binary samples are fetched separately.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub volume: Option<VolumeSpec>,
    /// Playback sweep diagnostic, if the volume could not be produced.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub volume_error: Option<String>,
}

/// Metrics directory, overridable for installations running outside a checkout.
pub fn metrics_root() -> PathBuf {
    std::env::var_os("CHIPWISE_LAB_METRICS")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../cam/acceptance/metrics")
        })
}

fn check_id(id: &str) -> Result<(), Error> {
    if id.split('/').any(|segment| {
        matches!(segment, "" | "." | "..")
            || !segment
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"._-".contains(&byte))
    }) {
        return Err(Error::Invalid(format!("Invalid Lab case ID {id:?}")));
    }
    Ok(())
}

fn read_optional(path: &Path) -> Result<Option<Vec<u8>>, Error> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(Error::Invalid(format!(
            "Reading {}: {error}",
            path.display()
        ))),
    }
}

fn decode_json<T: serde::de::DeserializeOwned>(path: &Path, bytes: &[u8]) -> Result<T, Error> {
    serde_json::from_slice(bytes)
        .map_err(|error| Error::Invalid(format!("Reading {}: {error}", path.display())))
}

fn read_baseline(root: &Path, id: &str, tier: Tier) -> Result<Option<CaseReport>, Error> {
    check_id(id)?;
    let mapping = root.join("strategies.json");
    let mut candidates = Vec::new();
    if let Some(bytes) = read_optional(&mapping)? {
        let strategies: BTreeMap<String, String> = decode_json(&mapping, &bytes)?;
        if let Some(group) = strategies.get(id) {
            check_id(group)?;
            if group.contains('/') {
                return Err(Error::Invalid(format!(
                    "Invalid Lab baseline group {group:?}"
                )));
            }
            let tier = match tier {
                Tier::Fast => "fast",
                Tier::Full => "full",
            };
            candidates.push(root.join(group).join(format!("{id}.{tier}.json")));
            candidates.push(root.join(group).join(format!("{id}.json")));
        }
    }
    candidates.push(root.join(format!("{id}.json")));
    for path in candidates {
        if let Some(bytes) = read_optional(&path)? {
            // Check the version before the schema it selects.
            let report: serde_json::Value = decode_json(&path, &bytes)?;
            if report["schema_version"] != REPORT_VERSION || report["case_id"] != id {
                return Err(Error::Invalid(format!(
                    "Baseline {} has an incompatible version or case ID",
                    path.display()
                )));
            }
            return serde_json::from_value(report)
                .map(Some)
                .map_err(|error| Error::Invalid(format!("Reading {}: {error}", path.display())));
        }
    }
    Ok(None)
}

/// Run the requested tier and generate a bounded rendering volume when replay is available.
/// A display sweep failure is kept with the evidence and leaves the report's verdict intact.
pub fn report(
    case: &Case,
    tier: Tier,
    metrics_root: &Path,
) -> Result<(LabReport, Option<Vec<u8>>), Error> {
    let report = run_case(
        case,
        &RunOptions {
            tier,
            ..RunOptions::default()
        },
    )?;
    Ok(lab_report(case, report, tier, metrics_root))
}

/// The Lab evidence for a report already run: its baseline and, when the
/// replay ran, a rendering volume.
fn lab_report(
    case: &Case,
    report: CaseReport,
    tier: Tier,
    metrics_root: &Path,
) -> (LabReport, Option<Vec<u8>>) {
    let (baseline, baseline_error) = match read_baseline(metrics_root, &case.id, tier) {
        Ok(baseline) => (baseline, None),
        Err(error) => (None, Some(error.to_string())),
    };
    let (volume, volume_error, bytes) = if report.metrics.is_some() {
        match sweep(case, Level::L3, report.spacing_mm) {
            Ok(replay) => {
                let volume = replay
                    .simulation
                    .volume(VOLUME_RESOLUTION, replay.motion.cycle_time_s);
                (Some(volume.spec), None, Some(volume.bytes))
            }
            Err(error) => (None, Some(error.to_string()), None),
        }
    } else {
        (None, None, None)
    };
    (
        LabReport {
            schema_version: VERSION,
            report,
            baseline,
            baseline_error,
            volume,
            volume_error,
        },
        bytes,
    )
}

/// Export a set of cases in registry order. Gate failures are exported as evidence.
pub fn export(
    out: &Path,
    cases: &[Case],
    tier: Tier,
    metrics_root: &Path,
) -> Result<(), Box<dyn std::error::Error>> {
    let mut ids = BTreeSet::new();
    for case in cases {
        check_id(&case.id)?;
        if !ids.insert(&case.id) {
            return Err(Error::Invalid(format!("Duplicate Lab case ID {}", case.id)).into());
        }
    }

    fs::create_dir_all(out)?;
    let mut entries = Vec::with_capacity(cases.len());
    for case in cases {
        let report = run_case(
            case,
            &RunOptions {
                tier,
                ..RunOptions::default()
            },
        )?;
        entries.push(export_case(out, case, report, tier, metrics_root)?);
    }
    write_index(out, tier, entries)
}

/// Write one case's Lab files under `out/cases/<id>` from a report already
/// run, then read them back as the Lab will and check them. Returns the
/// case's index entry.
pub fn export_case(
    out: &Path,
    case: &Case,
    report: CaseReport,
    tier: Tier,
    metrics_root: &Path,
) -> Result<CaseEntry, Box<dyn std::error::Error>> {
    check_id(&case.id)?;
    let motion = motion(case, Level::L3)?;
    let display = bundle_from(case, motion.clone())?;
    let (report, volume) = lab_report(case, report, tier, metrics_root);
    let dir = out.join("cases").join(&case.id);
    fs::create_dir_all(&dir)?;
    write_json(&dir.join("case.json"), &display)?;
    if let Some(volume) = volume {
        fs::write(dir.join("volume.bin"), volume)?;
    }
    write_json(&dir.join("report.json"), &report)?;
    check::exported(case, &motion, &dir)?;
    let mut entry = CaseEntry::new(case);
    entry.passed = Some(report.report.passed);
    entry.tier = Some(tier);
    Ok(entry)
}

/// Write the export's index of the cases written by [export_case].
pub fn write_index(
    out: &Path,
    tier: Tier,
    cases: Vec<CaseEntry>,
) -> Result<(), Box<dyn std::error::Error>> {
    write_json(
        &out.join("index.json"),
        &CaseIndex {
            schema_version: VERSION,
            tier: Some(tier),
            cases,
        },
    )
}

fn write_json(path: &Path, data: &impl Serialize) -> Result<(), Box<dyn std::error::Error>> {
    let mut writer = io::BufWriter::new(fs::File::create(path)?);
    serde_json::to_writer(&mut writer, data)?;
    io::Write::flush(&mut writer)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::Value;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    struct Scratch(PathBuf);

    impl Scratch {
        fn new() -> Self {
            // The process id separates test runs. A counter separates parallel
            // tests, and AlreadyExists skips folders left by an earlier run.
            static NEXT: AtomicUsize = AtomicUsize::new(0);
            loop {
                let sequence = NEXT.fetch_add(1, Ordering::Relaxed);
                let path = std::env::temp_dir()
                    .join(format!("chipwise-lab-{}-{sequence}", std::process::id()));
                match fs::create_dir(&path) {
                    Ok(()) => return Self(path),
                    Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                    Err(error) => panic!("create {}: {error}", path.display()),
                }
            }
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn identical_file(first: &Path, second: &Path, relative: impl AsRef<Path>) -> Vec<u8> {
        let relative = relative.as_ref();
        let bytes = fs::read(first.join(relative)).unwrap();
        assert!(
            bytes == fs::read(second.join(relative)).unwrap(),
            "Changed export: {}",
            relative.display()
        );
        bytes
    }

    #[test]
    fn lab_exports_the_exact_catalog_assembly_for_each_barrel_form() {
        use serde_json::json;

        for (form, diameter, tip_diameter, taper_angle, crown_height) in [
            ("tangent", Some(6.0), None, None, Some(2.0)),
            ("taper", None, Some(4.0), Some(5.0), None),
            ("lens", Some(6.0), Some(0.0), None, None),
        ] {
            let catalog: chipwise_tools::Tool = serde_json::from_value(json!({
                "id": form,
                "name": "Test barrel",
                "kind": "barrel_endmill",
                "material": "carbide",
                "units": "mm",
                "stickout": 8.0,
                "geometry": {
                    "diameter": diameter,
                    "tip_diameter": tip_diameter,
                    "taper_angle": taper_angle,
                    "flute_length": 4.0,
                    "corner_radius": 0.25,
                    "shank_diameter": 6.0,
                    "neck_diameter": 4.0,
                    "neck_length": 1.0,
                    "barrel": {
                        "form": form,
                        "profile_radius": 15.0,
                        "contact_zone_length": 2.0,
                        "crown_height": crown_height,
                    }
                },
                "source": { "format": "chipwise" }
            }))
            .unwrap();
            let definition = crate::case::ToolDefinition {
                definition: catalog,
                holder: Some(chipwise_tools::Holder {
                    segments: vec![chipwise_tools::HolderSegment {
                        lower_diameter: 8.0,
                        upper_diameter: 12.0,
                        height: 3.0,
                    }],
                    ..chipwise_tools::Holder::default()
                }),
                tool_number: 1,
            };
            let assembly = definition.assembly().unwrap();
            let tool = definition.simulator().unwrap();
            let wire = serde_json::to_value(tool).unwrap();
            let profile = &wire["revolved"]["profile"];
            assert_eq!(profile, &serde_json::to_value(assembly.profile()).unwrap());
            let rebuilt: Tool = serde_json::from_value(wire).unwrap();
            assert_eq!(rebuilt.revolved.profile(), assembly.profile());

            let with_spindle = definition
                .assembly_with_spindle_nose(Some(chipwise_cutter::AxialCylinder {
                    diameter: 16.0,
                    length: 5.0,
                }))
                .unwrap();
            assert_eq!(with_spindle.cutter(), assembly.cutter());
            assert_eq!(with_spindle.gauge_length(), assembly.gauge_length());
            assert!(with_spindle.components().iter().any(|component| {
                component.kind == chipwise_cutter::ComponentKind::SpindleNose
            }));
        }
    }

    /// Cases small enough to export twice.
    const SMALL: [&str; 4] = [
        "coupon/stepped-block/flat0.5",
        "coupon/cone-frustum/flat0.9",
        "coupon/scallop-plane/ball2",
        "coupon/swarf-twisted-wall/flat1.5",
    ];

    /// The registered cases with these IDs, in this order.
    fn registered(ids: &[&str]) -> Vec<Case> {
        let mut all = crate::cases();
        ids.iter()
            .map(|id| {
                let at = all
                    .iter()
                    .position(|case| case.id == *id)
                    .unwrap_or_else(|| panic!("{id} is not registered"));
                all.swap_remove(at)
            })
            .collect()
    }

    /// Export one case and check it. The Lab mounts it on `machine`.
    fn exports_on(machine: &str, id: &str) {
        let scratch = Scratch::new();
        let out = scratch.0.join("export");
        let baselines = scratch.0.join("metrics");
        let cases = registered(&[id]);
        export(&out, &cases, Tier::Fast, &baselines).unwrap();
        assert_eq!(check_export(&cases, &out, &out, &baselines), [machine]);
    }

    // One test for each machine the Lab mounts cases on, with the cheapest
    // registered case that goes on it.

    #[test]
    fn lab_export_keeps_canonical_sources_on_the_three_axis_mill() {
        exports_on("xyz", "coupon/stepped-block/flat0.5");
    }

    #[test]
    fn lab_export_keeps_canonical_sources_on_the_rotary_table() {
        exports_on("xyza-table", "coupon/helical-groove/ball4");
    }

    #[test]
    fn lab_export_keeps_canonical_sources_on_the_trunnion() {
        exports_on("xyzac-table-table", "coupon/barrel-plane/taper-barrel");
    }

    #[test]
    fn lab_export_keeps_canonical_sources_on_the_two_axis_head() {
        exports_on("xyzbc-head-head", "coupon/swarf-twisted-wall/flat1.5");
    }

    #[test]
    fn lab_export_keeps_canonical_sources_on_the_head_and_table() {
        exports_on("xyzbc-head-table", "coupon/pocket-box/flat6");
    }

    /// A case's export is read back and checked: a volume cut short is
    /// caught, not shipped to the Lab.
    #[test]
    fn a_damaged_case_export_fails_its_check() {
        let scratch = Scratch::new();
        let out = scratch.0.join("export");
        let cases = registered(&["coupon/stepped-block/flat0.5"]);
        let case = &cases[0];
        export(&out, &cases, Tier::Fast, &scratch.0.join("metrics")).unwrap();
        let dir = out.join("cases").join(&case.id);
        let volume = dir.join("volume.bin");
        let bytes = fs::read(&volume).unwrap();
        fs::write(&volume, &bytes[..bytes.len() - 4]).unwrap();
        let motion = motion(case, Level::L3).unwrap();
        let error = check::exported(case, &motion, &dir).unwrap_err();
        assert!(error.to_string().contains("volume"), "{error}");
    }

    /// A baseline whose zero limits may mean an unknown limit is refused by
    /// its version, not read as zero tolerances.
    #[test]
    fn a_baseline_from_another_report_version_is_refused_by_its_version() {
        let scratch = Scratch::new();
        let id = "coupon/stepped-block/flat0.5";
        let path = scratch.0.join(format!("{id}.json"));
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let old = serde_json::json!({
            "schema_version": 1,
            "case_id": id,
            "gates": [{"name": "gouge", "metric": "gouge_max_mm", "limit": 0.0}],
        });
        fs::write(&path, old.to_string()).unwrap();
        let error = read_baseline(&scratch.0, id, Tier::Fast).unwrap_err();
        assert!(
            error.to_string().contains("incompatible version"),
            "{error}"
        );
    }

    #[test]
    fn lab_export_repeats_byte_for_byte() {
        let scratch = Scratch::new();
        let a = scratch.0.join("first");
        let b = scratch.0.join("second");
        let baselines = scratch.0.join("metrics");
        let cases = registered(&SMALL);
        for out in [&a, &b] {
            export(out, &cases, Tier::Fast, &baselines).unwrap();
        }
        check_export(&cases, &a, &b, &baselines);
    }

    /// Check two exports of `registry` (or one, given twice): they agree byte
    /// for byte and list every case as passed, and each case's report reads
    /// back as a baseline. [export] has checked each case's files itself.
    /// Returns each case's machine profile.
    fn check_export(registry: &[Case], a: &Path, b: &Path, baselines: &Path) -> Vec<String> {
        let mut profiles = Vec::new();
        let index: Value = serde_json::from_slice(&identical_file(a, b, "index.json")).unwrap();
        assert_eq!(index["schema_version"], VERSION);
        assert_eq!(index["tier"], "fast");
        let listed = index["cases"].as_array().unwrap();
        assert_eq!(listed.len(), registry.len());
        for (case, entry) in registry.iter().zip(listed) {
            assert_eq!(entry["id"], case.id);
            assert_eq!(entry["passed"], true);
            let prefix = Path::new("cases").join(&case.id);
            let bundle: Value =
                serde_json::from_slice(&identical_file(a, b, prefix.join("case.json"))).unwrap();
            let report: Value =
                serde_json::from_slice(&identical_file(a, b, prefix.join("report.json"))).unwrap();
            identical_file(a, b, prefix.join("volume.bin"));
            profiles.push(bundle["machine"]["profile"].as_str().unwrap().to_owned());
            assert!(report.get("baseline").is_none());
            let report: CaseReport = serde_json::from_value(report["report"].clone()).unwrap();

            let relative = format!("reference/{}.fast.json", case.id);
            let path = baselines.join(relative);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, report.baseline_json().unwrap()).unwrap();
            let mapping = BTreeMap::from([(&case.id, "reference")]);
            write_json(&baselines.join("strategies.json"), &mapping).unwrap();
            assert_eq!(
                read_baseline(baselines, &case.id, Tier::Fast).unwrap(),
                Some(report)
            );
            assert!(
                read_baseline(baselines, &case.id, Tier::Full)
                    .unwrap()
                    .is_none()
            );
        }
        profiles
    }
}
