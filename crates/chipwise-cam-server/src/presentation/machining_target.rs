//! Project one resolved objective into the workbench. The live proposal and
//! the retained snapshot use exactly the same projection. Virtual surface
//! patches can include a bounded, display-only mesh in part coordinates.
//! Never infer a target from settings or measure coverage from these values.

use chipwise::strategy::select::{Selection, Target as Scope};
use chipwise_cam::intent::{
    Bands, ChamferIntent, ContourDirection, FloorOpeningMode, HoleIntent, HoleKind, HoleStop,
    MachiningIntent, ProfileIntent, RestSource, RotaryBandIntent, RoughingIntent, SlotEnd,
    SurfaceFinish, SurfaceIntent, SurfacePatch, SwarfInput, TabPlane, Target, Traversal,
    WallIntent,
};
use chipwise_geom::PointIn;
use serde::Serialize;
use serde_json::{Value, json};

#[derive(Clone, PartialEq, Serialize)]
struct Fact {
    label: &'static str,
    value: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    unit: Option<&'static str>,
}

fn fact(label: &'static str, value: impl Into<Value>) -> Fact {
    Fact {
        label,
        value: value.into(),
        unit: None,
    }
}

fn measure(label: &'static str, value: f64, unit: &'static str) -> Fact {
    Fact {
        unit: Some(unit),
        ..fact(label, value)
    }
}

fn mm(label: &'static str, value: f64) -> Fact {
    measure(label, value, "mm")
}

// This is the planned radial offset before path interpolation. Neither
// the authored allowance nor the reserve measures remaining material.
fn mesh_offset(facts: &mut Vec<Fact>, target: f64, reserve: f64) {
    if reserve > 0. {
        facts.push(mm("Extra for mesh error", reserve));
        facts.push(mm("Planned radial offset", target + reserve));
    }
}

fn degrees(label: &'static str, radians: f64) -> Fact {
    measure(label, radians.to_degrees(), "°")
}

fn number(value: f64) -> String {
    let rounded = super::rounded(value, 10_000.);
    if rounded == 0. && value != 0. {
        value.to_string()
    } else {
        rounded.to_string()
    }
}

fn count(n: usize, noun: &str) -> String {
    format!("{n} {noun}{}", if n == 1 { "" } else { "s" })
}

#[derive(Serialize)]
struct Group {
    #[serde(skip_serializing_if = "Option::is_none")]
    label: Option<String>,
    facts: Vec<Fact>,
}

struct Readout {
    summary: String,
    groups: Vec<Group>,
}

impl Readout {
    fn new(summary: String, common: Vec<Fact>) -> Self {
        let mut view = Self {
            summary,
            groups: vec![],
        };
        view.push(None, common);
        view
    }

    fn push(&mut self, label: Option<String>, mut facts: Vec<Fact>) {
        // A non-finite quantity has no JSON number representation. Keep it
        // out of the inspector even if another provider supplies one.
        facts.retain(|row| !row.value.is_null());
        if !facts.is_empty() {
            self.groups.push(Group { label, facts });
        }
    }

    /// Preserve selection order. A common set of dimensions is shown once.
    /// When any site differs keep each site's identity, even when two of the
    /// displayed numbers happen to round to the same value.
    fn sites(
        mut self,
        sites: impl Iterator<Item = Vec<Fact>>,
        label: impl Fn(usize) -> String,
    ) -> Self {
        let mut sites = sites.enumerate();
        let Some((_, first)) = sites.next() else {
            return self;
        };
        let Some((index, different)) = sites.find(|(_, facts)| *facts != first) else {
            self.push(None, first);
            return self;
        };
        for i in 0..index {
            self.push(Some(label(i)), first.clone());
        }
        self.push(Some(label(index)), different);
        for (i, facts) in sites {
            self.push(Some(label(i)), facts);
        }
        self
    }
}

