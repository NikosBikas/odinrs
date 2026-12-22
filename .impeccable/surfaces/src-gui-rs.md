---
version: 1
slug: "src-gui-rs"
primary_target: "src/gui.rs"
related_targets: []
---

Scope: the whole OdinRS desktop window. Mode: Operate.
Audience: Odin veterans and first-timers. Job: flash full firmware, or restore one partition, both equally quick.
Constraints: no pop-ups, one review step, consent asked where the risk is.

## Direction contract
- **THESIS:** Odin's PASS/FAIL box becomes the whole top of the window, so the state is readable across the room. Refuses the grey-utility default and the step-by-step wizard.
- **OWN-WORLD:** Odin's own colours grown up: connection blue, PASS green, FAIL red, each owning the full-width band; cool paper and deep navy grounds for light and dark. Atkinson Hyperlegible, because firmware names are full of 0/O and 1/l/I. Slot keys (BL AP CP CSC) as solid square-ish buttons.
- **STORY:** Is it connected? What am I writing? Is this right? Did it work? One answer on screen at a time.
- **FIRST VIEWPORT:** Status band across the top. Below, Log and Options on the left third, slots on the right two thirds with a Full firmware / One partition switch above them. Reset and Start bottom right.
- **FORM:** Pinned by the owner. seed: none (pinned) "We want to have the old look and feel with new design modern and user friendly so both old and new users can use that"
- **FINISH:** "unreviewed and undocumented is unfinished; this build ends with the finish review, the verdict, DESIGN.md, and every shipping raster carrying its provenance"

> **Superseded:** the owner found the full-width band and permanent side panel bulky and asked for minimal. DESIGN.md has the current direction.
