/**
 * Golden data for the image half of the service (src/catalog/service/{image_state, photos,
 * render, images, upkeep}.rs), from the TypeScript's service.ts:
 *
 *   files/              the pictures the Jest tests of tests/catalog/service.test.ts draw
 *                       with sharp, written by the same calls, so the Rust tests are given
 *                       what the Jest tests are given; and what the scenarios serve
 *   render_epoch.json   the render time of a stored cut-out, as the TypeScript reads it
 *   scenarios.json      what the service does with photos that download or do not, links to
 *                       the second source in every state, and a queue of cut-outs: the same
 *                       steps are run against the TypeScript here and against Rust in the
 *                       tests, and the answers, the photos asked for, what the model was
 *                       asked, the warnings and what the database holds are compared
 *   xl/                 the largest size as the TypeScript builds it from a stored mask (the
 *                       scenarios with `keep`), for how close the Rust one's pixels are
 *
 *   mise exec node@22 -- node tools/golden/service_images.cjs
 *
 * A scenario is { name, photos, steps, output }. `photos` says what the photo hosts answer:
 * the file of files/ at each address, a refusal at every other. Its steps are told in `run`
 * below; `output` is what each step answered. The TypeScript keeps what it is doing in the
 * module (the queue's flags and rests, the photos it holds), so every scenario is run in a
 * process of its own (`--run`, the scenario on stdin), as every Rust test has a thread of
 * its own.
 *
 * Reaches nothing but the oracle's dist/ and node_modules/: the database is in memory, the
 * photo hosts are a stand-in for `fetch`, the model a stand-in for the image worker (the
 * product is a block in the middle of every photo, and the glass repair changes nothing).
 */
const fs = require('fs');
const path = require('path');
const { spawnSync } = require('child_process');
const corpus = require('./text-corpus.cjs');
const { sharp } = require('./photos.cjs');

Object.assign(process.env, { NODE_ENV: 'test', LOG_LEVEL: 'error' });

const dir = path.join(__dirname, '../../tests/golden/service_images');

// ---------- the pictures of the Jest tests ----------

/** `photos that do not download`: a white square. */
const white = () => sharp({ create: { width: 64, height: 64, channels: 3, background: '#ffffff' } }).jpeg().toBuffer();

/** `which photo is cut out`: a bottle alone on white, `size` px square. */
const lone = (size) => sharp(Buffer.from(`<svg xmlns="http://www.w3.org/2000/svg" width="${size}" height="${size}"><rect width="100%" height="100%" fill="#ffffff"/>
    <rect x="${0.42 * size}" y="${0.1 * size}" width="${0.16 * size}" height="${0.15 * size}" fill="#222"/>
    <rect x="${0.3 * size}" y="${0.25 * size}" width="${0.4 * size}" height="${0.65 * size}" fill="#d8c27a"/></svg>`)).jpeg().toBuffer();
/** The same bottle, smaller, in front of its box. */
const boxed = (size) => sharp(Buffer.from(`<svg xmlns="http://www.w3.org/2000/svg" width="${size}" height="${size}"><rect width="100%" height="100%" fill="#ffffff"/>
    <rect x="${0.3 * size}" y="${0.05 * size}" width="${0.55 * size}" height="${0.85 * size}" fill="#f4f4f4" stroke="#888" stroke-width="${0.01 * size}"/>
    <rect x="${0.26 * size}" y="${0.4 * size}" width="${0.08 * size}" height="${0.08 * size}" fill="#222"/>
    <rect x="${0.2 * size}" y="${0.48 * size}" width="${0.2 * size}" height="${0.42 * size}" fill="#d8c27a"/></svg>`)).jpeg().toBuffer();
/** A drawing of the second source's "image coming soon" graphic. */
const comingSoon = () => sharp(Buffer.from(`<svg xmlns="http://www.w3.org/2000/svg" width="1024" height="1536"><rect width="100%" height="100%" fill="#eeeeee"/>
    <rect x="409" y="183" width="207" height="170" rx="10" fill="#b3b3b3"/><rect x="374" y="367" width="277" height="84" rx="8" fill="#b3b3b3"/>
    <path d="M384 474 L640 474 L830 570 Q843 580 843 600 L834 1290 Q830 1340 770 1340 L254 1340 Q194 1340 190 1290 L181 600 Q181 580 194 570 Z" fill="#b3b3b3"/>
    <circle cx="512" cy="806" r="166" fill="#ffffff"/></svg>`)).png().toBuffer();

