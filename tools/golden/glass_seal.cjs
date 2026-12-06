/**
 * Golden data for src/catalog/glass_seal.rs: what the TypeScript's sealGlass makes of
 * synthetic photos and masks (scenes.cjs). Whole masks are compared, by their SHA-256;
 * a few numbers beside it say where to look when one differs.
 *
 *   mise exec node@22 -- node tools/golden/glass_seal.cjs
 */
const fs = require('fs');
const path = require('path');
const crypto = require('crypto');

const ORACLE = require('../e2e/lib/common.cjs').oraclePath();
const { sealGlass } = require(`${ORACLE}/dist/catalog/glassSeal.js`);
const scenes = require('./scenes.cjs');

const cases = scenes.all().map((scene) => {
  const { rgba, matte } = scenes.draw(scene);
  const before = Buffer.from(matte);
  const sealed = sealGlass(matte, scene.width, scene.height, rgba);
  if (!matte.equals(before)) throw new Error(`${scene.name}: the mask handed in was changed`);
  let changed = 0, sum = 0;
  for (let p = 0; p < sealed.length; p++) { if (sealed[p] !== before[p]) changed++; sum += sealed[p]; }
  return {
    input: scenes.written(scene),
    output: { untouched: sealed === matte, changed, sum, sha256: crypto.createHash('sha256').update(sealed).digest('hex') },
  };
});

const dir = path.join(__dirname, '../../tests/golden/glass_seal');
fs.mkdirSync(dir, { recursive: true });
fs.writeFileSync(path.join(dir, 'seal_glass.json'), `${JSON.stringify(cases, null, 1)}\n`);
const repaired = cases.filter((c) => c.output.changed > 0).length;
console.log(`${cases.length} scenes, ${repaired} repaired, ${cases.filter((c) => c.output.untouched).length} handed back untouched`);
