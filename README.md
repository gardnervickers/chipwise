# Chipwise

Chipwise is a native Rust CAM library for three-, four- and five-axis machines. A host supplies the part, setup, stock, tools and machining intent. Chipwise plans the motion, simulates removal, checks the posted program and reports what each operation achieved or omitted.

[Architecture](docs/kernel.md) · [Roadmap](docs/roadmap.md) · [Machining intent](docs/machining-intent.md) · [Workbench API](cam/API.md) · [Cutting data](docs-feeds-and-speeds.md) · [Validation](docs/integration.md)

## Run the STEP workbench

The project flake supplies the build tools. The bootstrap checks and patches the pinned geometry dependencies. The server embeds the browser UI.

```sh
nix develop -c python cam/scripts/fetch_camlib.py
nix develop -c cargo build --locked --release -p chipwise-cam-server --bin chipwise-cam
target/release/chipwise-cam serve --host 127.0.0.1 --port 8737 --workspace ./jobs
```

Open [the workbench](http://127.0.0.1:8737) and import a STEP file. Choose a machine or open **Shop → Machines** to save your own version of a supported machine profile. Set the stock size and placement. **Add setup** opens a draft for the model side, work offset, origin and workholding. Create the setup to pick geometry for the work coordinate system or configure a rotary mount.

Choose an operation, geometry and cutter. Select an item under **Still needed** to go to the missing setting. **Shop → Tools** manages tools and cutting presets. Copying a tool into a job preserves its geometry and cutting data through later library edits. Each tool selection copies its editable **Default** recipe. **Calculate…** previews alternatives on request. See [shop and job copies](cam/API.md#shop-and-job-copies) for how assignments work.

Select a toolpath to isolate it. **F** frames its cuts. **Display** controls model edges, travel moves, the tool and holder, and setup guides. **Inspect stock** samples a [local section or surface](docs/kernel.md#local-stock-inspection) at the playhead. Check the sampling resolution before interpreting small remnants.

The CLI can use a saved job. Planning and posting share the workbench's checks. The [local API](cam/API.md#diagnostic-event-log) describes event logs, including how to disable them.

```sh
target/release/chipwise-cam plan cam/samples/bracket.step --job bracket.chipwise.json --out bracket-plan.json
```

## Embed the kernel

The [library](crates/chipwise/src/lib.rs) runs in process. The [batch client](crates/chipwise/examples/coupon.rs) starts from a STEP face and produces a checked program without HTTP. The [indexed client](crates/chipwise/examples/slicer_client.rs) changes traversal and orientation independently, comparing edits against fresh plans on two machines.

```sh
nix develop -c cargo test --locked --profile quick -p chipwise --test coupon --test slicer_client
```

See the [postprocessor guide](crates/chipwise-post/README.md) for adding a dialect. Verification covers the modeled machine, tooling, setup and posted motion. The operator still needs to establish that the program and setup make the intended part.

## Use the feeds and speeds calculator

[chipwise-feeds](crates/chipwise-feeds) owns the calculation. The workbench uses it in process. The [Python adapters](mymill_feeds) use a matching native executable. The Nix applications include it.

```sh
nix run .#chipwise-agent -- list-profiles
nix develop -c cargo build --locked --release -p chipwise-feeds --bin chipwise-feeds-native
```

Point `FUSION_CAM_CONFIG_ROOT` at the external configuration checkout for local machine and tool data. Set `FUSION_CAM_FEEDS_NATIVE` to the matching executable when using a wheel. The adapter checks its source fingerprint.

## Evaluate a change

For Chipwise development from the Mac, [run builds and tests on the NixOS workstation](docs/integration.md#run-from-the-mac). The runner includes pending edits and keeps build output on the workstation.

Use [browser trials](cam/acceptance/trials/README.md#exploratory-trials) for discoverability, [saved jobs](docs/trials/channel-trials.md) for repeatability and [paired measurements](docs/benchmarks.md) for performance. [Research](docs/research/README.md) records experiments and comparison data. Run `nix develop -c scripts/check.sh` for the integrated suite.