pub(crate) fn machining_target(intent: &MachiningIntent) -> Option<Value> {
    let view = match &intent.target {
        Target::Holes(group) => holes(group),
        Target::Roughing(goal) => roughing(goal),
        Target::Rest(goal) => {
            let mut facts = vec![
                mm("Floor limit Z", goal.floor_z),
                mm("Stock to leave", goal.settings.allowance_mm),
                mm("Excess threshold", goal.settings.tolerance_mm),
                measure("Minimum volume", goal.settings.min_volume_mm3, "mm³"),
                mm("Overlap", goal.settings.overlap_mm),
            ];
            let source = match goal.settings.source {
                RestSource::InProcess => "In-process stock",
                RestSource::Reference(tool) => {
                    facts.extend([
                        mm("Reference diameter", tool.diameter_mm),
                        mm("Corner radius", tool.corner_radius_mm),
                        mm("Previous stock to leave", tool.allowance_mm),
                    ]);
                    "Reference tool"
                }
            };
            let mut view = Readout::new(source.into(), facts);
            view.push(None, selection(&goal.selection));
            view
        }
        Target::Facing(goal) => {
            let mut facts = vec![mm("Stock top Z", goal.stock_top_z)];
            if let Some(z) = goal.nominal_floor_z {
                facts.push(mm("Face Z", z));
            }
            facts.extend([
                mm("Floor stock", goal.floor_allowance_mm),
                mm("Cut Z", goal.cut_z),
            ]);
            Readout::new(format!("Face to Z{} mm", number(goal.cut_z)), facts)
        }
        Target::Floor(goal) => {
            let mut facts = vec![
                mm("Starting skin", goal.incoming_skin_mm),
                mm("Floor stock", goal.floor_allowance_mm),
                mm("Wall stock", goal.wall_allowance_mm),
            ];
            if !goal.opening_floor_faces.is_empty() {
                facts.push(fact(
                    "Additional floor faces",
                    goal.opening_floor_faces.len(),
                ));
            }
            Readout::new(count(goal.planes.len(), "floor level"), facts).sites(
                goal.planes.iter().map(|plane| {
                    vec![
                        mm("Modeled floor Z", plane.nominal_floor_z),
                        mm("Cut Z", plane.cut_z),
                        match plane.opening_mode(goal.opening_mode) {
                            FloorOpeningMode::Overhang => {
                                fact("Cutter center", "May overhang rims")
                            }
                            FloorOpeningMode::Over { max_width_mm }
                            | FloorOpeningMode::OverAndInto { max_width_mm }
                                if max_width_mm > 0. =>
                            {
                                mm("Cross openings up to", max_width_mm)
                            }
                            _ => fact("Cutter center", "Keep out of openings"),
                        },
                    ]
                }),
                |i| format!("Level {}", i + 1),
            )
        }
        Target::Slots(goal) => {
            let mut facts = vec![
                mm("Target wall stock", goal.wall_allowance_mm),
                mm("Floor stock", goal.floor_allowance_mm),
            ];
            if let Some(z) = goal.requested_floor_z {
                facts.push(mm("Depth limit Z", z));
            }
            Readout::new(count(goal.slots.len(), "slot"), facts).sites(
                goal.slots.iter().map(|region| {
                    let slot = &region.slot;
                    let open = slot
                        .ends
                        .iter()
                        .filter(|end| matches!(end, SlotEnd::Open))
                        .count();
                    let mut facts = vec![
                        mm("Width", slot.width),
                        fact("Open ends", open),
                        mm("Rim Z", slot.top),
                        mm(
                            if region.through {
                                "Modeled exit Z"
                            } else {
                                "Modeled floor Z"
                            },
                            region.nominal_floor_z,
                        ),
                        mm("Cut Z", goal.cut_z(region)),
                    ];
                    mesh_offset(&mut facts, goal.wall_allowance_mm, region.mesh_reserve_mm);
                    facts
                }),
                |i| format!("Slot {}", i + 1),
            )
        }
        Target::Profile(goal) => goal.walls.as_ref().map_or_else(|| profile(goal), walls),
        Target::Chamfer(goal) => chamfer(goal),
        Target::Trace(goal) => Readout::new(count(goal.strokes.len(), "trace"), vec![]).sites(
            goal.strokes
                .iter()
                .map(|stroke| vec![mm("Start Z", stroke.start_z), mm("Cut Z", stroke.cut_z)]),
            |i| format!("Trace {}", i + 1),
        ),
        Target::Surface(goal) => surface(goal),
        Target::Swarf(goal) => {
            let source = match &goal.source {
                SwarfInput::Faces { .. } => "Ruled faces",
                SwarfInput::Guides { .. } | SwarfInput::PairedGuides { .. } => "Paired guides",
            };
            let mut facts = vec![
                mm("Radial offset", goal.radial_offset_mm),
                mm("Floor offset", goal.options.floor_offset_mm),
                mm("Fit tolerance", goal.options.near_ruled_tolerance_mm),
                measure("Maximum tilt", goal.options.max_tilt_deg, "°"),
            ];
            if let Some(step) = goal.options.axial_step_mm {
                facts.push(mm("Axial step", step));
            }
            facts.extend(selection(&goal.selection));
            Readout::new(source.into(), facts)
        }
        Target::RotaryRough(goal) => {
            let mut facts = vec![mm("Stock to leave", goal.allowance_mm)];
            facts.extend(rotary_band(&goal.band));
            Readout::new("Full turn".into(), facts)
        }
        Target::RotaryFinish(goal) => {
            let mut facts = vec![
                mm("Contact offset", goal.contact_offset_mm),
                mm("Ridge height", goal.ridge_mm),
            ];
            let span = if let Some(sector) = goal.contact_sector {
                facts.extend([
                    degrees("Contact start", sector.start_rad),
                    degrees("Signed sweep", sector.sweep_rad),
                    degrees(
                        "Contact end",
                        (sector.start_rad + sector.sweep_rad).rem_euclid(std::f64::consts::TAU),
                    ),
                ]);
                "Angular sector"
            } else if let Some([start, sweep]) = goal.sector_mm {
                facts.extend([
                    degrees("Sector start", start / goal.frame.radius_mm),
                    degrees("Sweep", sweep / goal.frame.radius_mm),
                ]);
                "Partial turn"
            } else {
                "Full turn"
            };
            facts.extend(rotary_band(&goal.band));
            Readout::new(span.into(), facts)
        }
        Target::WrappedPocket(goal) => {
            let datum = goal.frame.radius_mm;
            wrapped_radii(
                datum,
                goal.top_level_mm,
                goal.wall_allowance_mm,
                goal.floor_allowance_mm,
                goal.floors
                    .iter()
                    .map(|floor| (floor.floor_level_mm, floor.slot_ends.map(|ends| ends.level))),
            )
        }
        Target::WrappedTrace(goal) => Readout::new(
            count(goal.strokes.len(), "wrapped trace"),
            vec![mm("Wrap radius", goal.frame.radius_mm)],
        )
        .sites(
            goal.strokes.iter().map(|stroke| {
                vec![
                    mm("Reference radius", stroke.datum_radius_mm),
                    mm("Cut level", stroke.cut_level_mm),
                ]
            }),
            |i| format!("Trace {}", i + 1),
        ),
        _ => return None,
    };
    if view.groups.is_empty() {
        return None;
    }
    let mut target = json!({
        "operation": intent.operation,
        "setup": intent.setup,
        "kind": intent.kind.as_str(),
        "tool": intent.tool,
        "summary": view.summary,
        "groups": view.groups,
    });
    if let Target::Roughing(goal) = &intent.target
        && let Some(stop) = goal.exterior_stop()
    {
        target["exterior"] = json!({
            "requestedFloorZ":stop.requested_floor, "floorZ":stop.floor,
            "bottomAllowance":stop.bottom_allowance, "tipZ":stop.tip_z(),
            "viseLimited":stop.vise_limited(), "text":super::cut_outcome::exterior_text(stop),
        });
    }
    if let Target::Surface(goal) = &intent.target
        && !goal.patches.is_empty()
    {
        target["surfacePatchCount"] = json!(goal.patches.len());
        if let Some(mesh) = surface_patch_mesh(&goal.patches) {
            target["surfacePatchMesh"] = json!(mesh);
        }
    }
    Some(target)
}

