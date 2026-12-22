# Circuit Visualizer

A Rust desktop application for **read-only schematic inspection** with a common, provenance-preserving project model. Project and simulation edits live in a `.circuitviz.json` sidecar; the source schematic is never edited. Simulation mode can be used over a source sheet or as a standalone simulation project.

> **Prototype status:** simulation analyses execute through an isolated `sim-worker` and an installed ngspice binary; without that backend the UI reports failure and produces no simulated values. Imported two-terminal R/C/L/V/I parts use geometric terminal-to-net mapping, and diodes need explicit Shockley model parameters. Unsupported devices/sheets are listed as omissions; results are visibly marked partial when omissions exist. Current-limited supplies and external model-library loading remain unsupported rather than approximated.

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

The desktop app supports opening KiCad `.kicad_sch`, Altium `.SchDoc`, and `.circuitviz.json` simulation projects; it also offers a blank standalone simulation canvas. In Simulation mode, add R/C/L/diode/voltage/current-source elements and node-tie wires, choose imported source nets for terminals/supplies, edit values and diode models, and run operating-point, transient, DC-sweep, or AC analysis. Waveform analyses are plotted in the inspector; operating-point values are overlaid on mapped source parts. Configure virtual supplies including DC/AC amplitude, output resistance, polarity, delay, and ramp. Current limits that the backend cannot model exactly are rejected during preflight. To run, build `sim-worker` (`cargo build -p sim-worker`) and place it beside the desktop executable (or on `PATH`), and install ngspice on `PATH`.

## Import behavior and current limitations

- KiCad input is size/depth bounded; malformed syntax is returned as an error. Wires, buses, junctions, local/global/hierarchical labels, no-connect markers, text, component instances, embedded symbol outlines, pin stubs, and visible property locations are imported. Unsupported top-level records produce structured warnings. A regression test checks the `Hotfire-Board.kicad_sch` inventory. Styling/fills and hierarchy are incomplete, so this is not yet a pixel-identical KiCanvas rendering.
- Altium detection uses file signatures, not the extension. ASCII `|HEADER=` files can import basic placed-component records. Unknown record types are warnings. CFB/OLE binary `.SchDoc` files are detected separately and produce an explicit not-implemented warning.
- Connectivity joins wire endpoints, explicit junctions, same-sheet labels, and imported component pin connection points that lie on wire segments. Plain geometric crossings stay disconnected unless a junction, label, or terminal marks the crossing. Hierarchical cross-sheet mapping is not implemented yet.
- Simulation mode stores workbench data in the sidecar and leaves source files read-only. It includes a standalone canvas, source-terminal mapping for supported two-terminal devices, custom node selection, virtual supplies, ngspice worker timeout/cancel, OP/transient/DC/AC analysis, result plotting/overlays, and source-rating checks. Unsupported electrical parts and non-active sheets are shown as omissions; successful partial runs are labeled partial.
- Current-limited supplies, external SPICE library file loading, multi-sheet connectivity, transistor/subcircuit models, and advanced waveform sources remain unsupported. Such configurations are rejected or shown as omissions. Ideal-wire branch-current distribution remains indeterminate and is never presented as an exact per-wire current.

See [`docs/roadmap.md`](docs/roadmap.md) for planned capability boundaries and acceptance criteria.
