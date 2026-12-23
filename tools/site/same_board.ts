// Does the Workbench generate exactly the boards in hardware/hat?
//
//   cd hardware/workbench && npx tsx ../../tools/site/same_board.ts
//
// The page and the ordered board come from the same source, Gemini's
// generator, but reach this repository as two uploads. When only one of
// them is updated, visitors would see another board than the one that is
// ordered. Every generated text file is compared byte by byte; Gemini's PDF
// reports aren't (they hold the date they were made).
import { readFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';
import * as board from '../../hardware/workbench/src/hardware/08-FullHat/utils/kicadAndSpiceExports';
import * as project from '../../hardware/workbench/src/hardware/08-FullHat/utils/kicadProjectGenerator';

const hat = join(dirname(fileURLToPath(import.meta.url)), '../../hardware/hat');
let bad = 0;

for (const [edition, folder] of [
  ['onewire', 'onewire'],
  ['all_pt1000', 'all_pt1000'],
] as const) {
  const name = project.getProjectName(edition);
  const files: [string, string][] = [
    [`kicad/${name}.kicad_pcb`, board.generateKicadPcbStarter(edition)],
    [`kicad/${name}.net`, board.generateKicadNetlist(edition)],
    [`kicad/${name}.kicad_sch`, project.generateKicadRootSchematic(edition)],
    [`kicad/${name}.kicad_pro`, project.generateKicadProjectFile(edition)],
    ...project
      .getKicadSubsheets(edition)
      .map((s): [string, string] => [`kicad/${s.filename}`, project.generateKicadSubsheet(s.id, edition)]),
    [`jlcpcb/${name}_JLCPCB_BOM.csv`, board.generateJlcpcbBomCsv(edition)],
    [`jlcpcb/${name}_Full_Master_BOM.csv`, board.generateFullMasterBomCsv(edition)],
    [`spice/${name}_Full_Sim.cir`, board.generateNgspiceDeck(edition)],
    [`spice/${name}_Watchdog_RealTime.cir`, board.generateWatchdogRealTimeSpiceDeck(edition)],
  ];
  for (const [file, generated] of files) {
    const same = readFileSync(join(hat, folder, file), 'utf8') === generated;
    if (!same) bad++;
    console.log(`${same ? 'same ' : 'OTHER'} ${folder}/${file}`);
  }
}
if (bad > 0) {
  console.error(`${bad} file(s) differ: update hardware/workbench and hardware/hat together.`);
  process.exit(1);
}