#[derive(Serialize)]
struct SurfacePatchMesh {
    vertices: Vec<[f64; 3]>,
    triangles: Vec<[u32; 3]>,
}

fn surface_patch_mesh(patches: &[SurfacePatch]) -> Option<SurfacePatchMesh> {
    // Each preview is carried in both progress events and the job readout.
    // Keep the whole patch set or omit it, so a hole without overlay cannot
    // appear protected just because its triangles came late in the payload.
    const MAX_VERTICES: usize = 512;
    const MAX_TRIANGLES: usize = 1024;
    let mut mesh = SurfacePatchMesh {
        vertices: Vec::new(),
        triangles: Vec::new(),
    };
    for patch in patches {
        let vertex_count = patch.vertices.len();
        if vertex_count > MAX_VERTICES - mesh.vertices.len()
            || patch.triangles.len() > MAX_TRIANGLES - mesh.triangles.len()
            || patch.triangles.is_empty()
            || patch.vertices.iter().any(|vertex| !vertex.is_finite())
            || patch
                .triangles
                .iter()
                .flatten()
                .any(|&index| index as usize >= vertex_count)
        {
            return None;
        }
        let offset = mesh.vertices.len() as u32;
        mesh.vertices
            .extend(patch.vertices.iter().map(|vertex| vertex.to_array()));
        mesh.triangles.extend(
            patch
                .triangles
                .iter()
                .map(|tri| tri.map(|index| index + offset)),
        );
    }
    (!mesh.triangles.is_empty()).then_some(mesh)
}

