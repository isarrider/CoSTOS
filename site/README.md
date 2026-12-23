# The project site

<https://isarrider.github.io/CoSTOS/>: for people who want to look before
they check anything out.

| Page | What it is | Comes from |
|---|---|---|
| [`/`](https://isarrider.github.io/CoSTOS/) | what CoSTOS is, the demo command, links | `index.html`, `img/` here |
| [`/workbench/`](https://isarrider.github.io/CoSTOS/workbench/) | the HAT Workbench: circuits, costs, the board in 3D | [`hardware/workbench`](../hardware/workbench/README.md) |
| [`/ibom/`](https://isarrider.github.io/CoSTOS/ibom/) | the parts finder for the bench (1-Wire board) | `docs/ibom` |
| `/schematics/` | the schematics of both boards as PDF | `docs/hardware` |

## Publishing

`.github/workflows/site.yml` builds the site when one of these parts changes
on main, and publishes it. **Once, by hand:** in the repository under
Settings → Pages, set the source to "GitHub Actions", then run the workflow
"Site" (Actions → Site → Run workflow). Until then it only builds, and says
so in a notice.

## Building it here

Needs Python 3 and Node.js 22 or later.

```sh
python3 tools/site/build.py          # into site-out/
python3 -m http.server -d site-out   # then open localhost:8000
```

The build fails when:

- the Workbench generates anything other than the files in `hardware/hat`
  ([`tools/site/same_board.ts`](../tools/site/same_board.ts)): visitors
  would otherwise see another board than the one that is ordered;
- a link between the pages leads nowhere;
- a page would load a font, script or picture from another site.

## Changing the pages

- The start page is one HTML file without a framework; its colours are those
  of CoSTOS's web interface.
- `img/overview-*.jpg` are screenshots of the demo
  (`--sim --speed 300 --days 30`) at midday, without its clock;
  `img/hat-3d.jpg` is the 3D view of the Workbench, tab 10. Take new ones when
  either changes visibly.
- The note above the Workbench ("not built or tested yet") is in
  `tools/site/build.py`, not in the Workbench, so that a new version from
  Gemini keeps it. **Remove it, and the status box on the start page, when
  the first board has passed its bench tests**
  ([HAT-development](../docs/HAT-development.md)).
