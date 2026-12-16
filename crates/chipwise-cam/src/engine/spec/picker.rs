//! How each toolpath choice is presented in the "Add a toolpath" picker:
//! the job stage it belongs to, what it is good for, a small picture of its
//! path, and whether it is still experimental. The workbench never names a
//! kind, so all of this travels with the kind in the manifest.

use super::{OpKind, adaptive};

/// Where a toolpath sits in a job, in the order a machinist runs them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    Clearing,
    FlatFinishing,
    SurfaceFinishing,
    HoleMaking,
    EdgeBreaking,
    RotaryAxis,
}

impl Stage {
    pub const ALL: [Stage; 6] = [
        Stage::Clearing,
        Stage::FlatFinishing,
        Stage::SurfaceFinishing,
        Stage::HoleMaking,
        Stage::EdgeBreaking,
        Stage::RotaryAxis,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Stage::Clearing => "clearing",
            Stage::FlatFinishing => "flat-finishing",
            Stage::SurfaceFinishing => "surface-finishing",
            Stage::HoleMaking => "hole-making",
            Stage::EdgeBreaking => "edge-breaking",
            Stage::RotaryAxis => "rotary-axis",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Stage::Clearing => "Clear stock",
            Stage::FlatFinishing => "Finish walls and floors",
            Stage::SurfaceFinishing => "Finish 3D surfaces",
            Stage::HoleMaking => "Holes",
            Stage::EdgeBreaking => "Edges",
            Stage::RotaryAxis => "Rotary",
        }
    }

    pub const fn note(self) -> &'static str {
        match self {
            Stage::Clearing => "roughing, run first",
            Stage::FlatFinishing => "flat and vertical faces",
            Stage::SurfaceFinishing => "curved and sloped faces",
            Stage::HoleMaking => "",
            Stage::EdgeBreaking => "",
            Stage::RotaryAxis => "4th axis",
        }
    }
}

/// Whether a toolpath can be trusted for posting yet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Maturity {
    Stable,
    /// Plans and simulates, but may change between builds.
    Experimental,
}