// Heights and inspection use absolute radii. The wrap reference need not
// be the stock surface or any of the selected floors.
fn wrapped_radii(
    datum: f64,
    top: f64,
    wall_stock: f64,
    floor_stock: f64,
    floors: impl Iterator<Item = (f64, Option<f64>)>,
) -> Readout {
    let floors: Vec<_> = floors.collect();
    let summary = match &floors[..] {
        [(one, _)] if floor_stock > 0. => {
            format!("Cut to R{} mm", number(datum + (one + floor_stock)))
        }
        [(one, _)] => format!("Floor R{} mm", number(datum + one)),
        [(first, _), rest @ ..] if rest.iter().all(|(r, _)| r == first) => {
            format!(
                "{} · R{} mm",
                count(floors.len(), "floor"),
                number(datum + (first + floor_stock))
            )
        }
        _ => count(floors.len(), "floor"),
    };
    Readout::new(
        summary,
        vec![
            mm("Top radius", datum + top),
            mm("Wall stock", wall_stock),
            mm("Wrap reference radius", datum),
            mm("Floor stock", floor_stock),
        ],
    )
    .sites(
        floors.into_iter().map(|(level, ends)| {
            let mut facts = vec![mm("Floor radius", datum + level)];
            if floor_stock > 0. {
                facts.push(mm("Cut radius", datum + (level + floor_stock)));
            }
            if let Some(height) = ends {
                facts.push(mm("Cut depth at ends", top - (height + floor_stock)));
            }
            facts
        }),
        |i| format!("Floor {}", i + 1),
    )
}

fn holes(group: &HoleIntent) -> Readout {
    let external = group.cuts.thread_mill.is_some_and(|mill| mill.external);
    let method = match group.cuts.kind {
        HoleKind::SpotDrill => "Spot drill",
        HoleKind::Drilling => "Drill",
        HoleKind::Bore => "Helical bore",
        HoleKind::Counterbore => "Counterbore",
        HoleKind::Reaming => "Ream",
        HoleKind::Tapping => "Tap",
        HoleKind::ThreadMill if external => "External thread mill",
        HoleKind::ThreadMill => "Thread mill",
    };
    let mut common = vec![fact("Method", method)];
    if group.cuts.radial_stock_mm != 0. {
        common.push(mm("Wall stock", group.cuts.radial_stock_mm));
    }
    if group.cuts.axial_stock_mm != 0. {
        common.push(mm("Floor stock", group.cuts.axial_stock_mm));
    }
    let noun = if external {
        "boss"
    } else if group.cuts.kind == HoleKind::SpotDrill {
        "spot"
    } else {
        "hole"
    };
    let mut summary = count(group.sites().len(), noun);
    if let Some(first) = group.cuts.sites.first()
        && group
            .cuts
            .sites
            .iter()
            .all(|cut| cut.cut_diameter_mm == first.cut_diameter_mm)
    {
        summary.push_str(&format!(" · Ø{} mm", number(first.cut_diameter_mm)));
    }
    let sites = group.sites().map(|(reference, cut)| {
        let mut facts = vec![mm(
            if external {
                "Root diameter"
            } else {
                "Cut diameter"
            },
            cut.cut_diameter_mm,
        )];
        if external && let Some(thread) = cut.hole.thread {
            facts.push(mm("Major diameter", thread.major_diameter_mm));
        }
        if cut.hole.diameter_mm != cut.cut_diameter_mm {
            facts.push(mm("Feature diameter", cut.hole.diameter_mm));
        }
        if let Some(pilot) = cut.pilot_diameter_mm {
            facts.push(mm("Pilot diameter", pilot));
        }
        if let Some(pitch) = cut.pitch_mm {
            facts.push(mm("Pitch", pitch));
        }
        if cut.tap_lead_mm > 0. {
            facts.push(mm("Tap lead", cut.tap_lead_mm));
        }
        facts.push(mm(
            if external { "Boss top Z" } else { "Mouth Z" },
            reference.mouth_z,
        ));
        if let Some(z) = reference.modeled_floor_z {
            facts.push(mm(
                if cut.hole.through {
                    "Modeled exit Z"
                } else {
                    "Modeled floor Z"
                },
                z,
            ));
        }
        if reference.bottom_z != reference.modeled_floor_z
            && let Some(z) = reference.bottom_z
        {
            facts.push(mm("Selected bottom Z", z));
        }
        if let Some(z) = reference.stock_exit_z {
            facts.push(mm("Stock exit Z", z));
        }
        match reference.stop {
            HoleStop::Feature | HoleStop::SelectedFloor => {}
            HoleStop::Tip { level_z } => facts.push(mm("Requested tip Z", level_z)),
            HoleStop::TipAtBottom => facts.push(fact("Stop at bottom", "Tip")),
            HoleStop::BoreThrough { extra_mm } => facts.push(mm("Breakthrough", extra_mm)),
            HoleStop::FullDiameter { extra_mm } => facts.push(mm("Shoulder past exit", extra_mm)),
            HoleStop::Chamfer {
                diameter_mm,
                offset_mm,
            } => {
                facts.push(mm("Chamfer diameter", diameter_mm));
                facts.push(mm("Chamfer offset", offset_mm));
            }
        }
        if let Some(depth) = cut.full_diameter_depth_mm {
            facts.push(mm("Full diameter depth", depth));
        }
        facts.push(mm("Tip travel", cut.tip_travel_mm));
        facts.push(mm("Tip Z", reference.mouth_z - cut.tip_travel_mm));
        facts
    });
    Readout::new(summary, common).sites(sites, |i| {
        let point = group
            .frame
            .frame
            .inverse()
            .apply_point(PointIn::new(group.cuts.sites[i].hole.mouth))
            .into_inner();
        format!(
            "{} {} · X{} Y{}",
            if external { "Boss" } else { "Hole" },
            i + 1,
            number(point.x),
            number(point.y)
        )
    })
}

