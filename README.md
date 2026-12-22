# Circuit Visualizer

A Rust desktop application for **read-only schematic inspection** with a common, provenance-preserving project model. Application settings live in a `.circuitviz.json` sidecar; the source schematic is not edited. A separate Simulation mode provides a starter workbench for simulation-only parts and supplies.

> **Prototype status:** this repository is the first executable foundation, not the completed v1 product plan. KiCad import currently covers a conservative subset of top-level schematic records. Altium ASCII import is minimal; binary OLE/CFB is detected and reported as unsupported. The simulation workbench uses an isolated `sim-worker` process and external ngspice; if either is unavailable, it deliberately displays no simulated results. Source-symbol-to-net/model mapping, full hierarchy, ERC coverage, and production installers remain future work.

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

The desktop app supports opening KiCad `.kicad_sch` and Altium `.SchDoc` files (including drag-and-drop), sheet selection, component inspection, pan/zoom, import diagnostics, and saving project/simulation settings to a sidecar. In Simulation mode, add R/C/L/diode/voltage/current-source elements and wires, edit their values and node names, configure virtual supplies, and request an operating point. To run, build `sim-worker` (`cargo build -p sim-worker`) and place it beside the desktop executable (or on `PATH`), and install ngspice on `PATH`. Build and launch on native OS runners for Linux, Windows, and macOS; native dependencies for your platform may be required by eframe.

## Import behavior and current limitations

- KiCad input is size/depth bounded; malformed syntax is returned as an error. Wires, buses, junctions, local/global/hierarchical labels, no-connect markers, text, component instances, embedded symbol outlines (polylines, rectangles, circles, arcs), pin stubs, and visible property locations are imported. Unsupported top-level records produce structured warnings. A regression test checks the `Hotfire-Board.kicad_sch` inventory (470 components, 605 wires, 27 buses, 205 junctions, 152 labels, 38 no-connect markers, and 10 text records). Symbol pin names/numbers, all KiCad styling/fills, and hierarchy are still incomplete, so this is not yet a pixel-identical KiCanvas rendering and imported components cannot currently produce a valid simulation netlist.
- Altium detection uses file signatures, not the extension. ASCII `|HEADER=` files can import basic placed-component records. Unknown record types are warnings. CFB/OLE binary `.SchDoc` files are detected separately and produce an explicit not-implemented warning.
- Connectivity joins wire endpoints, explicit junctions, and matching same-sheet labels. A plain geometric crossing does not connect. This prototype does not yet split a wire into branch edges or map component terminals to nets.
- Simulation mode stores its own workbench elements/wires in the sidecar and never edits the imported source schematic. Its initial DC operating-point workflow generates ngspice decks for R/C/L, Shockley-parameterized diodes, voltage/current sources, virtual supplies, and ideal/resistive node ties. Results are shown only when the external worker returns a successful ngspice run. This UI does not yet map imported source symbols/pins to electrical nodes, so it is currently a standalone simulation workbench overlaid on the viewer rather than an automatic simulation of the imported design.
- Unsupported supply current limits and nonzero startup delays/ramps fail preflight rather than being approximated. Analysis plotting, transient/DC sweep/AC, source component model mapping, timeout/cancel controls in the UI, and visual result overlays are still pending. Ideal wire loop-current distribution is not presented as determinate.

See [`docs/roadmap.md`](docs/roadmap.md) for planned capability boundaries and acceptance criteria.