const SIZE = 240;
/** `cut-outs made before the glass repair...`: a studio photo of a bottle with a gold label over a heavy base of slightly grey glass, as a JPEG. */
async function glassPhoto(width = SIZE) {
  const rgb = Buffer.alloc(width * SIZE * 3, 255);
  const paint = (x0, y0, x1, y1, c) => {
    for (let y = y0; y < y1; y++) for (let x = x0; x < x1; x++) rgb.set(c(y), (y * width + x) * 3);
  };
  paint(80, 20, 160, 140, () => [190, 150, 100]);
  paint(80, 140, 160, 240, (y) => { const v = y < 230 ? 244 : 244 - (y - 229) * 4; return [v, v, v]; });
  return sharp(rgb, { raw: { width, height: SIZE, channels: 3 } }).jpeg({ quality: 100, chromaSubsampling: '4:4:4' }).toBuffer();
}
/** The cut-out of that photo as it is stored; `bite` leaves a piece of the base out, as the model did. */
async function glassCutout(jpeg, bite) {
  const rgba = await sharp(jpeg).ensureAlpha().raw().toBuffer();
  for (let y = 0; y < SIZE; y++) {
    for (let x = 0; x < SIZE; x++) {
      const product = x >= 80 && x < 160 && y >= 20 && !(bite && x >= 105 && x < 135 && y >= 200);
      rgba[(y * SIZE + x) * 4 + 3] = product ? 255 : 0;
    }
  }
  return sharp(rgba, { raw: { width: SIZE, height: SIZE, channels: 4 } }).webp({ quality: 85, alphaQuality: 95 }).toBuffer();
}

/** `images made to order`: a red block on nothing, 400 px square, lossless. */
function redBlock() {
  const rgba = Buffer.alloc(400 * 400 * 4);
  for (let y = 40; y < 360; y++) for (let x = 100; x < 200; x++) rgba.set([200, 30, 30, 255], (y * 400 + x) * 4);
  return sharp(rgba, { raw: { width: 400, height: 400, channels: 4 } }).webp({ lossless: true }).toBuffer();
}

async function pictures() {
  const glass = await glassPhoto();
  return {
    'white-64.jpg': await white(),
    'lone-500.jpg': await lone(500),
    'lone-800.jpg': await lone(800),
    'lone-2400.jpg': await lone(2400),
    'boxed-2400.jpg': await boxed(2400),
    // (For the scenarios, which are many: the same choice between smaller pictures)
    'boxed-800.jpg': await boxed(800),
    'coming-soon.png': await comingSoon(),
    'glass.jpg': glass,
    'glass-480.jpg': await glassPhoto(SIZE * 2),
    'glass-whole.webp': await glassCutout(glass, false),
    'glass-bitten.webp': await glassCutout(glass, true),
    'navy-240.jpg': await sharp({ create: { width: SIZE, height: SIZE, channels: 3, background: '#203040' } }).jpeg().toBuffer(),
    'red-block-400.webp': await redBlock(),
    'black-300x400.webp': await sharp({ create: { width: 300, height: 400, channels: 4, background: { r: 0, g: 0, b: 0, alpha: 1 } } }).webp().toBuffer(),
    // For the scenarios: what a host serves that is no picture, and a white photo per perfume of the queue (its width says whose)
    'not-a-picture.jpg': Buffer.from('<html><body>This photo is no longer here.</body></html>\n'),
    ...Object.fromEntries(await Promise.all(Array.from({ length: 22 }, async (_, i) => [
      `white-${41 + i}x40.jpg`, await sharp({ create: { width: 41 + i, height: 40, channels: 3, background: '#ffffff' } }).jpeg().toBuffer(),
    ]))),
  };
}

// ---------- render times ----------

/** Stored render times (SQLite's `datetime('now')`, and what else a column may hold), each read as service.ts's renderEpoch reads it. */
const RENDER_TIMES = [
  '2026-11-28 00:54:00', '2026-12-05 22:28:14', '1970-01-01 00:00:00', '1970-01-01 00:00:01', '1969-12-31 23:59:59',
  '2000-02-29 12:00:00', '2024-02-29 23:59:59', '2023-02-29 00:00:00', '2026-12-31 23:59:59', '2027-01-01 00:00:00',
  '2038-01-19 03:14:08', '9999-12-31 23:59:59', '0001-01-01 00:00:00', '2026-11-28 00:54', '2026-11-28',
  '2026-11-28 00:54:00.999', '2026-11-28 00:54:00.5', '1969-12-31 23:59:59.500', '2026-11-28T00:54:00', '2026-11-28T00:54:00Z',
  '2026-11-28 24:00:00', '2026-11-28 23:60:00', '2026-11-28 23:59:60', '2026-13-01 00:00:00', '2026-00-10 00:00:00',
  '2026-11-31 00:00:00', '2026-11-28 00:54:00 ', ' 2026-11-28 00:54:00', '2026-11-28  00:54:00', '2026-11-28 0:54:00',
  '26-11-28 00:54:00', '2026/11/28 00:54:00', '1795827240', 'never', 'now', ' ', '0',
];
const renderEpochs = () => RENDER_TIMES.map((input) => {
  const seconds = Math.floor(Date.parse(input.replace(' ', 'T') + 'Z') / 1000);
  return { input, output: Number.isNaN(seconds) ? null : seconds };
});

