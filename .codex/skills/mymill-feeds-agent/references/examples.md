# Examples

## JSON Request

Use a single JSON object when another tool or agent is already producing structured parameters:

```json
{
  "tool_id": "speed_tiger_1_4_3fl",
  "material": "aluminum",
  "strategy": "adaptive_roughing",
  "doc_mm": 2.0,
  "woc_mm": 1.0
}
```

Equivalent ranged request:

```json
{
  "tool_id": "speed_tiger_1_4_3fl",
  "material": "aluminum",
  "strategy": "standard",
  "doc_mm": {
    "min": 1.5,
    "max": 3.0
  },
  "woc_mm": {
    "min": 0.5,
    "max": 1.5
  }
}
```

Optional machine and constraint overrides:

```json
{
  "machine": "mymill",
  "tool_id": "speed_tiger_1_4_3fl",
  "material": "aluminum",
  "strategy": "adaptive_roughing",
  "doc_mm": 2.0,
  "woc_mm": 1.0,
  "max_deflection_mm": 0.015,
  "max_rpm": 4000,
  "seed": 0,
  "restarts": 48
}
```

## Response Fields Worth Reading

For most user-facing answers, these are the highest-signal values:

- `result.rpm`
- `result.feed_mm_min`
- `result.plunge_mm_min`
- `result.doc_mm`
- `result.woc_mm`
- `result.power_kw`
- `result.deflection_mm`
- `result.limiting_constraints`

When a solve fails, inspect:

- `error.message`
- `error.best_attempt`
- `error.best_attempt.limiting_constraints`
- `error.best_attempt.violations`
