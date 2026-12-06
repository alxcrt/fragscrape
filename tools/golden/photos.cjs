/**
 * Test pictures, drawn as SVG and rendered by the oracle's sharp: the drawings of the Jest
 * tests of imageProcess, and bottles that look like studio photos (gradients, glass,
 * lettering, a soft shadow) with and without their background. Nothing is downloaded.
 */
const ORACLE = require('../e2e/lib/common.cjs').oraclePath();
const sharp = require(`${ORACLE}/node_modules/sharp`);

/** tests/catalog/imageProcess.test.ts: white square photo with a bottle: dark cap and label; the glass has an outline or none. */
function jestBottle(size, outline) {
  const s = size / 100;
  const body = outline
    ? `<rect x="${30 * s}" y="${25 * s}" width="${40 * s}" height="${65 * s}" fill="#ffffff" stroke="#9a9a9a" stroke-width="${1.5 * s}"/>`
    : '';
  const svg = `<svg xmlns="http://www.w3.org/2000/svg" width="${size}" height="${size}"><rect width="100%" height="100%" fill="#ffffff"/>
      ${body}<rect x="${42 * s}" y="${10 * s}" width="${16 * s}" height="${15 * s}" fill="#222"/>
      <rect x="${34 * s}" y="${50 * s}" width="${32 * s}" height="${20 * s}" fill="#444"/></svg>`;
  return sharp(Buffer.from(svg)).jpeg({ quality: 90 }).toBuffer();
}

/** The same bottle, smaller, in front of its box: a white box with a grey outline and lettering. */
function jestBoxed(size) {
  const s = size / 100;
  const svg = `<svg xmlns="http://www.w3.org/2000/svg" width="${size}" height="${size}"><rect width="100%" height="100%" fill="#ffffff"/>
      <rect x="${30 * s}" y="${8 * s}" width="${50 * s}" height="${80 * s}" fill="#fbfbfb" stroke="#8a8a8a" stroke-width="${0.8 * s}"/>
      <rect x="${48 * s}" y="${14 * s}" width="${24 * s}" height="${5 * s}" fill="#333"/>
      <rect x="${22 * s}" y="${38 * s}" width="${26 * s}" height="${52 * s}" fill="#ffffff" stroke="#9a9a9a" stroke-width="${1.2 * s}"/>
      <rect x="${30 * s}" y="${28 * s}" width="${10 * s}" height="${10 * s}" fill="#222"/>
      <rect x="${25 * s}" y="${55 * s}" width="${20 * s}" height="${14 * s}" fill="#444"/></svg>`;
  return sharp(Buffer.from(svg)).jpeg({ quality: 90 }).toBuffer();
}

/** On a table in front of a wall: much of the photo's edge is not one background colour. */
function jestScene() {
  const svg = Buffer.from(`<svg xmlns="http://www.w3.org/2000/svg" width="800" height="800"><rect width="100%" height="100%" fill="#f2f0ec"/>
      <rect y="520" width="800" height="280" fill="#7a6552"/><rect x="330" y="200" width="140" height="380" fill="#c9a650"/></svg>`);
  return sharp(svg).jpeg().toBuffer();
}

/** A drawing of the second source's "image coming soon" graphic (1024 x 1536). */
function comingSoonSvg() {
  const grey = '#b3b3b3';
  return Buffer.from(`<svg xmlns="http://www.w3.org/2000/svg" width="1024" height="1536"><rect width="100%" height="100%" fill="#eeeeee"/>
      <rect x="409" y="183" width="207" height="170" rx="10" fill="${grey}"/><circle cx="512" cy="256" r="22" fill="none" stroke="#ffffff" stroke-width="14"/>
      <rect x="374" y="367" width="277" height="84" rx="8" fill="${grey}"/>
      <path d="M384 474 L640 474 L830 570 Q843 580 843 600 L834 1290 Q830 1340 770 1340 L254 1340 Q194 1340 190 1290 L181 600 Q181 580 194 570 Z" fill="${grey}"/>
      <circle cx="512" cy="806" r="166" fill="#ffffff"/>
      <text x="512" y="1150" font-family="Arial, Helvetica, sans-serif" font-weight="bold" font-size="56" fill="#ffffff" text-anchor="middle">IMAGE COMING SOON</text></svg>`);
}

