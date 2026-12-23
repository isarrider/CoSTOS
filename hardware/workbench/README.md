# HAT Workbench

Gemini's interactive design page for the [CoSTOS HAT](../../docs/HAT.md):
every circuit block with its physics model and alternatives, the parts and
costs, a 3D view, the simulation results, and the generator of the KiCad
files in [`hardware/hat`](../hat/README.md).

**Just look at it: <https://isarrider.github.io/CoSTOS/workbench/>.** Nothing
to install; it runs entirely in the browser.

To change it, with Node.js 22 or later, in this folder:

```sh
npm ci
npm run dev      # http://localhost:3000
npm run lint     # the TypeScript check
```

No API key and no server are needed. The page is published with the
[project site](../../site/README.md).

## Good to know

- **Don't order from its download buttons.** The boards it exports have
  empty copper zones. The files for JLCPCB are in
  [`hardware/hat/onewire/order`](../hat/onewire/order), made and checked by
  KiCad in CI.
- **It must generate exactly the boards in `hardware/hat`.** CI compares
  them file by file (`tools/site/same_board.ts`), so page and board can't
  drift apart. A new upload from Gemini therefore replaces both at once.
- **Changed here against Gemini's copy** (keep it when a new upload
  replaces this folder): `package.json` without the unused packages
  (express, dotenv, Google's AI library) and without the version conflict
  that stopped `npm install`; `package-lock.json`; no Google font in
  `index.html`; this README; and the texts that claimed a KiCad check for
  the current board (tabs 08, 10 and 12), which was from 11 December.
