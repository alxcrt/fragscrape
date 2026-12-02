/**
 * Pin a cut-out by hand (catalog/pinned.ts). Run inside the service's container, beside
 * the running service:
 *
 *   node dist/cli/pin.js second <id>...    the second source's own cut-out of each perfume
 *   node dist/cli/pin.js file <id> [origin] < cutout.png
 *   node dist/cli/pin.js unpin <id>...     back to the pipeline's cut-out
 *   node dist/cli/pin.js list
 *   node dist/cli/pin.js photo <id> first|second|auto
 *                                          which source's photo the pipeline cuts out
 *
 * Look at a picture before pinning it: nothing here judges whether it is whole. `photo`
 * is for a perfume whose two photos show different things (a travel spray, a box, another
 * edition) where the rules choose the wrong one: the pipeline renders the chosen photo
 * when the image is next asked for, and keeps the choice until `auto` hands it back.
 */
import database from '../database/database';
import * as catalog from '../catalog/catalog';
import * as second from '../catalog/second';
import { pinCutout, unpinCutout } from '../catalog/pinned';

const MAX_BYTES = 25 * 1024 * 1024;
const say = (line: string) => process.stdout.write(`${line}\n`);

async function fetchCutout(url: string): Promise<Buffer> {
  const res = await fetch(url, { signal: AbortSignal.timeout(30000) });
  if (!res.ok) throw new Error(`the picture answered ${res.status}`);
  if (new URL(res.url).host !== new URL(url).host) throw new Error('the picture is somewhere else now');
  if (!(res.headers.get('content-type') ?? '').startsWith('image/')) throw new Error('the answer is not a picture');
  const body = Buffer.from(await res.arrayBuffer());
  if (body.length === 0 || body.length > MAX_BYTES) throw new Error('the picture is empty or too large');
  return body;
}

async function stdin(): Promise<Buffer> {
  const chunks: Buffer[] = [];
  for await (const chunk of process.stdin) chunks.push(chunk as Buffer);
  return Buffer.concat(chunks);
}

const ids = (args: string[]): number[] => {
  const list = args.map(Number);
  if (list.length === 0 || list.some((id) => !Number.isInteger(id) || id <= 0)) throw new Error('Give one or more perfume ids');
  return list;
};

async function main(): Promise<number> {
  const [command, ...args] = process.argv.slice(2);
  await database.initialize();
  catalog.initCatalog();
  let failed = 0;
  if (command === 'second') {
    for (const id of ids(args)) {
      try {
        const sid = second.linked(id)?.sid;
        if (!sid) throw new Error('no page at the second source is linked');
        const pinned = await pinCutout(id, await fetchCutout(second.cutoutUrl(sid)), 'second-cutout', 'second');
        say(`${id}: pinned, ${pinned.width}x${pinned.height}, ${pinned.bytes.xl} bytes at the largest size`);
      } catch (err) {
        failed++;
        say(`${id}: not pinned, ${(err as Error).message}`);
      }
    }
  } else if (command === 'file') {
    const [id] = ids(args.slice(0, 1));
    const pinned = await pinCutout(id, await stdin(), args[1] ?? 'file');
    say(`${id}: pinned, ${pinned.width}x${pinned.height}, ${pinned.bytes.xl} bytes at the largest size`);
  } else if (command === 'unpin') {
    for (const id of ids(args)) say(`${id}: ${unpinCutout(id) ? 'unpinned; the pipeline renders it again when the image is next asked for' : 'was not pinned'}`);
  } else if (command === 'photo') {
    const [id] = ids(args.slice(0, 1));
    const which = args[1];
    if (which !== 'first' && which !== 'second' && which !== 'auto') throw new Error('Say first, second or auto');
    if (!second.choosePhotoByHand(id, which === 'auto' ? null : which === 'second')) throw new Error(`${id}: no page at the second source is linked, so there is no choice to make`);
    if (catalog.getImageMeta(id)?.pinned) say(`${id}: its cut-out is pinned, so the choice counts only once it is unpinned`);
    else catalog.enqueueImageJob(id, 0);
    say(`${id}: ${which === 'auto' ? 'the rules choose the photo again' : `cut out from the ${which} source's photo`}; rendered when the image is next asked for`);
  } else if (command === 'list') {
    for (const row of catalog.pinnedImages()) say(`${row.id}\t${row.pinned}\t${row.renderedAt}\t${row.brand} ${row.name}`);
  } else {
    say('Usage: pin.js second <id>... | file <id> [origin] < cutout.png | unpin <id>... | list | photo <id> first|second|auto');
    return 2;
  }
  return failed ? 1 : 0;
}

main().then((code) => { process.exitCode = code; }, (err) => {
  process.stderr.write(`${(err as Error).message}\n`);
  process.exitCode = 1;
});
