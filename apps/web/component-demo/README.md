# Mode switch and layers popover: fixture demo

A standalone page for `src/ui/mode-nav.js` and `src/ui/layers-panel.js`. Every value on the page is a
hand-written fixture. Nothing is generated, checked or computed, and there is no 3D view.

Serve `apps/web` with any static HTTP server and open `/component-demo/`. The page needs no build
and no dependencies; it imports the two modules and links `../src/ui/workspace-views.css`.

## Reference used

The components follow the frozen UI snapshot (`snapshot-manifest.json`): `src/ui/panels.js`
`7f4f2f7c…d809a` and `src/styles.css` `7d458efb…96861`. I did not re-hash those files locally.

## API, as in the contract

```js
renderModeNav(vm) -> string
bindModeNav(host, onIntent) -> unbind        // { type: "mode", mode }

renderLayersPanel(vm) -> string
bindLayersPanel(host, onIntent) -> unbind    // { type: "layer", id, state }
                                             // { type: "opacity", id, value }   on input only
                                             // { type: "section", patch }       one key per intent
                                             // { type: "selectFixture", id }
                                             // { type: "toggleOpen" }
```

The modules import nothing and touch no globals. Both bind functions add one delegated listener per
event type to `host` (click, plus input for the layers popover). Bind each once; the returned
function removes those listeners.

### How the components read the view model

- **Availability:** only `available === true` counts as available. Anything else renders disabled.
- **Mode switch**
  - An unavailable mode uses `aria-disabled`, not `disabled`, so it stays focusable and its `reason`
    tooltip shows. The reason is also in screen-reader text.
  - Clicking the current mode emits nothing.
  - Badge tones outside the five listed render as `off`. Badge text is cut off with an ellipsis past
    16 characters, or 13 when the viewport is narrower than 1360 px; the full text stays in the
    tooltip.
- **Layer rows**
  - Each row shows a button for each state in `allowed`, plus the current state so it always reads
    as pressed. Clicking the pressed state emits nothing.
  - `status` is shown word for word: current, stale, illustrative, not_configured, unavailable.
    A row with `available: false` and no `status` reads "unavailable". `reason` is always shown.
  - `checked: true` adds an "in checks" tag. It means the layer takes part in checks, not that a
    check passed.
  - `selected` is drawn only on rows with `group: "fixtures"`, and only those rows have a select
    control (the name). Selecting an already-selected fixture emits nothing.
  - Rows with an unknown `group` go under "Other" rather than being dropped.
- **Opacity**
  - The slider appears only when `opacity` is a finite number.
  - Values are limited to 0.1–1. At 0 a layer would disappear without the "still checked" chip.
  - The slider is disabled while the layer is hidden.
- **Section plane**
  - Off/On, axis and Flip are buttons.
  - Axis, Flip and Offset are disabled until the plane is on.
  - Offset is limited to `[min, max]`, with a step of about 1/200 of the range. Missing or reversed
    `min`/`max` disable it.
  - The readout assumes millimetres.
- **"Still checked" chip**
  - Reads `Hidden in view · still checked: <labels>` whenever `hiddenButChecked` is non-empty. It
    shows whether the popover is open or closed.
  - Its tooltip, screen-reader text and the help line inside the popover say that hiding never
    removes a layer from checking, and that this is not a claim that any result is current.
  - The owner computes `hiddenButChecked`; the component does not work it out from the rows.

### Disabled controls stay inert

A control rendered disabled emits nothing, even from synthetic events. Even with its `disabled`
attribute removed, the bind function re-checks what was rendered:
- whether the row or mode is available (`data-cw-available`);
- the allowed states (`data-cw-allowed`);
- whether the layer is hidden (`data-cw-state`);
- whether the section plane is available and on (`data-cw-available`, `data-cw-enabled`);
- known enum values.

Ranges report finite numbers clamped to their limits. The demo's **Fire forged events** button
does exactly this and prints how many intents came out.

The bind functions trust the HTML that their render function produced. The owner should still check
each intent against `ws.view` before applying it.

### Attributes

- **Mode switch:** `data-cw-nav-mode`, `data-cw-available`.
- **Layer rows and controls:** `data-cw-layers` (toggle / close), `data-cw-layer-row`,
  `data-cw-layer-state`, `data-cw-layer-select`, `data-cw-layer-opacity`, `data-cw-available`,
  `data-cw-allowed`, `data-cw-state`.
- **Section plane:** `data-cw-section`, `data-cw-value`, `data-cw-section-root`, `data-cw-enabled`.
- **`data-fk` keys:** `cw-nav:<mode>`, `cw-layers:toggle`, `cw-layers:close`,
  `cw-layers:<id>:<shown|ghost|hidden|select|opacity>`, `cw-layers:section:<enabled|flip|offset>`,
  `cw-layers:section:axis:<x|y|z>`. Ids are HTML-escaped in the attribute, so `keep()` should match
  them with `CSS.escape`, as it already does.