/** A plain bottle photo of the Jest tests (600 x 900). */
function jestPlainBottleSvg() {
  return Buffer.from(`<svg xmlns="http://www.w3.org/2000/svg" width="600" height="900"><rect width="100%" height="100%" fill="#ffffff"/>
      <rect x="250" y="120" width="100" height="120" fill="#222"/><rect x="150" y="240" width="300" height="560" rx="30" fill="#c9a650"/></svg>`);
}

const STYLES = [
  { name: 'amber', box: [0.27, 0.3, 0.73, 0.9], cap: [0.4, 0.08, 0.6, 0.24], capColours: ['#e9cf8e', '#9a7426'], liquid: ['#f6dfa6', '#c98a2b'], label: '#fbf8f1', ink: '#3a2f1c', rx: 0.04 },
  { name: 'clear', box: [0.3, 0.26, 0.7, 0.92], cap: [0.42, 0.06, 0.58, 0.2], capColours: ['#3a3a3d', '#0c0c0e'], liquid: ['#fbfbfa', '#f1f0ee'], label: '#ffffff', ink: '#1c1c1c', rx: 0.02 },
  { name: 'rose', box: [0.33, 0.34, 0.67, 0.93], cap: [0.44, 0.1, 0.56, 0.28], capColours: ['#f4f4f6', '#b9bcc4'], liquid: ['#f8d6dc', '#e39aa8'], label: '#fdf6f7', ink: '#6a2a3a', rx: 0.12 },
  { name: 'tall', box: [0.4, 0.2, 0.6, 0.95], cap: [0.43, 0.04, 0.57, 0.16], capColours: ['#caa45a', '#6f5318'], liquid: ['#e6f0e2', '#9fbf94'], label: '#f7faf5', ink: '#223322', rx: 0.03 },
];

/**
 * A bottle as a studio photographs it. `transparent` leaves the background out and makes
 * the glass let it through (a cut-out); `background` is the studio's colour.
 */