// ---------- scenarios ----------

const ORACLE = require('../e2e/lib/common.cjs').oraclePath();
/** The addresses the service asks a photo at, from the TypeScript's own functions (no module of these keeps anything). */
const firstUrl = (image) => corpus.load('catalog/source.js').imageUrl(image, 1200);
const secondUrl = (sid) => `https://fimgs.net/mdimg/perfume/o.${sid}.jpg`;

const SID = 77;
const IMAGE = 'perfumes/c0/c0ffee_case-matrix_1200.jpg';
const FOREIGN = 'perfumes/0d/0d9e6c-ippi-patchouli-essence-de-parfum-carrement-belle_1200.jpg';
const listed = (extra = {}) => ({ path: 'Matrix/case', mediaKey: 'c0ffee', image: IMAGE, name: 'Case', brand: 'Matrix', variant: null, year: 2020, gender: null, rating: 8, votes: 10, ...extra });

/** What the first source has of the perfume: [how the perfume comes to the catalog, the file at its photo's address]. */
const FIRST = {
  comes: { steps: [{ item: listed() }], file: 'lone-500.jpg' },
  refused: { steps: [{ item: listed() }], file: null },
  'no-picture': { steps: [{ item: listed() }], file: 'not-a-picture.jpg' },
  // Found through the search: no photo of the first source's yet
  none: { steps: [{ searched: { name: 'Case', brand: 'Matrix', year: 2024, gender: null } }], file: null },
  // An address stored before photos were checked against the perfume: another perfume's bottle
  'another-perfumes': {
    steps: [{ item: listed({ mediaKey: null, image: null }) }, { sql: `UPDATE catalog SET media_key = '0d9e6c', image = '${FOREIGN}' WHERE id = 1` }],
    file: 'lone-500.jpg', image: FOREIGN,
  },
};
/** What the second source serves as the perfume's photo. */
const SECOND = { sharper: 'lone-800.jpg', boxed: 'boxed-800.jpg', 'coming-soon': 'coming-soon.png', refused: null, 'no-picture': 'not-a-picture.jpg' };
const page = `'/perfume/Matrix/Case-${SID}.html'`;
/** The perfume's page at the second source, as stored before anything is asked for. */
const LINK = {
  'not-looked-up': null,
  'no-counterpart': 'INSERT INTO second_link (id, sid, path) VALUES (1, NULL, NULL)',
  open: `INSERT INTO second_link (id, sid, path) VALUES (1, ${SID}, ${page})`,
  first: `INSERT INTO second_link (id, sid, path, photo) VALUES (1, ${SID}, ${page}, 0)`,
  second: `INSERT INTO second_link (id, sid, path, photo) VALUES (1, ${SID}, ${page}, 1)`,
  'first-by-hand': `INSERT INTO second_link (id, sid, path, photo, photo_by_hand) VALUES (1, ${SID}, ${page}, 0, 1)`,
  'second-by-hand': `INSERT INTO second_link (id, sid, path, photo, photo_by_hand) VALUES (1, ${SID}, ${page}, 1, 1)`,
  'coming-soon-lately': `INSERT INTO second_link (id, sid, path, photo_none_at) VALUES (1, ${SID}, ${page}, datetime('now', '-1 days'))`,
  'coming-soon-long-ago': `INSERT INTO second_link (id, sid, path, photo_none_at) VALUES (1, ${SID}, ${page}, datetime('now', '-8 days'))`,
};
/** Which first photos and second photos each state of the link is run with (the second photo plays no part where one is named). */
const every = (of) => Object.keys(of);
const WITH = {
  'not-looked-up': [every(FIRST), ['sharper']],
  'no-counterpart': [every(FIRST), ['sharper']],
  open: [every(FIRST), every(SECOND)],
  first: [every(FIRST), ['sharper']],
  second: [every(FIRST), every(SECOND)],
  'first-by-hand': [every(FIRST), ['sharper']],
  'second-by-hand': [['comes', 'refused', 'none'], every(SECOND)],
  'coming-soon-lately': [['comes', 'none'], every(SECOND)],
  'coming-soon-long-ago': [['comes', 'none'], every(SECOND)],
};

