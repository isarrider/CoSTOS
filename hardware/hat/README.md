# The HAT boards

Gemini's KiCad projects (KiCad 9 files), as checked on 23 December 2026
([HAT-development 4.2](../../docs/HAT-development.md#42-review-of-geminis-discrete-front-end-branch-costos_hats-d28-d29)).

| Folder | Board | State |
|---|---|---|
| [`onewire`](onewire) | `CoSTOS_HAT_RevB`: one Pt1000 and two 1-Wire buses | 🟡 ready to order, not yet built or tested |
| [`all_pt1000`](all_pt1000) | `CoSTOS_HAT_AllPt1000`: eight Pt1000 | 🟡 passes the same check; not ordered (D31) |

| In each folder | What |
|---|---|
| **`order/`** | **What JLCPCB gets**: `…-gerbers.zip`, `…-bom.csv`, `…-cpl.csv`, and the design rule report. [How to order](../../docs/HAT-1wire.md#ordering-at-jlcpcb-step-by-step) |
| `kicad/` | Board, schematics, netlist |
| `jlcpcb/` | Gemini's parts lists. The one to order with is in `order/` |
| `spice/` | The simulations (ngspice) |
| `docs/` | Gemini's reports, one per block |

**Don't edit the files in `order/`.** They are made from the board and its
parts list by `python3 tools/fab/fab.py --keep` (KiCad 7 or later), only
when every check passes. `made-from.sha256` in there records which board
they belong to; if the board changes and the order files don't, the HAT
check on GitHub turns red.
