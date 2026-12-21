# Circuit Visualizer

A Rust desktop application for **read-only schematic inspection** with a common, provenance-preserving project model. Application settings live in a `.circuitviz.json` sidecar; the source schematic is not edited.

> **Prototype status:** this repository is the first executable foundation, not the completed v1 product plan. KiCad import currently covers a conservative subset of top-level schematic records. Altium ASCII import is minimal; binary OLE/CFB is detected and reported as unsupported. The simulation worker currently reports that ngspice is unavailable and deliberately generates no fabricated results. Symbol pin geometry, full hierarchy, ERC coverage, and production installers remain future work.

## Workspace

- `apps/desktop` — eframe/egui native read-only viewer and sidecar controls
- `apps/sim-worker` — newline-delimited JSON worker process boundary
- `crates/schematic-model` — serde project, sheet, geometry, and provenance types
- `crates/import-kicad`, `crates/import-altium` — independent source format import paths
- `crates/connectivity` — geometric wire-net construction (unmarked crossings stay separate)
- `crates/diagnostics` — structured import and conservative electrical diagnostics
- `crates/project-storage` — versioned sidecar serialization
- `crates/spice-netlist` — explicit, limited netlist generation
- `crates/simulation-protocol` — UI/worker IPC types
- `crates/schematic-renderer` — egui painter schematic canvas

## Build and run

Install a stable Rust toolchain, then run:

```sh
cargo run -p circuit-visualizer
```

Run the non-GUI and workspace tests with:

```sh
cargo test --workspace
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
```

The desktop app supports opening KiCad `.kicad_sch` and Altium `.SchDoc` files (including drag-and-drop), sheet selection, component inspection, pan/zoom, import diagnostics, and editing/saving virtual supply settings to a sidecar. Build and launch on native OS runners for Linux, Windows, and macOS; native dependencies for your platform may be required by eframe.

## Import behavior and current limitations

- KiCad input is size/depth bounded; malformed syntax is returned as an error. Wires, buses, junctions, local/global/hierarchical labels, no-connect markers, text, component instances, embedded symbol outlines (polylines, rectangles, circles, arcs), pin stubs, and visible property locations are imported. Unsupported top-level records produce structured warnings. A regression test checks the `Hotfire-Board.kicad_sch` inventory (470 components, 605 wires, 27 buses, 205 junctions, 152 labels, 38 no-connect markers, and 10 text records). Symbol pin names/numbers, all KiCad styling/fills, and hierarchy are still incomplete, so this is not yet a pixel-identical KiCanvas rendering and imported components cannot currently produce a valid simulation netlist.
- Altium detection uses file signatures, not the extension. ASCII `|HEADER=` files can import basic placed-component records. Unknown record types are warnings. CFB/OLE binary `.SchDoc` files are detected separately and produce an explicit not-implemented warning.
- Connectivity joins wire endpoints, explicit junctions, and matching same-sheet labels. A plain geometric crossing does not connect. This prototype does not yet split a wire into branch edges or map component terminals to nets.
- The worker protocol is defined, but ngspice is not bundled or loaded yet. A `Run` request returns `NGSPICE_UNAVAILABLE`; it does not claim simulation results.

See [`docs/roadmap.md`](docs/roadmap.md) for planned capability boundaries and acceptance criteria.
