//! How each toolpath choice is presented in the "Add a toolpath" picker:
//! the job stage it belongs to, what it is good for, a small picture of its
//! path, and whether it is still experimental. The workbench never names a
//! kind, so all of this travels with the kind in the manifest.

use super::adaptive;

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
    /// Plans and simulates, but posting is blocked and it may change.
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

const EXPERIMENTAL_ADAPTIVE: PickerInfo = PickerInfo {
    name: Some("Wavefront Adaptive"),
    maturity: Maturity::Experimental,
    ..info(
        Stage::Clearing,
        "trochoid",
        "Same jobs as Adaptive pocket. Each pass follows the advancing edge of the cleared area at a steady tool load.",
        "Pockets, bosses and open sides",
        Some("Anything you need to post today: posting is blocked until it is proven"),
        "rough roughing clear hsm trochoidal pocket boss",
    )
};

const CLASSIC_ADAPTIVE: PickerInfo = PickerInfo {
    name: Some("Classic Adaptive"),
    maturity: Maturity::Experimental,
    ..info(
        Stage::Clearing,
        "trochoid",
        "Same jobs as Adaptive pocket, planned by a port of FreeCAD's adaptive.",
        "Comparing against Wavefront Adaptive on the same part",
        Some("Anything you need to post today: posting is blocked until it is proven"),
        "rough roughing clear hsm trochoidal pocket boss classic freecad",
    )
};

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
        "adaptive",
        info(
            Stage::Clearing,
            "trochoid",
            "Pockets, bosses and open sides. Steady tool load at full flute depth.",
            "Pockets, bosses, open sides, hard metals",
            Some("Slots narrower than about 1.5 tool widths: they are left and reported"),
            "rough roughing clear hsm trochoidal pocket boss",
        ),
    ),
    (adaptive::EXPERIMENTAL, EXPERIMENTAL_ADAPTIVE),
    (adaptive::CLASSIC, CLASSIC_ADAPTIVE),
    (
        "rough3d",
        info(
            Stage::Clearing,
            "terraces",
            "Molds and curved parts. Steps down through sculpted shapes.",
            "Molds, dies and curved 3D parts",
            Some("Plain prismatic pockets: Adaptive pocket leaves a cleaner skin"),
            "rough roughing clear mold 3d sculpted z-level",
        ),
    ),
    (
        "pocket",
        info(
            Stage::Clearing,
            "offset-rings",
            "Simple flat-floored pockets. Quick to plan, heavier in the corners.",
            "Shallow pockets in soft material",
            Some("Deep pockets or hard metals: tool load spikes in corners"),
            "rough clear offset zigzag",
        ),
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
        "wallFinish",
        info(
            Stage::FlatFinishing,
            "wall-pass",
            "Vertical walls to size with one or a few light side cuts.",
            "Pocket walls and outside walls",
            None,
            "wall side finish contour",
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
            "The outer shape, cut to size or right through.",
            "Outside profiles, cut-outs with tabs",
            None,
            "profile outside contour cut out tabs",
        ),
    ),
    (
        "slot",
        info(
            Stage::FlatFinishing,
            "groove",
            "Straight slots cut to width, widened in passes when the tool is narrower.",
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
    TABLE
        .iter()
        .find(|(id, _)| *id == client_id)
        .map(|(_, info)| info)
}

/// The toolpath that cleans up one place another left material: rest
/// roughing after a toolpath that clears stock (or when none is known),
/// pencil after any other, since a finishing toolpath leaves only what its
/// cutter could not reach into.
pub fn follow_up(after: Option<&str>) -> &'static str {
    let clearing =
        after.is_none_or(|id| picker_info(id).is_some_and(|info| info.stage == Stage::Clearing));
    if clearing { "restRough" } else { "pencil" }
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
    fn stock_left_follows_clearing_with_rest_roughing_and_finishing_with_pencil() {
        assert_eq!(follow_up(None), "restRough");
        assert_eq!(follow_up(Some("adaptive")), "restRough");
        assert_eq!(follow_up(Some("restRough")), "restRough");
        assert_eq!(follow_up(Some("slot")), "pencil");
        assert_eq!(follow_up(Some("parallel")), "pencil");
        for kind in [follow_up(None), follow_up(Some("slot"))] {
            assert!(picker_info(kind).is_some(), "{kind}");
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
    fn the_experimental_adaptives_are_marked_experimental() {
        for kind in [adaptive::EXPERIMENTAL, adaptive::CLASSIC] {
            let info = picker_info(kind).unwrap();
            assert_eq!(info.maturity, Maturity::Experimental);
        }
    }
}