fn direction(sense: ContourDirection) -> &'static str {
    match sense {
        ContourDirection::Climb => "Climb",
        ContourDirection::Conventional => "Conventional",
        ContourDirection::BothWays { climb_first: true } => "Both ways, climb first",
        ContourDirection::BothWays { climb_first: false } => "Both ways, conventional first",
    }
}

fn profile(goal: &ProfileIntent) -> Readout {
    let mut facts = vec![
        mm("Floor Z", goal.nominal_floor_z),
        mm("Cut Z", goal.cut_z),
        mm("Wall stock", goal.wall_allowance_mm),
        mm("Floor stock", goal.floor_allowance_mm),
    ];
    if goal.breakthrough_mm > 0. {
        facts.extend([
            mm("Stock bottom Z", goal.stock_bottom_z),
            mm("Breakthrough", goal.breakthrough_mm),
        ]);
    }
    if let Some(tabs) = &goal.tabs {
        let plane = match tabs.plane {
            TabPlane::StockBottom => "Stock bottom",
            TabPlane::StockCenter => "Stock center",
        };
        let datum = tabs.plane.level(goal.stock_bottom_z, goal.stock_top_z);
        facts.extend([
            fact("Tab plane", plane),
            mm("Tab width", tabs.requested.width),
            mm("Tab height", tabs.requested.height),
            mm("Tab top Z", datum + tabs.rise_mm()),
        ]);
    }
    Readout::new(
        format!(
            "{} · {}",
            count(goal.guides.len(), "profile"),
            direction(goal.direction)
        ),
        facts,
    )
}

fn walls(group: &WallIntent) -> Readout {
    let mut common = vec![
        mm("Starting stock", group.incoming_radial_stock_mm),
        mm("Target wall stock", group.final_offset_mm),
        mm("Floor clearance", group.floor_clearance_mm),
        fact("Spring pass", if group.spring_pass { "Yes" } else { "No" }),
    ];
    if let Some(limit) = group.requested_floor_z {
        common.push(mm("Depth limit Z", limit));
    }
    let summary = format!(
        "{} · {}",
        count(group.bands.len(), "wall"),
        direction(group.direction)
    );
    Readout::new(summary, common).sites(
        group.bands.iter().map(|band| {
            let mut facts = vec![
                fact(
                    "Guide",
                    if band.boundary.contour.is_closed() {
                        "Closed"
                    } else {
                        "Open"
                    },
                ),
                mm("Top Z", band.top_z),
                mm("Modeled floor Z", band.nominal_floor_z),
            ];
            if band.selected_floor_z != band.nominal_floor_z {
                facts.push(mm("Selected floor Z", band.selected_floor_z));
            }
            facts.push(mm("Cut Z", band.cut_z));
            mesh_offset(&mut facts, group.final_offset_mm, band.mesh_reserve_mm);
            facts
        }),
        |i| format!("Wall {}", i + 1),
    )
}

