# Roadmap and capability boundaries

This prototype is an initial scaffold for the read-only viewer described in the project plan. It is deliberately honest about unavailable features: no output should imply circuit correctness or simulation results without a validated backend.

## Incremental milestones

1. **Foundation (current):** Rust workspace; canonical model with source provenance; bounded KiCad S-expression parsing for core top-level records; Altium ASCII signature/record skeleton and separate CFB detection; initial renderer, sidecar, connectivity helpers, structured warnings, IPC types, and unit tests.
2. **Import fidelity:** Complete KiCad pin names/numbers and styling/fills, transforms, hierarchical sheet traversal, labels/ports, power pins, and no-connect semantics; Altium project discovery, ASCII sheet/symbol connectivity, then an independent CFB/OLE parser. Establish fixture-based connectivity comparisons before claiming format coverage.
3. **Connectivity and diagnostics:** terminal-to-net mapping; junction/crossing acceptance fixtures; hierarchy-aware labels; dangling pins, conflicting drivers, missing ground, floating nodes, and loop-current ambiguity diagnostics.
4. **Simulation (in progress):** a first sidecar-only workbench supports separate R/C/L/diode/V/I elements, explicit node names/wires, configurable virtual supplies, an ngspice deck generator, and a line-oriented worker that invokes an external `ngspice` executable in batch mode with timeout cleanup. This does not yet simulate imported source symbols or map results back to source objects. Remaining: validated model mapping/preflight, vetted and packaged ngspice builds per OS, worker cancellation/crash recovery, supply current-limit/ramp behavior, transient/DC sweep/AC, reference-result fixtures, and source-object result mapping. Never infer arbitrary current distribution in an ideal wire loop.
5. **Results and releases:** mapped result overlays and plots, source ratings/limits, model licensing/provenance, native packaging, signing/notarization, and clean-machine release tests.

## Acceptance principles

- Importers do not panic on malformed or excessively large/nested input.
- Unsupported source records remain visible as structured diagnostics.
- Stable source IDs and source files are retained on imported entities.
- The original source schematic is read-only; project options are stored only in a versioned sidecar.
- No enabled diagnostics is not equivalent to a verified design.
- Ideal-wire branch current is marked indeterminate for a loop unless physical resistance is modeled.
- A simulation is never presented as complete unless a real backend ran successfully and results map back to source objects.