/** One perfume, asked for once and again after its cut-out had its turn: every state of its link with what each host serves. */
function photoScenarios() {
  const scenarios = [];
  for (const [link, [firsts, seconds]] of Object.entries(WITH)) {
    for (const first of firsts) {
      for (const second of seconds) {
        // Rust rejects an unreadable image header as a failed download. The image
        // service tests cover that behavior directly; these cases use the old service.
        if (first === 'no-picture' || second === 'no-picture') continue;
        const from = FIRST[first];
        const photos = { [secondUrl(SID)]: SECOND[second] };
        if (from.steps[0].item) photos[firstUrl(from.image ?? IMAGE)] = from.file;
        scenarios.push({
          name: `photo: link ${link}, first ${first}, second ${second}`,
          photos: Object.fromEntries(Object.entries(photos).filter(([, file]) => file)),
          steps: [
            ...from.steps, ...(LINK[link] ? [{ sql: LINK[link] }] : []),
            { view: { id: 1, size: 'small' } }, 'settle', 'state',
            { view: { id: 1, size: 'large' } }, { view: { id: 1, size: 'xl' } }, 'settle', 'state',
          ],
        });
      }
    }
  }
  return scenarios;
}

/** The photo of the perfume with this id in the scenarios of the queue: a white picture as wide as says which one it is. */
const numbered = (id) => `white-${40 + id}x40.jpg`;
const inQueue = (id, votes) => ({ item: { path: `Queue/q${id}`, mediaKey: `aaaa${String(id).padStart(2, '0')}`, image: queueImage(id), name: `Q${id}`, brand: 'Queue', variant: null, year: 2020, gender: null, rating: 8, votes } });
const queueImage = (id) => `perfumes/aa/aaaa${String(id).padStart(2, '0')}_q${id}-queue_1200.jpg`;
const queuePhotos = (ids) => Object.fromEntries(ids.map((id) => [firstUrl(queueImage(id)), numbered(id)]));
const stub = (id, model, source = 'first') => [
  { sql: `INSERT INTO image_cache_v4 (id, width, type, data) VALUES (${id}, 240, 'image/webp', x'00')` },
  { sql: `INSERT INTO image_meta (id, bounds, model, source) VALUES (${id}, NULL, '${model}', '${source}')` },
];
/** Every job as if queued in one second, whenever the steps before ran: among equals, the queue goes by when a job was added. */
const SAME_SECOND = { sql: "UPDATE image_jobs SET added_at = '2026-01-01 00:00:00'" };

function queueScenarios() {
  const ids = Array.from({ length: 22 }, (_, i) => i + 1);
  // Votes that order the perfumes unlike their ids do
  const votes = (id) => 1000 + ((id * 37) % 101);
  return [
    {
      name: 'queue: what is viewed, then what is about to be shown, then re-renders, then the most popular ten at a time',
      photos: queuePhotos(ids),
      steps: [
        ...ids.map((id) => inQueue(id, votes(id))),
        // 5: a cut-out of another model's; 6: a current one; 7: one of the recipe before this one (current until checked)
        ...stub(5, 'isnet'), ...stub(6, 'bria+glass3'), ...stub(7, 'bria+glass2'),
        // All of this before anything is waited for: the queue starts with the first that is asked for
        { prefetch: [3, 1, 2] },
        { view: { id: 4, size: 'small' } },
        { view: { id: 5, size: 'small' } },
        { sql: 'INSERT INTO image_jobs (id, priority) VALUES (8, 0)' },
        { prefetch: [4, 6, 7] },
        { view: { id: 1, size: 'large' } },
        SAME_SECOND, 'state', 'settle', 'state',
      ],
    },
    {
      name: 'queue: after a photo that does not come the idle pass rests, and what is asked for is still made',
      photos: queuePhotos([2, 3, 4]),
      steps: [
        ...[1, 2, 3, 4].map((id) => inQueue(id, 100 * id)),
        { prefetch: [1] }, 'settle', 'state',
        { prefetch: [1, 2] }, { view: { id: 1, size: 'small' } }, 'settle', 'state',
        'drain', 'settle', 'state',
      ],
    },
    {
      name: 'queue: an image asked for that the catalog does not have finds no photo, and the idle pass rests for it too',
      photos: queuePhotos([1, 2]),
      steps: [...[1, 2].map((id) => inQueue(id, 100 * id)), { prefetch: [999999] }, 'settle', 'state', { prefetch: [2] }, 'settle', 'state'],
    },
    {
      name: 'queue: jobs that are stored when nobody runs the queue are made by the next run, a finished one is only taken off',
      photos: queuePhotos([1, 2, 3]),
      steps: [
        ...[1, 2, 3].map((id) => inQueue(id, 100 * id)),
        ...stub(2, 'bria+glass3'),
        { sql: 'INSERT INTO image_jobs (id, priority) VALUES (1, 0), (2, 2)' }, SAME_SECOND,
        'drain', 'drain', 'state', 'settle', 'state',
      ],
    },
  ];
}