impl Maturity {
    pub const fn as_str(self) -> &'static str {
        match self {
            Maturity::Stable => "stable",
            Maturity::Experimental => "experimental",
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct PickerInfo {
    pub stage: Stage,
    /// The picker's name when it differs from the kind's label.
    pub name: Option<&'static str>,
    /// One line: what this toolpath is for.
    pub summary: &'static str,
    pub good_for: &'static str,
    pub avoid: Option<&'static str>,
    /// Names a small picture of the path; never a kind id.
    pub glyph: &'static str,
    pub maturity: Maturity,
    /// Words a search should also find it by.
    pub keywords: &'static str,
}

const fn info(
    stage: Stage,
    glyph: &'static str,
    summary: &'static str,
    good_for: &'static str,
    avoid: Option<&'static str>,
    keywords: &'static str,
) -> PickerInfo {
    PickerInfo {
        stage,
        name: None,
        summary,
        good_for,
        avoid,
        glyph,
        maturity: Maturity::Stable,
        keywords,
    }
}

/// Picker presentation for a client kind id, in picker order.
const TABLE: &[(&str, PickerInfo)] = &[
    (
        "facing",
        info(
            Stage::Clearing,
            "face-pass",
            "Flatten the stock top before anything else.",
            "Stock tops and big flat steps",
            None,
            "face top flatten skim",
        ),
    ),
    (
        adaptive::KIND,
        PickerInfo {
            name: Some(adaptive::LABEL),
            ..info(
                Stage::Clearing,
                "trochoid",
                "Clears stock at a steady tool load: pockets, bosses, open sides, or the whole stock of a mold or 3D part when nothing is picked.",
                "Pockets, bosses, open sides, molds and curved 3D parts",
                Some("Slots narrower than its minimum width: they are left and reported"),
                "rough roughing clear hsm trochoidal adaptive wavefront pocket boss mold 3d sculpted z-level",
            )
        },
    ),
    (
        adaptive::CONTINUOUS_KIND,
        PickerInfo {
            name: Some(adaptive::CONTINUOUS_LABEL),
            maturity: Maturity::Experimental,
            ..info(
                Stage::Clearing,
                "rolling-cuts",
                "Controls the bite through turns and re-entry.",
                "Curved channels, islands and interrupted cuts. Rolls into the next cut where space permits.",
                Some(
                    "Fast previews on large jobs. Short moves can take longer to plan and simulate.",
                ),
                "continuous roughing experimental clear pocket boss 3d engagement channel reentry",
            )
        },
    ),
    (
        "restRough",
        info(
            Stage::Clearing,
            "corner",
            "Corners and steps a bigger roughing tool could not reach.",
            "Material left by an earlier, larger roughing tool",
            None,
            "rest leftover corners remaining",
        ),
    ),
    (
        "flatFinish",
        info(
            Stage::FlatFinishing,
            "floor-pass",
            "Pocket floors and flat steps to size.",
            "Flat floors and step tops",
            None,
            "floor flat bottom finish",
        ),
    ),
    (
        "contour",
        info(
            Stage::FlatFinishing,
            "outline",
            "Finish vertical walls or follow the inside, outside or center of a contour.",
            "Profiles, pocket walls, islands, bores and cut-outs with tabs",
            None,
            "profile inside outside contour bore wall finish walls side pocket island cut out tabs",
        ),
    ),
    (
        "slot",
        info(
            Stage::FlatFinishing,
            "groove",
            "Open a full-width slot in shallow layers.",
            "Keyways and straight slots",
            None,
            "slot keyway groove",
        ),
    ),
    (
        "parallel",
        info(
            Stage::SurfaceFinishing,
            "raster",
            "Back-and-forth passes for shallow, gently curved areas.",
            "Shallow and gently curved surfaces",
            Some("Steep walls: the passes spread apart there"),
            "3d finish raster zigzag shallow",
        ),
    ),
    (
        "waterline",
        info(
            Stage::SurfaceFinishing,
            "level-rings",
            "Constant-height passes for steep walls and drafts.",
            "Steep walls and draft angles",
            Some("Flat or shallow areas: the levels spread apart there"),
            "3d finish z-level steep contour",
        ),
    ),
    (
        "steepShallow",
        info(
            Stage::SurfaceFinishing,
            "level-rings",
            "Levels on the steep walls, then rows on the shallow surfaces, in one toolpath.",
            "Surfaces that are partly steep and partly shallow",
            None,
            "3d finish steep shallow combined",
        ),
    ),
    (
        "scallop",
        info(
            Stage::SurfaceFinishing,
            "even-rings",
            "Rings at an even spacing over mixed slopes for one uniform finish.",
            "Mixed steep and shallow surfaces",
            None,
            "3d finish constant cusp",
        ),
    ),
    (
        "pencil",
        info(
            Stage::SurfaceFinishing,
            "crease",
            "Runs along inside fillets and creases.",
            "Inside fillets and valleys",
            None,
            "3d finish fillet corner crease",
        ),
    ),
    (
        "rest",
        info(
            Stage::SurfaceFinishing,
            "corner",
            "Cleans up what a bigger finishing tool left behind.",
            "Corners and fillets smaller than the previous finishing tool",
            None,
            "3d finish leftover remaining",
        ),
    ),
    (
        "swarf",
        info(
            Stage::SurfaceFinishing,
            "flank",
            "Cuts ruled, tapered walls with the side of the tool.",
            "Tapered and ruled walls",
            None,
            "flank side taper multi-axis 5 axis",
        ),
    ),
    (
        "spot",
        info(
            Stage::HoleMaking,
            "points",
            "A short centre mark so drills start true.",
            "Every drilled hole, before drilling",
            None,
            "spot centre center drill start",
        ),
    ),
    (
        "drill",
        info(
            Stage::HoleMaking,
            "pecks",
            "Drills picked holes, pecking when they are deep.",
            "Holes up to the drill size",
            None,
            "drill hole peck deep",
        ),
    ),
    (
        "drilling",
        PickerInfo {
            name: Some("Drill (canned cycle)"),
            ..info(
                Stage::HoleMaking,
                "pecks",
                "One canned drill cycle, with an optional pilot size.",
                "Holes that need a single fixed cycle",
                None,
                "drill hole canned cycle pilot",
            )
        },
    ),
    (
        "peck",
        info(
            Stage::HoleMaking,
            "pecks",
            "Drills in pecks to clear chips from deep holes.",
            "Holes deeper than about 3 diameters",
            None,
            "drill hole deep peck chip break",
        ),
    ),
    (
        "bore",
        info(
            Stage::HoleMaking,
            "helix",
            "Spirals an end mill down to open holes bigger than the tool.",
            "Holes and bores bigger than the tool",
            None,
            "hole bore helical spiral interpolate",
        ),
    ),
    (
        "counterbore",
        info(
            Stage::HoleMaking,
            "seat",
            "Flat-bottomed seats for screw heads.",
            "Screw head seats",
            None,
            "counterbore seat cap screw",
        ),
    ),
    (
        "reaming",
        info(
            Stage::HoleMaking,
            "pecks",
            "Takes a drilled hole to an exact size and finish.",
            "Dowel and precision holes",
            None,
            "ream precise dowel fit",
        ),
    ),
    (
        "tap",
        info(
            Stage::HoleMaking,
            "thread-pitch",
            "Cuts threads with a tap.",
            "Standard threaded holes",
            None,
            "tap thread screw",
        ),
    ),
    (
        "threadMill",
        info(
            Stage::HoleMaking,
            "thread-pitch",
            "Mills threads with a thread mill, any size from one tool.",
            "Large or odd-sized threads, hard metals",
            None,
            "thread mill screw",
        ),
    ),
    (
        "chamfer",
        info(
            Stage::EdgeBreaking,
            "bevel",
            "Breaks or chamfers picked edges.",
            "Sharp edges and lead-in chamfers",
            None,
            "chamfer deburr edge break bevel",
        ),
    ),
    (
        "trace",
        info(
            Stage::EdgeBreaking,
            "stroke",
            "Runs the tool tip along picked edges at a set depth.",
            "Engraved lines and marks",
            None,
            "trace engrave follow line mark",
        ),
    ),
    (
        "rotary_rough",
        info(
            Stage::RotaryAxis,
            "turn",
            "Roughs round bar and turned shapes on the A axis.",
            "Round stock turned on a 4th axis",
            None,
            "rotary 4th axis turn rough",
        ),
    ),
    (
        "rotary_finish",
        info(
            Stage::RotaryAxis,
            "turn",
            "Finishes turned shapes on the A axis.",
            "Shafts and turned surfaces",
            None,
            "rotary 4th axis turn finish",
        ),
    ),
    (
        "wrapped_pocket",
        info(
            Stage::RotaryAxis,
            "wrap",
            "Pockets wrapped around a cylinder.",
            "Flats, keyways and pockets on round parts",
            None,
            "rotary wrap cylinder pocket",
        ),
    ),
    (
        "wrapped_trace",
        info(
            Stage::RotaryAxis,
            "wrap",
            "Engraves lines wrapped around a cylinder.",
            "Text and marks on round parts",
            None,
            "rotary wrap engrave text",
        ),
    ),
];

pub fn picker_info(client_id: &str) -> Option<&'static PickerInfo> {
    if withdrawn(client_id) {
        return None;
    }
    TABLE
        .iter()
        .find(|(id, _)| *id == client_id)
        .map(|(_, info)| info)
}

/// Toolpaths withdrawn from ordinary machining while their strategies remain
/// available for research.
pub const fn withdrawn_kind(kind: OpKind) -> bool {
    matches!(
        kind,
        OpKind::RestRough
            | OpKind::SteepShallowFinish
            | OpKind::ScallopFinish
            | OpKind::RotaryRough
    )
}

pub const WITHDRAWN_REASON: &str = "This toolpath has been withdrawn from ordinary machining.";

/// Whether a native or workbench spelling names a withdrawn toolpath.
pub fn withdrawn(kind: &str) -> bool {
    super::spec_for_client(kind)
        .map(|strategy| strategy.native_kind)
        .or_else(|| kind.parse().ok())
        .is_some_and(withdrawn_kind)
}

/// Whether an authored method offers this exact kind as its new toolpath.
pub fn offers_kind(kind: &str) -> bool {
    super::commands::method_for_client(kind)
        .is_some_and(|(_, method)| method.available() && method.kind == Some(kind))
}

/// Pencil can follow a finishing toolpath to clean up a local corner.
pub fn follow_up(after: Option<&str>) -> Option<&'static str> {
    let after = after?;
    (!withdrawn(after)
        && picker_info(after).is_none_or(|info| info.stage != Stage::Clearing)
        && offers_kind("pencil"))
    .then_some("pencil")
}

