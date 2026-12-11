# Face mill cutting data

Face mills now use the `face_mill` family. Fusion face mill classification takes precedence over insert corner radius, so an APKT insert radius no longer selects bullnose end mill defaults. Catalog T14 is in this family.

The calculator rejects missing face mill speed or chipload data instead of multiplying a generic end mill chipload ratio by cutter body diameter. Supply both ranges explicitly to `calculate(surface_speed=..., chipload=...)`, or provide tool-specific material overrides. Explicit values are not rescaled by strategy. Stored overrides retain the existing strategy scaling convention. This fixes default selection; the force and deflection model remains a generic estimate.

The panel owns source selection and passes explicit values before consulting generic defaults. At 50% aggressiveness, the supplied T14 request with a 2000 RPM, 0.0375 mm/tooth starting baseline returns approximately 2000 RPM, 225 mm/min, DOC 1 mm and WOC 25 mm. The baseline comes from existing CAM settings and is not manufacturer validation or proof of a physical cut.

Both human and agent CLIs accept explicit speed and chipload bounds. Recipe-library export has no explicit baseline input, so face recipes without material overrides report `MissingCuttingData`, with no generated preset; other tools continue processing.

The native [speed and facing tests](../../crates/chipwise-feeds/tests/solver_limits/automatic_speed.rs) check explicit inputs, material overrides independent of body diameter, and the historical T14 torque failure. The [Python adapter tests](../../tests/test_face_defaults.py) cover classification, catalog defaults, batch isolation, and both CLI entry points.