const glassPerfume = { item: { path: 'Glass/base', mediaKey: 'abc123', image: 'perfumes/ab/abc123_base-glass_1200.jpg', name: 'Base', brand: 'Glass', variant: null, year: 2020, gender: null, rating: 8, votes: 10 } };
const glassUrl = () => firstUrl('perfumes/ab/abc123_base-glass_1200.jpg');
/** Store a file of files/ as the perfume's cut-out in these sizes. */
const cutout = (id, file, widths) => widths.map((width) => ({ store: { id, width, file } }));
const linkTo = (id, photo) => ({ sql: `INSERT INTO second_link (id, sid, path, photo) VALUES (${id}, ${SID}, ${page}, ${photo})` });
const record = (id, model, source) => ({ sql: `INSERT INTO image_meta (id, bounds, model, source) VALUES (${id}, NULL, '${model}', '${source}')` });

function storedScenarios() {
  const sizes = [{ view: { id: 1, size: 'small' } }, { view: { id: 1, size: 'large' } }, { view: { id: 1, size: 'xl' } }];
  return [
    {
      name: 'stored: a current cut-out is answered in every size it has, and its largest size is built from the photo and its mask',
      photos: { [glassUrl()]: 'glass.jpg' }, keep: { file: 'glass-240.webp', enlarged: false },
      steps: [glassPerfume, ...cutout(1, 'glass-whole.webp', [240, 720]), record(1, 'bria+glass3', 'first'), ...sizes, 'settle', 'state', ...sizes, 'settle', 'state'],
    },
    {
      // The photo is twice as wide as the cut-out that is stored: its mask is enlarged
      name: 'stored: the largest size is built with the mask enlarged to the photo',
      photos: { [glassUrl()]: 'glass-480.jpg' }, keep: { file: 'glass-480.webp', enlarged: true },
      steps: [glassPerfume, ...cutout(1, 'glass-whole.webp', [240, 720]), record(1, 'bria+glass3', 'first'), { view: { id: 1, size: 'xl' } }, 'settle', 'state'],
    },
    {
      name: 'stored: the largest size is not built from the mask of the other photo',
      photos: { [glassUrl()]: 'glass.jpg', [secondUrl(SID)]: 'glass-480.jpg' },
      steps: [glassPerfume, linkTo(1, 'NULL'), ...cutout(1, 'glass-whole.webp', [240, 720]), record(1, 'bria+glass3', 'second'), ...sizes, 'settle', 'state'],
    },
    {
      name: 'stored: the largest size is not built while its photo does not come',
      photos: {},
      steps: [glassPerfume, ...cutout(1, 'glass-whole.webp', [240, 720]), record(1, 'bria+glass3', 'first'), ...sizes, 'settle', 'state'],
    },
    {
      name: 'stored: a cut-out of the first photo is shown until it is made again from the second, once that was chosen',
      photos: { [glassUrl()]: 'glass.jpg', [secondUrl(SID)]: 'lone-800.jpg' },
      steps: [glassPerfume, linkTo(1, 1), ...cutout(1, 'glass-whole.webp', [240, 720, 1440]), record(1, 'bria+glass3', 'first'), ...sizes, 'state', 'settle', 'state', ...sizes, 'settle', 'state'],
    },
    {
      name: 'stored: a cut-out of another model is shown until it is made again, one without a record stays',
      photos: { [glassUrl()]: 'glass.jpg', [firstUrl(queueImage(2))]: numbered(2) },
      steps: [
        glassPerfume, inQueue(2, 5), ...cutout(1, 'glass-whole.webp', [240, 720, 1440]), record(1, 'bria-int8', 'first'), ...cutout(2, 'glass-bitten.webp', [240]),
        ...sizes, { view: { id: 2, size: 'small' } }, { view: { id: 2, size: 'large' } }, 'state', 'settle', 'state',
      ],
    },
    {
      name: 'stored: a plain photo is answered while the cut-out waits, and the cut-out as soon as it is made',
      photos: { [glassUrl()]: 'glass.jpg' },
      steps: [glassPerfume, ...[240, 720, 1440].map((width) => ({ plain: { id: 1, width, file: 'glass-bitten.webp' } })), ...sizes, 'state', 'settle', 'state', ...sizes, 'settle', 'state'],
    },
    {
      name: 'stored: a cut-out put in by hand stays whatever the model and the choice of photo',
      photos: { [glassUrl()]: 'glass.jpg', [secondUrl(SID)]: 'lone-800.jpg' },
      steps: [
        glassPerfume, linkTo(1, 1), ...cutout(1, 'glass-whole.webp', [240, 720, 1440]),
        { sql: "INSERT INTO image_meta (id, bounds, model, source, pinned) VALUES (1, NULL, 'pinned', NULL, 'file')" },
        ...sizes, { prefetch: [1] }, 'settle', 'state',
      ],
    },
  ];
}

