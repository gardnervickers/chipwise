"""Operation intent selects cutting-data profiles; correction remains independent."""
from dataclasses import asdict, dataclass

MODES = ("default", "roughing", "finishing", "hsm")
ENDMILLS = frozenset({"flat_endmill", "single_flute_endmill", "bullnose_endmill"})
INTENTS = {
    "adaptive2d": {"roughing": "standard", "hsm": "adaptive_roughing"},
    "adaptive": {"roughing": "standard", "hsm": "adaptive_roughing"},
    "contour2d": {"roughing": "standard", "finishing": "profile_finishing"},
}


def supported_modes(operation: str, cutter_family: str) -> tuple[str, ...]:
    choices = INTENTS.get(operation, {}) if cutter_family in ENDMILLS else {}
    return ("default", *choices)


def operation_mode_capabilities(operation: str, cutter_family: str) -> dict:
    """Pre-calculation metadata; native operation names only, no aliases inferred."""
    return {
        "supported_modes": list(supported_modes(operation, cutter_family)),
        "radial_chip_thinning_supported": operation in INTENTS and cutter_family in ENDMILLS,
        "radial_chip_thinning_choices": [None, False, True] if operation in INTENTS and cutter_family in ENDMILLS else [None],
    }


@dataclass(frozen=True)
class OperationModeResolution:
    requested: str
    profile: str
    supported_modes: tuple[str, ...]
    radial_chip_thinning: bool | None
    radial_policy: str
    scope: str = "steady_cut_only"
    objective: str = "maximize_mrr"
    engagement_basis: str = "declared_operation_bounds_not_measured_stock"
    finish_quality_validated: bool = False
    transient_engagement_validated: bool = False

    def as_dict(self) -> dict:
        return asdict(self)


def resolve_operation_mode(
    operation: str,
    cutter_family: str,
    default_profile: str,
    *,
    calculation_mode: str = "default",
    radial_chip_thinning: bool | None = None,
) -> OperationModeResolution:
    """Resolve intent without changing user bounds or the actual CAM strategy.

    None inherits the resolved profile's legacy radial correction policy.
    Explicit True assumes the caller supplies meaningful radial engagement;
    explicit False lets CAM own correction. This is not an engagement model.
    """
    if not isinstance(calculation_mode, str) or calculation_mode not in MODES:
        raise ValueError("calculation_mode must be default, roughing, finishing, or hsm")
    choices = supported_modes(operation, cutter_family)
    if calculation_mode not in choices:
        raise ValueError(f"{calculation_mode} mode is unsupported for {operation}/{cutter_family}; supported modes: {', '.join(choices)}")
    if radial_chip_thinning is not None and type(radial_chip_thinning) is not bool:
        raise ValueError("radial_chip_thinning must be a boolean or None")
    if radial_chip_thinning is not None and (operation not in INTENTS or cutter_family not in ENDMILLS):
        raise ValueError("Explicit radial chip thinning is supported only for adaptive2d/contour2d end mills")
    profile = default_profile if calculation_mode == "default" else INTENTS[operation][calculation_mode]
    policy = "profile_default" if radial_chip_thinning is None else ("engine" if radial_chip_thinning else "disabled_cam_or_user_owned")
    return OperationModeResolution(calculation_mode, profile, choices, radial_chip_thinning, policy)
