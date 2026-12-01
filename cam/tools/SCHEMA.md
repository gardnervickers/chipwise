# Chipwise tool library schema

A native library is a JSON object with `schema_version: 1`, `name`, `units: "mm"`, `tools`, and `holders`. The reader also accepts an omitted `holders` array. The [JSON Schema](tool.schema.json) describes the document and exposes the individual tool schema at `#/$defs/tool`. Use the Rust validator for constraints that depend on tool kind, multiple fields, or other records in the library.

```json
{
  "schema_version": 1,
  "name": "Metric mill tools",
  "units": "mm",
  "tools": [
    {
      "id": "em6",
      "number": 4,
      "name": "6 mm carbide end mill",
      "kind": "flat_endmill",
      "material": "carbide",
      "units": "mm",
      "geometry": {
        "diameter": 6,
        "flute_length": 20,
        "overall_length": 57,
        "shank_diameter": 6,
        "flutes": 3,
        "helix_angle": 35
      },
      "holder": "bt30-er20",
      "stickout": 22,
      "coolant_capabilities": ["flood", "air"],
      "source": {"format": "chipwise"}
    }
  ],
  "holders": [
    {
      "id": "bt30-er20",
      "name": "BT30 ER20 holder",
      "segments": [
        {"lower_diameter": 26, "upper_diameter": 32, "height": 18},
        {"lower_diameter": 32, "upper_diameter": 32, "height": 17}
      ],
      "gauge_length": 35,
      "spindle_taper": "BT30"
    }
  ]
}
```

## Tool and holder records

- `id` identifies a tool across imports and edits. `number` is the optional T number and must be unique within a library when supplied.
- `kind` uses Chipwise cutter families such as `flat_endmill` and `bullnose_endmill`. See the schema for the full list. `material` is an extensible string. Common values include `carbide`, `hss`, `cobalt`, `insert`, and `unknown`. Vendor, product ID, coating, notes, and coolant capabilities are optional.
- `geometry` stores lengths in millimeters and angles in degrees. `diameter` is the maximum cutting diameter. `flute_length` is axial cutting edge length, including the point on a drill. `overall_length` is the cutter by itself. `neck_length` starts behind the flutes. A neck profile needs both its diameter and length.
- `tip_angle` is the full included angle. `taper_angle` is the angle of one side to the tool axis. `tip_diameter` is the diameter at the programmed tip and can be zero for a point. `corner_radius` is the cutting edge radius. `pitch` is axial distance between adjacent threads. A single-form thread mill can give `min_pitch` and `max_pitch`. `thread_size` is a nominal designation such as `M6`.
- `stickout` is the mounted distance from holder face to cutter tip. `stickout_is_estimate` identifies a catalog proxy. A holder's `gauge_length` runs from holder face to spindle gauge line. A tool's optional `gauge_length` covers the mounted assembly from tip to spindle gauge line. An assembly length can also be computed from the holder gauge plus known stickout.
- A tool's `holder` can be an ID from the shared `holders` array or a complete inline holder. Segments run from the holder face toward the spindle, with lower diameter at the tipward end of each segment. Each segment describes a cylinder or a cone frustum. The envelope includes both sides of any diameter step at a shared axial coordinate.
- Omitted or null geometry dimensions represent unknown values. The Rust validator reports implausible supplied dimensions and missing required per-kind values such as a tap's pitch and size. Missing holder geometry and missing drill or spot drill point angles produce warnings. LinuxCNC tool tables carry no point angle, so imported angles stay unknown unless supplied by companion metadata. A supplied angle outside the supported range is an error.
- `max_rpm` is a hard speed limit when supplied. `cutting_data_overrides` is an opaque JSON value. Fusion presets retain their source units within this value.
- `source.format` is `fusion`, `linuxcnc`, or `chipwise`. The optional `file` and zero-based `index` identify the original file and array entry or physical line. `original_type` and `original_unit` record external format details when supplied.

## Barrel geometry

The `barrel_endmill` kind requires `flute_length` and a `geometry.barrel` object with `form`, `profile_radius`, and `contact_zone_length`. The optional `corner_radius` specifies the blend and defaults to zero. A tangent (oval) barrel uses `barrel.crown_height` and either `diameter` or `tip_diameter`. A taper (conical) barrel uses `tip_diameter` and `taper_angle` and derives `diameter`. A lens uses the flank `diameter` and has zero tip diameter. The validator checks that any redundant measurements agree with the derived profile.

The contact zone is centered on the main circle segment and measured along the arc in millimeters. The barrel profile defines the full cutting body, and the contact zone specifies the part of the arc available for controlled contact placement. The workbench's flat catalog uses `type` `barrel_mill` and the same `barrel` object beside `flute_length`.

See the cutter profile and tool-frame conventions. [Chipwise cutter geometry](../../crates/chipwise-cutter/README.md)

The [CLI and library contract](API.md) describes import rules, machine profiles, and how feature queries use this geometry.