/** Images made to order (imageVariant.ts): which picture each is made from, by which box, and what is kept of it. */
function orderScenarios() {
  const order = (id, width, more = {}) => ({ id, width, trim: true, pad: 0, bg: null, format: 'webp', ...more });
  const made = (id, width, more) => ({ variant: order(id, width, more) });
  const ready = (id, width, more) => ({ ready: order(id, width, more) });
  const redBlock = (id, widths) => widths.map((width) => ({ store: { id, width, file: 'red-block-400.webp' } }));
  const boxed = (id) => ({ sql: `INSERT INTO image_meta (id, bounds, model, source, aspect) VALUES (${id}, '{"x":0.25,"y":0.1,"w":0.25,"h":0.8}', 'bria+glass3', 'first', 0.313)` });
  return [
    {
      name: 'made to order: from the largest stored cut-out by its recorded box, in the size, margin, colour and format asked for, and kept once made',
      photos: {},
      steps: [
        glassPerfume, ...redBlock(1, [240, 720, 1440]), boxed(1),
        ready(1, 240), made(1, 240), 'settle', ready(1, 240), made(1, 240), ready(1, 96), made(1, 96), made(1, 96), 'settle', ready(1, 96),
        made(1, 200, { trim: false }), made(1, 320, { pad: 10, bg: 'ffffff', format: 'jpg' }), made(1, 320, { trim: false, bg: '203040', format: 'png' }), made(1, 2000), 'settle',
        ready(1, 200, { trim: false }), ready(1, 320, { pad: 10, bg: 'ffffff', format: 'jpg' }), ready(1, 320, { pad: 10, bg: 'ffffff', format: 'png' }), ready(1, 2000),
        made(999999, 240), ready(999999, 240), 'settle', 'state',
      ],
    },
    {
      name: 'made to order: a cut-out without a recorded box is measured, and the largest size that is stored is the one used',
      photos: {},
      steps: [
        glassPerfume, inQueue(2, 5), inQueue(3, 5),
        // 1: a record without a box; 2: no record (stored before there were records); 3: the small size alone
        ...redBlock(1, [240, 720]), record(1, 'bria+glass3', 'first'), ...redBlock(2, [240, 720, 1440]), { store: { id: 3, width: 240, file: 'glass-whole.webp' } }, record(3, 'bria+glass3', 'first'),
        made(1, 240), made(2, 240), made(3, 240), made(3, 96, { trim: false }), 'settle', ready(1, 240), ready(2, 240), ready(3, 240), 'state',
      ],
    },
    {
      name: 'made to order: from the plain photo while there is no cut-out, which is queued, and from the cut-out once it is made',
      photos: { [glassUrl()]: 'lone-500.jpg' },
      steps: [
        glassPerfume, ready(1, 96), made(1, 96), made(1, 240, { trim: false }), 'settle', 'state',
        ready(1, 96), made(1, 96), made(1, 240, { trim: false }), 'settle', ready(1, 96), ready(1, 240, { trim: false }), 'state',
      ],
    },
    {
      name: 'made to order: nothing while the photo does not come, and nothing for a perfume without a photo',
      photos: {},
      steps: [glassPerfume, { searched: { name: 'Unseen', brand: 'Glass', year: 2024, gender: null } }, made(1, 96), made(2, 96), 'settle', ready(1, 96), 'state'],
    },
    {
      name: 'made to order: an outdated cut-out is what is shown, and what is kept of it is not shown for the one that replaces it',
      photos: { [glassUrl()]: 'glass.jpg' },
      steps: [
        glassPerfume, ...cutout(1, 'glass-whole.webp', [240, 720, 1440]),
        { sql: "INSERT INTO image_meta (id, bounds, model, source, rendered_at) VALUES (1, NULL, 'isnet', 'first', '2026-01-01 00:00:00')" },
        made(1, 96), 'settle', ready(1, 96), 'state', made(1, 96), 'settle', ready(1, 96), 'state',
      ],
    },
  ];
}