function bottleSvg({ width, height = width, style = 0, background = '#ffffff', transparent = false, shadow = true }) {
  const st = STYLES[style % STYLES.length];
  const X = (v) => (v * width).toFixed(1), Y = (v) => (v * height).toFixed(1);
  const [bx0, by0, bx1, by1] = st.box, [cx0, cy0, cx1, cy1] = st.cap;
  const bw = bx1 - bx0, bh = by1 - by0, unit = Math.min(width, height);
  const glass = transparent ? 0.45 : 1;
  return Buffer.from(`<svg xmlns="http://www.w3.org/2000/svg" width="${width}" height="${height}" viewBox="0 0 ${width} ${height}">
    <defs>
      <linearGradient id="liquid" x1="0" y1="0" x2="1" y2="1"><stop offset="0" stop-color="${st.liquid[0]}"/><stop offset="1" stop-color="${st.liquid[1]}"/></linearGradient>
      <linearGradient id="glass" x1="0" x2="1"><stop offset="0" stop-color="#e3e8eb"/><stop offset="0.18" stop-color="#fbfcfc"/><stop offset="0.8" stop-color="#f4f6f7"/><stop offset="1" stop-color="#d5dce0"/></linearGradient>
      <linearGradient id="cap" x1="0" x2="1"><stop offset="0" stop-color="${st.capColours[1]}"/><stop offset="0.35" stop-color="${st.capColours[0]}"/><stop offset="1" stop-color="${st.capColours[1]}"/></linearGradient>
      <linearGradient id="base" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#f6f8f9"/><stop offset="1" stop-color="#cfd6da"/></linearGradient>
      <filter id="soft" x="-50%" y="-200%" width="200%" height="500%"><feGaussianBlur stdDeviation="${(unit / 70).toFixed(2)}"/></filter>
    </defs>
    ${transparent ? '' : `<rect width="100%" height="100%" fill="${background}"/>`}
    ${shadow && !transparent ? `<ellipse cx="${X((bx0 + bx1) / 2 + 0.03)}" cy="${Y(by1 + 0.005)}" rx="${X(bw * 0.55)}" ry="${Y(0.018)}" fill="#000000" opacity="0.22" filter="url(#soft)"/>` : ''}
    <rect x="${X(bx0)}" y="${Y(by0)}" width="${X(bw)}" height="${Y(bh)}" rx="${X(st.rx)}" fill="url(#glass)" fill-opacity="${glass}" stroke="#aab4ba" stroke-width="${(unit / 260).toFixed(2)}"/>
    <rect x="${X(bx0 + bw * 0.07)}" y="${Y(by0 + bh * 0.1)}" width="${X(bw * 0.86)}" height="${Y(bh * 0.72)}" rx="${X(st.rx * 0.7)}" fill="url(#liquid)" fill-opacity="${transparent ? 0.93 : 1}"/>
    <rect x="${X(bx0 + bw * 0.03)}" y="${Y(by1 - bh * 0.13)}" width="${X(bw * 0.94)}" height="${Y(bh * 0.11)}" rx="${X(st.rx * 0.5)}" fill="url(#base)" fill-opacity="${glass}"/>
    <rect x="${X((cx0 + cx1) / 2 - (cx1 - cx0) * 0.3)}" y="${Y(cy1)}" width="${X((cx1 - cx0) * 0.6)}" height="${Y(by0 - cy1 + 0.005)}" fill="#dfe4e7" stroke="#aab4ba" stroke-width="${(unit / 400).toFixed(2)}"/>
    <rect x="${X(cx0)}" y="${Y(cy0)}" width="${X(cx1 - cx0)}" height="${Y(cy1 - cy0)}" rx="${X(0.012)}" fill="url(#cap)"/>
    <rect x="${X(bx0 + bw * 0.16)}" y="${Y(by0 + bh * 0.36)}" width="${X(bw * 0.68)}" height="${Y(bh * 0.26)}" fill="${st.label}" stroke="${st.ink}" stroke-opacity="0.35" stroke-width="${(unit / 500).toFixed(2)}"/>
    <text x="${X((bx0 + bx1) / 2)}" y="${Y(by0 + bh * 0.47)}" font-family="DejaVu Serif, Georgia, serif" font-size="${(bw * width * 0.115).toFixed(1)}" text-anchor="middle" fill="${st.ink}" letter-spacing="${(width / 300).toFixed(1)}">FLACON</text>
    <text x="${X((bx0 + bx1) / 2)}" y="${Y(by0 + bh * 0.55)}" font-family="DejaVu Sans, Arial, sans-serif" font-size="${(bw * width * 0.05).toFixed(1)}" text-anchor="middle" fill="${st.ink}" fill-opacity="0.8">EAU DE PARFUM · 100 ml</text>
    <path d="M ${X(bx0 + bw * 0.1)} ${Y(by0 + bh * 0.06)} L ${X(bx0 + bw * 0.17)} ${Y(by0 + bh * 0.06)} L ${X(bx0 + bw * 0.13)} ${Y(by1 - bh * 0.16)} L ${X(bx0 + bw * 0.09)} ${Y(by1 - bh * 0.16)} Z" fill="#ffffff" opacity="0.5"/>
  </svg>`);
}

module.exports = { sharp, ORACLE, jestBottle, jestBoxed, jestScene, comingSoonSvg, jestPlainBottleSvg, bottleSvg, STYLES };
