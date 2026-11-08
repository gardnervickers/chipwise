# Roughing strategy override v1

This extends the published R4 operation override boundary. Only `roughing` operations expose this choice. It changes no automatic heuristic, profile format, operation ID, native unit/source guard, fixture scope, worker protocol or saved-job version.

Override key: `strategy`. Supported strings:

| Value | Label | Effective native clearing |
| --- | --- | --- |
| `automatic` | Automatic | Existing economical raster, unchanged |
| `raster` | Raster | Genuine camlib Raster with economical routing |
| `offset` | Offset clearing | Genuine camlib Offset guides with the declared stepover and native coverage default |

Selecting Automatic in the UI deletes the `strategy` override using the existing reset path. Explicit serialized `automatic` is also accepted and has the same native result. Existing undo/redo and job import/export persist the string in each operation's existing override object; resetting one strategy must preserve every other override.

Camlib also implements adaptive roughing, but its required engagement/orbit/boundary input contract is not represented in this first control. It is not exposed or substituted with another path generator. Dispatch support does not prove that a selected strategy is feasible on every part: native geometric, stock, entry, tool and work constraints may refuse it.

## Capability and settings

Every typed native `process` result includes:

```
strategyCapabilities: {
  version: 1,
  operations: {
    roughing: {
      key: 'strategy',
      default: 'automatic',
      automaticEffective: 'raster',
      choices: [
        {value:'automatic', label:'Automatic'},
        {value:'raster', label:'Raster'},
        {value:'offset', label:'Offset clearing'}
      ]
    }
  }
}
```

The worker already forwards native result fields into `data`; no new worker action or asset is required. Other operation kinds have no capability entry or selector. An explicit strategy override on another operation kind refuses, including `automatic`.

Roughing rows in editor-facing `data.operationSettings[]` and successfully posted `data.programs[].settings[]` use the same keys:

- `strategy`: requested value, `automatic` when absent.
- `effective_strategy`: prepared native clearing (`raster` or `offset`), or null when preparation failed before a native operation existed.

`operationSettings` preserves an invalid authored strategy literally for correction. It is a request/preparation projection, not evidence that a program was emitted. Only successful `programs[].settings` records an actually posted program. When other native constraints refuse a prepared offset operation, its request/effective preparation may remain visible but there is no downloadable program.

Unsupported strings (including unwired `adaptive`), non-string values, incompatible operation kinds or invalid combined settings refuse the complete requested program through the existing `status:'refused'`, non-null `post_error`, `programs:[]` and `export.eligible:false`. There is no automatic fallback. Existing numeric/tool overrides, profile snapshots, operation identities and reference-retention behavior remain unchanged.

## Validation scope

Focused native and actual-WASM checks qualify Automatic/Raster equivalence, genuine Offset dispatch and different NC coordinates, preservation of numeric overrides, strict invalid-choice refusal, request/effective echoes and reset behavior. The final full native suite belongs to the independent reviewer. UI persistence/currentness and actual browser behavior are separately qualified by the Claude-authored UI and integration acceptance. No controller, Fusion or physical machining claim is made.