const SCENARIOS = () => [...photoScenarios(), ...queueScenarios(), ...storedScenarios(), ...orderScenarios()];

// ---------- one scenario, in a process of its own ----------

function replace(file, exports) {
  const id = require.resolve(file);
  require.cache[id] = { id, filename: id, loaded: true, exports, children: [], paths: [] };
}

/** The model's mask in the scenarios: the product is a block in the middle of the photo. */
function block(width, height) {
  const mask = Buffer.alloc(width * height);
  for (let y = Math.floor(height / 8); y < Math.floor((height * 7) / 8); y++) {
    mask.fill(255, y * width + Math.floor(width / 4), y * width + Math.floor((width * 3) / 4));
  }
  return mask;
}

async function run(scenario) {
  const quiet = () => {};
  const warned = [];
  const mattes = [];
  const asked = [];
  replace(`${ORACLE}/dist/utils/logger.js`, { __esModule: true, default: { error: (message) => warned.push(`error: ${message}`), warn: (message) => warned.push(String(message)), info: quiet, debug: quiet } });
  replace(`${ORACLE}/dist/catalog/imageWorkerClient.js`, {
    __esModule: true,
    matteInWorker: async (source, width, height) => { mattes.push([source.length, width, height]); return block(width, height); },
    sealInWorker: async (alpha) => alpha,
  });
  const mem = new (corpus.pack('better-sqlite3'))(':memory:');
  corpus.load('database/database.js').default.db = mem;
  const catalog = corpus.load('catalog/catalog.js');
  catalog.initCatalog();
  const service = corpus.load('catalog/service.js');
  const file = (name) => fs.readFileSync(path.join(dir, 'files', name));
  global.fetch = async (url) => {
    asked.push(String(url));
    const name = scenario.photos[String(url)];
    return name
      ? { ok: true, url: String(url), headers: new Headers({ 'content-type': 'image/jpeg' }), arrayBuffer: async () => file(name) }
      : { ok: false, url: String(url), headers: new Headers() };
  };

  const measures = async (data) => {
    const size = await sharp(data).metadata().catch(() => null);
    return size ? [size.width, size.height] : null;
  };
  /** What an image request answered: nothing, a failure, or which picture. */
  const answer = async (asking) => {
    let image;
    try { image = await asking; } catch { return 'failed'; }
    return image && { final: image.final, type: image.type, size: await measures(image.body), versioned: typeof image.version === 'number' };
  };
  const state = async () => ({
    asked: [...asked],
    // What the model was asked: the bytes of the photo's file, and the measures of its pixels
    mattes: mattes.map((matte) => [...matte]),
    // Up to the colon: what comes after is the decoder's own wording
    warned: warned.map((message) => message.split(':')[0]),
    links: mem.prepare('SELECT id, sid, path, photo, photo_by_hand AS byHand, photo_tried_at IS NOT NULL AS tried, photo_none_at IS NOT NULL AS none FROM second_link ORDER BY id').all(),
    records: mem.prepare('SELECT id, bounds, model, source, aspect, pinned FROM image_meta ORDER BY id').all().map((row) => ({ ...row, bounds: row.bounds && JSON.parse(row.bounds) })),
    cutouts: await Promise.all(mem.prepare('SELECT id, width, type, data FROM image_cache_v4 ORDER BY id, width').all().map(async ({ data, ...row }) => ({ ...row, size: await measures(data) }))),
    plain: await Promise.all(mem.prepare('SELECT id, width, data FROM image_plain ORDER BY id, width').all().map(async ({ data, ...row }) => ({ ...row, size: await measures(data) }))),
    jobs: mem.prepare('SELECT id, priority, attempts FROM image_jobs ORDER BY id').all(),
    perfumes: mem.prepare('SELECT id FROM catalog ORDER BY id').all().map(({ id }) => ({
      id,
      status: service.toItem(catalog.getById(id), 'https://h').imageStatus,
      stored: ['small', 'large', 'xl'].map((size) => service.imageStored(id, size)),
    })),
  });
  const tick = () => new Promise((resolve) => setImmediate(resolve));
  /** Wait for the answers, then for the queue: it is at its end when no job is left to take (the model always answers here). */
  const settle = async (pending) => {
    await Promise.all(pending);
    const started = Date.now();
    for (let rounds = 0; rounds < 3;) {
      await tick();
      rounds = catalog.nextImageJob() === null ? rounds + 1 : 0;
      if (Date.now() - started > 20000) throw new Error(`${scenario.name}: the queue does not end`);
    }
  };

  const output = [];
  let pending = [];
  for (const step of scenario.steps) {
    const at = output.push(null) - 1;
    if (step === 'settle') {
      await settle(pending);
      pending = [];
    } else if (step === 'state') {
      // What is stored now; what was asked of the hosts and the model so far
      output[at] = await state();
    } else if (step === 'drain') {
      void service.drainImages();
    } else if (step.item) {
      output[at] = catalog.upsertItem(step.item);
    } else if (step.searched) {
      output[at] = catalog.insertFromSearch(step.searched);
    } else if (step.sql) {
      mem.exec(step.sql);
    } else if (step.store) {
      catalog.setImage(step.store.id, step.store.width, 'image/webp', file(step.store.file));
    } else if (step.plain) {
      catalog.setPlainImage(step.plain.id, step.plain.width, file(step.plain.file));
    } else if (step.prefetch) {
      service.prefetchImages(step.prefetch);
    } else if (step.view) {
      // Asked, and not waited for until the next 'settle'
      pending.push(answer(service.image(step.view.id, step.view.size)).then((answered) => { output[at] = answered; }));
    } else if (step.variant) {
      const { id, ...variant } = step.variant;
      pending.push(answer(service.imageVariant(id, variant)).then((answered) => { output[at] = answered; }));
    } else if (step.ready) {
      const { id, ...variant } = step.ready;
      output[at] = service.imageVariantReady(id, variant);
    } else {
      throw new Error(`no such step: ${JSON.stringify(step)}`);
    }
  }
  await settle(pending);
  const kept = scenario.keep ? catalog.getImage(1, 1440)?.data.toString('base64') : undefined;
  return { output, kept };
}