fn roughing(goal: &RoughingIntent) -> Readout {
    let p = &goal.params;
    let mut facts = vec![
        mm("Overall floor limit Z", p.floor),
        mm("Wall stock", p.radial_allowance),
        mm("Bottom allowance", p.bottom_allowance),
    ];
    if p.floor_allowance() > p.bottom_allowance {
        facts.push(mm("Minimum over flats", p.floor_allowance()));
    }
    if goal.reserve_holes {
        // A stepped hole can contribute more than one protected cylinder.
        facts.push(fact("Reserved bore sections", goal.bores.len()));
    }
    if !goal.keep_outs.is_empty() {
        facts.push(fact("Keep-outs", goal.keep_outs.len()));
    }
    let scope = if goal.picks.is_some() {
        "Selected regions"
    } else if goal.centre_limit.is_some() || goal.region.is_some() {
        "Bounded area"
    } else if goal.rest {
        "Remaining stock"
    } else {
        "Setup model"
    };
    let summary = match (goal.reserve_holes, goal.bores.is_empty()) {
        (false, _) => scope.to_owned(),
        (true, true) => format!("{scope} · No holes to reserve"),
        (true, false) => format!("{scope} · Holes reserved"),
    };
    let mode = match goal.traversal {
        Traversal::LevelFirst => "Level first",
        Traversal::DepthFirst => "Depth first",
        Traversal::Compare => "Compare",
    };
    facts.push(fact("Traversal", mode));
    let mut view = Readout::new(summary, facts);
    if let Some(stop) = goal.exterior_stop() {
        let mut rows = vec![mm("Requested floor Z", stop.requested_floor)];
        if stop.vise_limited() {
            rows.push(mm("Vise limit Z", stop.floor));
            view.summary.push_str(" · Vise limits exterior");
        }
        rows.push(mm("Tip target Z", stop.tip_z()));
        view.push(Some("Exterior · operation frame".into()), rows);
    }
    if let Some(picked) = &goal.picks {
        view = view.sites(
            picked.floors().map(|floor| vec![mm("Tip stop Z", floor)]),
            |i| format!("Stop {}", i + 1),
        );
    }
    view
}

fn chamfer(goal: &ChamferIntent) -> Readout {
    let mut facts = vec![mm("Target radial stock", goal.radial_allowance_mm)];
    mesh_offset(&mut facts, goal.radial_allowance_mm, goal.mesh_reserve_mm);
    if let Some(offset) = goal.tip_offset_mm {
        facts.push(mm("Tip offset", offset));
    }
    Readout::new(count(goal.edges.len(), "edge"), facts).sites(
        goal.edges.iter().map(|edge| {
            let mut facts = vec![mm("Edge top Z", edge.top)];
            match &edge.modeled {
                Some(bevel) => facts.extend([
                    mm("Modeled width", bevel.width),
                    mm("Modeled depth", bevel.depth),
                ]),
                None => facts.push(mm("Chamfer width", goal.sharp_width_mm)),
            }
            facts
        }),
        |i| format!("Edge {}", i + 1),
    )
}

fn selection(scope: &Selection) -> Vec<Fact> {
    slope_selection(scope, None)
}

fn slope_selection(scope: &Selection, crossover: Option<f64>) -> Vec<Fact> {
    let mut facts = vec![fact(
        "Contact",
        match &scope.target {
            Scope::WholePart => "All faces".to_owned(),
            Scope::Faces(faces) => count(faces.len(), "face"),
        },
    )];
    if let Some((low, high)) = scope.slope {
        facts.push(degrees("Minimum slope", low));
        if let Some(width) = crossover {
            facts.push(degrees("Crossover starts at", high));
            facts.push(mm("Maximum crossover", width));
        } else {
            facts.push(degrees("Maximum slope", high));
        }
    }
    if let Some((low, high)) = scope.height {
        if low > f64::MIN {
            facts.push(mm("Contact bottom Z", low));
        }
        if high < f64::MAX {
            facts.push(mm("Contact top Z", high));
        }
    }
    if !scope.containment.is_empty() {
        facts.push(fact("Boundaries", scope.containment.len()));
    }
    if !scope.avoid.is_empty() {
        facts.push(fact("Avoid zones", scope.avoid.len()));
    }
    facts
}