/// Picker order: by stage, then by the order in the table above.
pub fn picker_order(client_id: &str) -> usize {
    TABLE
        .iter()
        .position(|(id, _)| *id == client_id)
        .unwrap_or(usize::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stock_left_follows_finishing_with_pencil_and_clearing_with_nothing() {
        assert_eq!(follow_up(None), None);
        assert_eq!(follow_up(Some("adaptive")), None);
        assert_eq!(follow_up(Some("slot")), Some("pencil"));
        assert_eq!(follow_up(Some("parallel")), Some("pencil"));
        assert!(picker_info("pencil").is_some());
    }

    #[test]
    fn withdrawn_kinds_keep_their_strategy_and_lose_their_authoring_choices() {
        for (client, native) in [
            ("restRough", OpKind::RestRough),
            ("steepShallow", OpKind::SteepShallowFinish),
            ("scallop", OpKind::ScallopFinish),
            ("rotary_rough", OpKind::RotaryRough),
        ] {
            let (_, method) = super::super::commands::method_for_client(client).unwrap();
            assert_eq!(method.strategy().unwrap().native_kind, native);
            assert!(!method.available());
            assert!(withdrawn(client));
            assert!(withdrawn(native.as_str()));
            assert!(picker_info(client).is_none());
            assert!(follow_up(Some(client)).is_none());
        }
        for client in [
            "adaptive",
            "rest",
            "rotary_finish",
            "parallel",
            "wrapped_pocket",
        ] {
            let (_, method) = super::super::commands::method_for_client(client).unwrap();
            assert!(method.available());
            assert!(!withdrawn(client));
            assert!(picker_info(client).is_some());
        }
    }

    #[test]
    fn table_is_grouped_by_stage_in_stage_order() {
        let stages: Vec<_> = TABLE.iter().map(|(_, info)| info.stage).collect();
        let mut last = 0;
        for stage in stages {
            let at = Stage::ALL.iter().position(|s| *s == stage).unwrap();
            assert!(at >= last, "{} out of stage order", stage.as_str());
            last = at;
        }
    }

    #[test]
    fn glyphs_never_name_a_kind() {
        for (_, info) in TABLE {
            assert!(
                super::super::specs().iter().all(|spec| spec
                    .client_kinds
                    .iter()
                    .all(|client| client.id != info.glyph)),
                "glyph {} is a kind id",
                info.glyph
            );
        }
    }

    #[test]
    fn stable_roughing_precedes_the_experimental_choice() {
        let info = picker_info(adaptive::KIND).unwrap();
        assert_eq!(info.name, Some(adaptive::LABEL));
        assert_eq!(info.maturity, Maturity::Stable);
        let experimental = picker_info(adaptive::CONTINUOUS_KIND).unwrap();
        assert_eq!(experimental.name, Some(adaptive::CONTINUOUS_LABEL));
        assert_eq!(experimental.maturity, Maturity::Experimental);
        assert_eq!(experimental.stage, info.stage);
        assert_eq!(
            picker_order(adaptive::CONTINUOUS_KIND),
            picker_order(adaptive::KIND) + 1
        );
    }
}
