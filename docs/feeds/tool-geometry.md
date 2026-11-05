# Tool geometry input contract

ToolProfile retains optional `corner_radius_mm`, `tip_diameter_mm` and `included_angle_deg`. Missing values remain null; a zero radius or sharp tip is distinct from unknown geometry. Included angle is the full angle in degrees. It is accepted only from that explicitly named input; TA, SIG and numbers in descriptions are not interpreted as included angle. These fields do not enable new cutting models.

The importer retains RE/corner radius and tip-diameter with declared record units. Canonical fields ending in `_mm` are already millimeters, even inside an inch record. Angles are degrees and are never length-scaled. Declared optional dimensions must be finite and nonnegative, radius cannot exceed half cutter diameter, tip cannot exceed cutter diameter, and an included angle must lie strictly between 0 and 180 degrees.

## Sources and assumptions

`geometry_sources` maps each available canonical field to an object with `source`, `basis`, and `unit`. The source identifies the original record field or profile key; unit identifies the source units before normalization.

- `explicit`: supplied field, not necessarily a physical measurement.
- `profile`: value from the machine tool catalog or profile.
- `legacy_proxy`: LB/body length used as the existing stickout approximation.
- `estimated`: fallback stickout derived from cutter diameter and flute length.
- `default`: an assumed value, such as the tool family's default helix angle (see [tool types](tool-types.md)).

The numerical stickout fallback remains compatible, but it is now visible as an assumption. An adapter with verified below-holder reach should provide `stickout_mm` explicitly. Body length, flute length, overall length and assembly gauge length must not silently become a claim of measured stickout. Missing source metadata on directly constructed ToolProfiles is unknown, not measured.

Core JSON output and YAML/repository save/load preserve geometry and sources. The terminal editor preserves fields absent from its form; editing an existing geometry value updates that value's source. No live catalog was changed by this implementation.

## Operation engagement mapping

Existing DOC/WOC ranges still express the allowed calculation envelope; a fixed range alone does not establish actual engagement. Adapters must distinguish nominal operation limits, explicit user assumptions and engagement derived from stock/path analysis. Keep maximum stepdown and stepover separate from the achieved values returned by calculation. Only claim actual engagement when the stock/contact calculation supports it.

Next adapter work is to supply verified tool assembly reach and angle semantics and expose relevant assumptions. Stock-dependent engagement, V-bit effective diameter, bullnose contact and ballnose orientation remain separate model work.