None of the attributes `main.js` already handles appear. CSS classes are all `cw-nav-*` or
`cw-layers-*`. The state buttons also carry `.seg`, `.mini` and `on`, so they pick up the app's
look; the component CSS reproduces it when `styles.css` is absent.

## Integration notes for the owner

- **CSS:** link `src/ui/workspace-views.css` after `styles.css`.
- **Placement**
  - The mode switch is styled for the dark top bar.
  - The popover opens right-aligned under the Layers button, so place `#layers` at the right end of
    `.vp-toolbar` (after the spacer).
  - Give `#layers` `flex: 0 1 auto; min-width: 0`. A long chip then shrinks with an ellipsis instead
    of wrapping the toolbar.
- **Range drags:** `keep()` replaces `innerHTML`, and doing that mid-drag drops the pointer. Skip
  `keep(#layers)` while a range is being dragged and re-render on `pointerup`, as `demo.js` does.
  Keyboard changes to a range re-render normally and keep focus through `data-fk`.
- **Stacking:** the popover is `z-index: 20` inside `.vp-toolbar` (`z-index: 5`). `.vp-banner`
  (`z-index: 6`, `top: 48px`) will draw over it. Raise the toolbar while the popover is open, or hide
  the banner.
- **Height:** max height defaults to 430 px. That fits under a 1280×800 or 1440×900 viewport with
  the 236 px drawer. Override it with `--cw-layers-max-height`.
- **Behaviour left to the owner:** closing on Escape or an outside click, keyboard shortcuts, the
  viewport outline for the selected fixture, and the paths "done / upcoming / all" filter. That
  filter is not in the view model.

## Fixture view model used by the demo

Shortened. The full fixture is `fixture()` in `demo.js`.

```js
modeVM = { mode: "features", modes: [
  { id: "features",  label: "Features",  available: true, badge: { tone: "warning", text: "2" } },
  { id: "toolpaths", label: "Toolpaths", available: true, badge: { tone: "off", text: "not generated" } },
  { id: "simulate",  label: "Simulate",  available: true, badge: { tone: "off", text: "not run" } },
  // knob: { id: "simulate", label: "Simulate", available: false, reason: "needs a current or stale result" }
]}

layersVM = {
  open: true,
  layers: [
    { id: "part", label: "Target part", group: "part", state: "shown", allowed: ["shown","ghost","hidden"], opacity: 1, available: true },
    { id: "stock", label: "Original stock", group: "stock", state: "ghost", allowed: ["shown","ghost","hidden"], opacity: 0.35, available: true },
    { id: "remaining", label: "Remaining material", group: "stock", state: "hidden", allowed: [], available: false,
      status: "not_configured", reason: "needs in-process stock: no residual-stock backend yet" },
    { id: "removed", label: "Removed material", group: "stock", state: "hidden", allowed: [], available: false,
      status: "not_configured", reason: "needs in-process stock: no residual-stock backend yet" },
    { id: "fx-fixed-jaw", label: "Fixed jaw", group: "fixtures", state: "ghost", allowed: ["shown","ghost","hidden"],
      opacity: 0.4, available: true, checked: true, selected: true },
    { id: "fx-moving-jaw", label: "Moving jaw", group: "fixtures", state: "hidden", allowed: ["shown","ghost","hidden"],
      opacity: 0.4, available: true, checked: true },
    { id: "fx-parallel-front", label: "Parallel (front)", group: "fixtures", state: "shown", allowed: [...], available: true, checked: true },
    { id: "fx-<rear>&\"q\"", label: "Parallel (rear) <i>&</i>", group: "fixtures", ... },   // escaping check
    { id: "tool", label: "Tool", group: "paths", state: "shown", ..., status: "illustrative" },
    { id: "holder", label: "Holder", group: "paths", state: "hidden", allowed: [], available: false,
      status: "unavailable", reason: "holder geometry not provided" },
    { id: "path-cut" | "path-rapid" | "path-plunge", group: "paths", allowed: ["shown","hidden"], status: "illustrative", ... },
    { id: "path-link", label: "Link moves", group: "paths", state: "hidden", allowed: ["shown","hidden"], status: "stale", ... },
    { id: "regions" | "pins" | "edges", group: "overlays", allowed: ["shown","hidden"], ... },
  ],
  section: { available: true, enabled: false, axis: "z", offset: 12, min: -2, max: 30, flip: false },
  hiddenButChecked: ["Moving jaw"],
}
```

Intents change only the demo's view state. A mode switch changes `mode` and nothing else: the
selection and the camera placeholder stay put, and the page shows change counters to prove it.