fn surface(goal: &SurfaceIntent) -> Readout {
    let mut facts = vec![
        mm("Normal stock", goal.normal_offset_mm),
        mm(
            if goal.scallop_height_mm.is_some() {
                "Contact and link planning tolerance"
            } else {
                "Finish tolerance"
            },
            goal.finish_tolerance_mm,
        ),
    ];
    let summary = match &goal.finish {
        SurfaceFinish::Parallel {
            selection: scope,
            rows,
        } => {
            facts.push(degrees("Row angle", rows.angle_rad));
            facts.extend(slope_selection(scope, rows.crossover_mm));
            if let Some(target) = goal.scallop_height_mm {
                facts.push(mm("Scallop height", target));
                format!("{} mm maximum stepover", number(rows.stepover_mm))
            } else {
                format!("{} mm stepover", number(rows.stepover_mm))
            }
        }
        SurfaceFinish::Guided {
            selection: scope,
            rows,
        } => {
            facts.extend(selection(scope));
            facts.push(mm("Maximum stepover", rows.stepover_mm));
            if let Some(target) = goal.scallop_height_mm {
                facts.push(mm("Scallop height", target));
            }
            if rows.closed {
                "Between two closed rims".into()
            } else {
                "Between two open guides".into()
            }
        }
        SurfaceFinish::Waterline {
            selection: scope,
            levels,
        } => {
            facts.extend(selection(scope));
            if let Some(target) = goal.scallop_height_mm {
                facts.push(mm("Scallop height", target));
                facts.push(mm("Maximum flat-area stepover", levels.flat_stepover_mm));
                format!("{} mm maximum stepdown", number(levels.stepdown_mm))
            } else {
                format!("{} mm stepdown", number(levels.stepdown_mm))
            }
        }
        SurfaceFinish::Scallop {
            selection: scope,
            cusp_mm,
            ..
        } => {
            facts.push(mm("Target scallop", *cusp_mm));
            facts.extend(selection(scope));
            format!("{} mm scallop", number(*cusp_mm))
        }
        SurfaceFinish::SteepShallow {
            bands,
            steep,
            shallow,
        } => {
            let mut view = Readout::new(
                match bands.as_ref() {
                    Bands::Both { .. } => "Steep and shallow",
                    Bands::Steep(_) => "Steep only",
                    Bands::Shallow(_) => "Shallow only",
                }
                .into(),
                facts,
            );
            if let (Bands::Both { steep: scope, .. } | Bands::Steep(scope), Some(levels)) =
                (bands.as_ref(), steep)
            {
                let mut facts = selection(scope);
                facts.push(mm("Stepdown", levels.stepdown_mm));
                view.push(Some("Steep".into()), facts);
            }
            if let (Bands::Both { shallow: scope, .. } | Bands::Shallow(scope), Some(rows)) =
                (bands.as_ref(), shallow)
            {
                let mut facts = selection(scope);
                facts.push(mm("Stepover", rows.stepover_mm));
                facts.push(degrees("Row angle", rows.angle_rad));
                view.push(Some("Shallow".into()), facts);
            }
            return view;
        }
    };
    Readout::new(summary, facts)
}

fn rotary_band(band: &RotaryBandIntent) -> Vec<Fact> {
    let mut facts = vec![
        mm("Axial start", band.axial_mm[0]),
        mm("Axial end", band.axial_mm[1]),
        mm("Inner radius", band.radial_mm[0]),
        mm("Outer radius", band.radial_mm[1]),
    ];
    if band.axial_mm != band.requested_axial_mm {
        facts.push(mm("Requested start", band.requested_axial_mm[0]));
        facts.push(mm("Requested end", band.requested_axial_mm[1]));
    }
    if !band.across_axis.is_empty() {
        facts.push(fact("Across axis", band.across_axis.len()));
    }
    if !band.unreached.is_empty() {
        facts.push(fact("Outside reach", band.unreached.len()));
    }
    facts
}

#[cfg(test)]
mod tests {
    use super::*;
    use chipwise_geom::{FaceId, Point3};