// ---------- everything ----------

async function everything() {
  fs.rmSync(dir, { recursive: true, force: true });
  fs.mkdirSync(path.join(dir, 'files'), { recursive: true });
  fs.mkdirSync(path.join(dir, 'xl'), { recursive: true });
  const files = await pictures();
  for (const [name, body] of Object.entries(files)) {
    fs.writeFileSync(path.join(dir, 'files', name), body);
    console.log(`service_images/files/${name}\t${body.length}`);
  }
  const epochs = renderEpochs();
  fs.writeFileSync(path.join(dir, 'render_epoch.json'), `${JSON.stringify(epochs, null, 1)}\n`);
  console.log(`service_images/render_epoch\t${epochs.length}`);

  const scenarios = [];
  for (const scenario of SCENARIOS()) {
    const child = spawnSync(process.execPath, [__filename, '--run'], { input: JSON.stringify(scenario), encoding: 'utf8', maxBuffer: 64 * 1024 * 1024 });
    if (child.status !== 0) throw new Error(`${scenario.name}: ${child.stderr}`);
    const { output, kept } = JSON.parse(child.stdout);
    if (scenario.keep) {
      if (!kept) throw new Error(`${scenario.name}: nothing to keep`);
      fs.writeFileSync(path.join(dir, 'xl', scenario.keep.file), Buffer.from(kept, 'base64'));
      console.log(`service_images/xl/${scenario.keep.file}\t${Buffer.from(kept, 'base64').length}`);
    }
    scenarios.push({ ...scenario, output });
  }
  // One scenario a line: a small file, and a change shows as the lines it changes
  fs.writeFileSync(path.join(dir, 'scenarios.json'), `[\n${scenarios.map((scenario) => JSON.stringify(scenario)).join(',\n')}\n]\n`);
  console.log(`service_images/scenarios\t${scenarios.length}`);
}

if (process.argv[2] === '--run') {
  let input = '';
  process.stdin.setEncoding('utf8').on('data', (chunk) => { input += chunk; }).on('end', () => {
    run(JSON.parse(input)).then((result) => { process.stdout.write(JSON.stringify(result), () => process.exit(0)); }, (err) => { console.error(err); process.exit(1); });
  });
} else {
  everything().catch((err) => { console.error(err); process.exit(1); });
}