    #[test]
    fn patch_preview_keeps_part_coordinates_and_rebases_triangle_indices() {
        let vertices = vec![
            Point3::new(2., 0., 1.),
            Point3::new(3., 0., 2.),
            Point3::new(2., 1., 1.),
        ];
        let patches = [
            SurfacePatch {
                faces: vec![FaceId(2)],
                vertices: vertices.clone(),
                triangles: vec![[2, 0, 1]],
                face_of: vec![FaceId(2)],
            },
            SurfacePatch {
                faces: vec![FaceId(3)],
                vertices: vertices
                    .iter()
                    .map(|vertex| *vertex + Point3::new(0., 0., 3.))
                    .collect(),
                triangles: vec![[0, 2, 1]],
                face_of: vec![FaceId(3)],
            },
        ];
        let mesh = surface_patch_mesh(&patches).unwrap();
        assert_eq!(mesh.vertices[0], [2., 0., 1.]);
        assert_eq!(mesh.vertices[3], [2., 0., 4.]);
        assert_eq!(mesh.triangles, [[2, 0, 1], [3, 5, 4]]);
    }

    #[test]
    fn patch_preview_omits_an_over_budget_set_in_full() {
        let patch = |vertices, triangles| SurfacePatch {
            faces: vec![FaceId(1)],
            vertices: vec![Point3::ZERO; vertices],
            triangles: vec![[0, 1, 2]; triangles],
            face_of: vec![FaceId(1); triangles],
        };
        assert!(surface_patch_mesh(&[patch(512, 1024)]).is_some());
        assert!(surface_patch_mesh(&[patch(256, 1), patch(257, 1)]).is_none());
        assert!(surface_patch_mesh(&[patch(3, 512), patch(3, 513)]).is_none());
        assert!(surface_patch_mesh(&[patch(2, 1)]).is_none());
    }

    #[test]
    fn extra_mesh_stock_stays_with_the_site_that_needs_it() {
        let site = |reserve| {
            let mut facts = vec![mm("Cut Z", -3.)];
            mesh_offset(&mut facts, 0.125, reserve);
            facts
        };
        let view = Readout::new(String::new(), vec![mm("Target wall stock", 0.125)])
            .sites([0., 0.03125].into_iter().map(site), |i| {
                format!("Wall {}", i + 1)
            });
        assert_eq!(view.groups[0].facts[0].value, 0.125);
        assert_eq!(view.groups[1].facts.len(), 1);
        let protected = &view.groups[2].facts;
        assert_eq!(protected[1].value, 0.03125);
        assert_eq!(protected[2].value, 0.15625);
        assert_eq!(protected[2].unit, Some("mm"));
    }

    #[test]
    fn wrapped_readout_distinguishes_each_cut_radius_from_the_wrap_datum() {
        let view = |floors: &[f64]| {
            wrapped_radii(21., 1., 0.15, 0., floors.iter().map(|&level| (level, None)))
        };
        let one = view(&[-4.]);
        assert_eq!(one.summary, "Floor R17 mm");
        assert_eq!(one.groups[0].facts[0].value, 22.);
        assert_eq!(one.groups[0].facts[2].value, 21.);
        assert_eq!(view(&[-4., -4.]).summary, "2 floors · R17 mm");
        let mixed = view(&[-4., -2.5]);
        assert_eq!(mixed.summary, "2 floors");
        assert_eq!(mixed.groups[1].facts[0].value, 17.);
        assert_eq!(mixed.groups[2].facts[0].value, 18.5);
        let stepped = wrapped_radii(21., 1., 0.15, 0.25, [(-4., Some(-3.))].into_iter());
        assert_eq!(stepped.summary, "Cut to R17.25 mm");
        assert_eq!(stepped.groups[0].facts[3].value, 0.25);
        assert_eq!(stepped.groups[1].facts[0].value, 17.);
        assert_eq!(stepped.groups[1].facts[1].value, 17.25);
        assert_eq!(stepped.groups[1].facts[2].value, 3.75);
    }

    #[test]
    fn one_different_site_keeps_every_identity_even_below_display_precision() {
        let project = |depths: &[f64]| {
            Readout::new(String::new(), vec![fact("Method", "Bore")])
                .sites(depths.iter().map(|&z| vec![mm("Cut Z", z)]), |i| {
                    format!("Site {}", i + 1)
                })
        };
        let same = project(&[-4.; 8]);
        assert_eq!(same.groups.len(), 2);
        assert!(same.groups[1].label.is_none());

        let depths = [-4., -4., -4.000_01, -4.];
        assert_eq!(number(depths[0]), number(depths[2]));
        let mixed = project(&depths);
        assert_eq!(mixed.groups.len(), depths.len() + 1);
        for (i, z) in depths.into_iter().enumerate() {
            let group = &mixed.groups[i + 1];
            assert_eq!(group.label, Some(format!("Site {}", i + 1)));
            assert_eq!(group.facts[0].value, json!(z));
        }
    }
}
